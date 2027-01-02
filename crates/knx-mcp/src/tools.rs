//! The tools that the server offers.

use std::collections::HashMap;
use std::fmt::Write;
use std::fs::File;
use std::io::Write as _;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use knx_ip::{
    Direction, FoundInterface, Identity, Interface, PORT, SecureUser, Tunnel, describe, search,
    search_at,
};
use knx_load::{Block, Change, Job, Kept, differences, format_place, jobs};
use knx_project::{
    Device, DeviceImage, Error as ProjectError, GroupAddressStyle, GroupObject, Parameter,
    ProjectFile,
};
use serde_json::{Value, json};

use crate::{commission, comparison, devices, groups, locations, recording, secret};

pub(crate) type Outcome = Result<Value, String>;

#[derive(Default)]
pub struct Server {
    pub(crate) projects: HashMap<String, Project>,
    plans: HashMap<String, Plan>,
    pub(crate) commissionings: HashMap<String, commission::Plan>,
    pub(crate) recordings: HashMap<String, recording::Recording>,
    last_handle: u32,
}

pub(crate) struct Project {
    pub(crate) file: ProjectFile,
    /// Without its folder.
    pub(crate) file_name: String,
    /// As it was opened, which is what the devices should have in memory.
    pub(crate) original: ProjectFile,
    /// What devices have in memory that were programmed since then, by ID.
    pub(crate) programmed: HashMap<String, (Device, DeviceImage)>,
}

/// What `program_device` will do.
struct Plan {
    project: String,
    device_id: String,
    job: Job,
    /// Memory of the device when the plan was made.
    before: Vec<Block>,
    /// An earlier attempt may have changed the device.
    started: bool,
    interface: Interface,
    /// State of the project that the plan was made from.
    device: Device,
    image: DeviceImage,
}

pub fn list() -> Value {
    let project = json!({ "type": "string", "description": "Handle from open_project" });
    let address = json!({
        "type": "string",
        "description": "Individual address of the device, such as 1.1.5, or its ID from \
            list_devices"
    });
    let language = json!({
        "type": "string",
        "description": "Language of the product texts, such as de or en. Default: en"
    });
    let interface = json!({
        "type": "object",
        "description": "The KNXnet/IP interface that connects to the bus",
        "properties": {
            "host": { "type": "string", "description": "IP address or name in the network" },
            "port": { "type": "integer", "description": "Default: 3671" },
            "secure_device": {
                "type": "string",
                "description": "For KNX IP Secure: individual address of the interface in the \
                    project. Its keys are taken from the project."
            },
            "skip_identity_check": {
                "type": "boolean",
                "description": "For KNX IP Secure: connect although the interface does not prove \
                    its identity. Only with the consent of the user, because another device in \
                    the network could pretend to be the interface. Default: false"
            },
            "tunnel": {
                "type": "integer",
                "description": "For KNX IP Secure: number of the tunnel, from 1. Default: 1"
            }
        },
        "required": ["host"],
        "additionalProperties": false
    });
    let commissioning = commission::list(&interface);
    let recording = recording::list(&interface);
    let mut tools = vec![
        tool(
            "open_project",
            "Opens a project file (.knxproj) that ETS has exported. The file itself is never \
             changed. Returns a handle for the other tools.",
            [true, false],
            json!({
                "path": { "type": "string" },
                "password_file": {
                    "type": "string",
                    "description": "For a protected project on Windows: file that the user has \
                        written with PowerShell: Read-Host -AsSecureString | \
                        ConvertFrom-SecureString | Set-Content FILE"
                },
                "keychain_entry": {
                    "type": "string",
                    "description": "For a protected project on a Mac: name that the user has \
                        chosen for the password in Terminal: security add-generic-password -U \
                        -s knxcraft -T \"\" -a NAME -w"
                }
            }),
            vec!["path"],
        ),
        tool(
            "list_devices",
            "Lists the devices of the project with address, name, description, product and room.",
            [true, false],
            json!({
                "project": project,
                "search": { "type": "string", "description": "Only devices that contain this text" },
                "language": language
            }),
            vec!["project"],
        ),
        tool(
            "get_device",
            "Shows the settings (parameters) of a device that are visible in ETS, with the \
             values they allow, and its \
             group objects with their group addresses.",
            [true, false],
            json!({
                "project": project,
                "address": address,
                "search": {
                    "type": "string",
                    "description": "Only settings and group objects that contain this text"
                },
                "language": language
            }),
            vec!["project", "address"],
        ),
        tool(
            "set_parameter",
            "Changes a setting of a device in the opened project, and others that the product \
             calculates from it. The answer lists what else changes, and which settings and \
             group objects appear or disappear. Neither the file nor the device changes.",
            [false, false],
            json!({
                "project": project,
                "address": address,
                "parameter": { "type": "string", "description": "ID from get_device" },
                "value": { "type": "string", "description": "Value or text of a choice" },
                "remove_links": {
                    "type": "boolean",
                    "description": "The user agreed that group objects which this setting hides \
                        lose their links. Default: false"
                },
                "language": language
            }),
            vec!["project", "address", "parameter", "value"],
        ),
        tool(
            "save_project",
            "Saves the project with all edits as a new file. ETS cannot import it, because it \
             has no valid signature any more.",
            [false, false],
            json!({
                "project": project,
                "path": { "type": "string", "description": "A file that does not exist yet" }
            }),
            vec!["project", "path"],
        ),
        tool(
            "plan_programming",
            "Connects to a device, checks that it is the one of the project, reads the memory \
             with its settings and shows which bytes programming would change. Only reads. \
             Hidden settings that differ in the device are listed and stay as they are. \
             Returns a plan for program_device.",
            [true, false],
            json!({
                "project": project,
                "address": address,
                "interface": interface,
                "language": language
            }),
            vec!["project", "address", "interface"],
        ),
        tool(
            "program_device",
            "Writes the changed settings to the real device, restarts it and reads the memory \
             again. Only call this after the user has seen the changes of the plan and has \
             agreed to them. If it is interrupted, call it again with the same plan.",
            [false, true],
            json!({
                "plan": { "type": "string", "description": "Handle from plan_programming" },
                "user_agreed": {
                    "type": "boolean",
                    "description": "True if the user has agreed to the changes of this plan"
                },
                "telegram_log": {
                    "type": "string",
                    "description": "New file for all telegrams, to compare them with ETS"
                }
            }),
            vec!["plan", "user_agreed"],
        ),
    ];
    // Before the tools that save and program.
    let position = tools.len() - 3;
    let more = devices::list().into_iter().chain(locations::list());
    let more = more.chain(groups::list()).chain(comparison::list());
    tools.splice(position..position, more);
    tools.extend(commissioning);
    tools.push(find_interfaces_tool());
    tools.extend(recording);
    Value::Array(tools)
}

/// `hints` says whether the tool only reads, and whether it can destroy data.
pub(crate) fn tool(
    name: &str,
    description: &str,
    hints: [bool; 2],
    properties: Value,
    required: Vec<&str>,
) -> Value {
    let [read_only, destructive] = hints;
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": read_only, "destructiveHint": destructive }
    })
}

impl Server {
    /// `None` if there is no such tool.
    pub fn call(&mut self, name: &str, arguments: &Value) -> Option<Outcome> {
        let arguments = Arguments(arguments);
        Some(match name {
            "open_project" => self.open_project(&arguments),
            "list_devices" => self.list_devices(&arguments),
            "get_device" => self.get_device(&arguments),
            "set_parameter" => self.set_parameter(&arguments),
            "list_products" => self.list_products(&arguments),
            "add_device" => self.add_device(&arguments),
            "edit_device" => self.edit_device(&arguments),
            "delete_device" => self.delete_device(&arguments),
            "list_locations" => self.list_locations(&arguments),
            "add_location" => self.add_location(&arguments),
            "edit_location" => self.edit_location(&arguments),
            "list_group_addresses" => self.list_group_addresses(&arguments),
            "add_group_address" => self.add_group_address(&arguments),
            "edit_group_address" => self.edit_group_address(&arguments),
            "delete_group_address" => self.delete_group_address(&arguments),
            "link_group_object" => self.link_group_object(&arguments),
            "unlink_group_object" => self.unlink_group_object(&arguments),
            "compare_projects" => self.compare_projects(&arguments),
            "export_comparison" => self.export_comparison(&arguments),
            "save_project" => self.save_project(&arguments),
            "plan_programming" => self.plan_programming(&arguments),
            "program_device" => self.program_device(&arguments),
            "plan_commissioning" => self.plan_commissioning(&arguments),
            "commission_device" => self.commission_device(&arguments),
            "find_interfaces" => find_interfaces(&arguments),
            "start_recording" => self.start_recording(&arguments),
            "read_recording" => self.read_recording(&arguments),
            "control_recording" => self.control_recording(&arguments),
            _ => return None,
        })
    }

    pub(crate) fn handle(&mut self, kind: &str) -> String {
        self.last_handle += 1;
        format!("{kind}-{}", self.last_handle)
    }

    pub(crate) fn project(&mut self, arguments: &Arguments) -> Result<&mut Project, String> {
        let handle = arguments.text("project")?;
        let project = self.projects.get_mut(handle);
        project.ok_or_else(|| not_open(handle))
    }

    pub(crate) fn opened(&self, handle: &str) -> Result<&Project, String> {
        self.projects.get(handle).ok_or_else(|| not_open(handle))
    }

    fn open_project(&mut self, arguments: &Arguments) -> Outcome {
        let path = arguments.text("path")?;
        let password = match (
            arguments.optional("password_file")?,
            arguments.optional("keychain_entry")?,
        ) {
            (None, None) => None,
            (Some(file), None) => Some(secret::read(Path::new(file))?),
            (None, Some(name)) => Some(secret::read_keychain(name)?),
            _ => return Err("give either password_file or keychain_entry".into()),
        };
        let file = match password {
            Some(password) => ProjectFile::open_with_password(path, &password).map_err(text),
            None => ProjectFile::open(path).map_err(|error| match error {
                ProjectError::PasswordProtected => format!(
                    "the project is protected, so {} is needed. Let the user create it and do \
                     not ask for the password",
                    if cfg!(target_os = "macos") {
                        "keychain_entry"
                    } else {
                        "password_file"
                    }
                ),
                error => text(error),
            }),
        }?;
        let answer = json!({ "name": file.name(), "id": file.id() });
        let file_name = Path::new(path).file_name().unwrap_or_default();
        let project = Project {
            file_name: file_name.to_string_lossy().into_owned(),
            original: file.clone(),
            file,
            programmed: HashMap::new(),
        };
        let handle = self.handle("project");
        self.projects.insert(handle.clone(), project);
        let mut answer = answer;
        answer["project"] = json!(handle);
        Ok(answer)
    }

    fn list_devices(&mut self, arguments: &Arguments) -> Outcome {
        let search = arguments.optional("search")?.unwrap_or("").to_lowercase();
        let devices = self
            .project(arguments)?
            .file
            .devices(arguments.language()?)
            .map_err(text)?;
        let devices: Vec<Value> = devices
            .iter()
            .map(|device| {
                json!({
                    "id": device.id,
                    "address": device.address,
                    "name": device.name,
                    "description": device.description,
                    "location": device.location.join(" / "),
                    "manufacturer": device.manufacturer,
                    "product": device.product,
                    "order_number": device.order_number,
                    "application": device.application,
                })
            })
            .filter(|device| {
                let mut values = device.as_object().into_iter().flat_map(|o| o.values());
                values.any(|v| {
                    v.as_str()
                        .is_some_and(|v| v.to_lowercase().contains(&search))
                })
            })
            .collect();
        Ok(json!({ "devices": devices }))
    }

    fn get_device(&mut self, arguments: &Arguments) -> Outcome {
        let search = arguments.optional("search")?.unwrap_or("").to_lowercase();
        let language = arguments.language()?;
        let project = self.project(arguments)?;
        let device = find(&project.file, arguments.text("address")?, language)?;
        let parameters: Vec<Value> = device
            .parameters
            .iter()
            .filter(|p| {
                let all = format!("{} / {} / {}", page(p), p.name, p.value_text());
                all.to_lowercase().contains(&search)
            })
            .map(|p| {
                json!({
                    "id": p.id,
                    "page": page(p),
                    "name": p.name,
                    "value": p.value_text(),
                    "unit": p.suffix,
                    "allowed": p.allowed(),
                    "read_only": p.read_only,
                })
            })
            .collect();
        let style = project.file.groups().style();
        let objects: Vec<Value> = device
            .objects
            .iter()
            .map(|object| group_object(object, style))
            .filter(|object| object.to_string().to_lowercase().contains(&search))
            .collect();
        let mut answer = json!({
            "address": device.address,
            "name": device.name,
            "description": device.description,
            "location": device.location.join(" / "),
            "product": device.product,
            "application": device.application,
            "parameters": parameters,
            "group_objects": objects,
        });
        if let Some(table) = &device.filter_table {
            // For a coupler: what goes from one line to the other.
            answer["filter_table"] = match table {
                Ok(addresses) => addresses.iter().map(|a| a.format(style)).collect(),
                Err(problem) => json!(format!("not known: {problem}")),
            };
        }
        Ok(answer)
    }

    fn set_parameter(&mut self, arguments: &Arguments) -> Outcome {
        let language = arguments.language()?;
        let project = self.project(arguments)?;
        let device = find(&project.file, arguments.text("address")?, language)?;
        let before = project.file.groups().clone();
        let edit = project
            .file
            .set_parameter(
                &device.id,
                arguments.text("parameter")?,
                arguments.text("value")?,
                language,
            )
            .map_err(text)?;
        let style = project.file.groups().style();
        let effects = &edit.effects;
        let mut answer = json!({
            "parameter": edit.name,
            "before": edit.before,
            "after": edit.after,
            "note": "The device keeps the old value until it is programmed.",
        });
        let mut add = |name: &str, entries: Vec<Value>| {
            if !entries.is_empty() {
                answer[name] = entries.into();
            }
        };
        let setting = |p: &Parameter| json!({ "id": p.id, "page": page(p), "name": p.name });
        let changed = effects.changed.iter().map(|(parameter, before)| {
            let mut entry = setting(parameter);
            entry["before"] = json!(before);
            entry["after"] = parameter.value_text().into();
            entry
        });
        add("also_changed", changed.collect());
        let shown = effects.shown.iter().map(|parameter| {
            let mut entry = setting(parameter);
            entry["value"] = parameter.value_text().into();
            entry
        });
        add("now_shown", shown.collect());
        add("now_hidden", effects.hidden.iter().map(setting).collect());
        let object = |object: &GroupObject| group_object(object, style);
        let hidden = &effects.hidden_objects;
        add(
            "group_objects_now_shown",
            effects.shown_objects.iter().map(object).collect(),
        );
        add(
            "group_objects_now_hidden",
            hidden.iter().map(object).collect(),
        );
        if hidden.iter().any(|object| !object.links.is_empty()) {
            if !arguments.flag("remove_links")? {
                *project.file.groups_mut() = before;
                let objects: Vec<Value> = hidden
                    .iter()
                    .filter(|object| !object.links.is_empty())
                    .map(object)
                    .collect();
                let answer = json!({
                    "problem": "Nothing was changed. This setting would hide group objects that \
                        have links, and these links would be deleted. They do not come back when \
                        the setting is changed back. Ask the user, and then set remove_links.",
                    "group_objects": objects,
                });
                return Err(format!("{answer:#}"));
            }
            answer["warning"] = json!("The links of the hidden group objects were deleted.");
        }
        Ok(answer)
    }

    /// Forgets what was planned for a device that is no longer in the project.
    pub(crate) fn forget_device(&mut self, project: &str, device_id: &str) {
        self.plans
            .retain(|_, plan| plan.project != project || plan.device_id != device_id);
        self.commissionings
            .retain(|_, plan| plan.project != project || plan.device_id != device_id);
        if let Some(project) = self.projects.get_mut(project) {
            project.programmed.remove(device_id);
        }
    }

    fn save_project(&mut self, arguments: &Arguments) -> Outcome {
        let path = arguments.text("path")?;
        if Path::new(path).exists() {
            return Err(format!("{path} exists already"));
        }
        let project = self.project(arguments)?;
        let mut file = project.file.clone();
        // An edit of another device can change the filter table of a coupler. The
        // file does not note that.
        for device in project.file.devices("en").map_err(text)? {
            if device.filter_table.is_none() {
                continue;
            }
            let original;
            let old = match project.programmed.get(&device.id) {
                Some((old, _)) => old,
                None => match project.original.device(&device.id, "en") {
                    Ok(device) => {
                        original = device;
                        &original
                    }
                    Err(_) => continue,
                },
            };
            if !device.has_same_objects(old) {
                file.set_links_not_loaded(&device.id).map_err(text)?;
            }
        }
        file.save(path).map_err(text)?;
        Ok(json!({ "saved": path }))
    }

    fn plan_programming(&mut self, arguments: &Arguments) -> Outcome {
        let language = arguments.language()?;
        let project = self.project(arguments)?;
        let address = arguments.text("address")?;
        let device = find(&project.file, address, language)?;
        let image = project.file.device_image(&device.id).map_err(text)?;
        // The file says this too, so it still holds after saving and opening.
        let details = project.file.device_details(&device.id);
        if !details.is_some_and(|details| details.loaded.application) {
            return Err(
                "the device is new: according to the project, ETS has not loaded its \
                 application yet. Use plan_commissioning."
                    .into(),
            );
        }
        let (old_device, old_image) = match project.programmed.get(&device.id) {
            Some((_, image)) => {
                // Read again for the texts in the right language.
                let old = project.programmed[&device.id].0.clone();
                (old, image.clone())
            }
            None => (
                project
                    .original
                    .device(&device.id, language)
                    .map_err(text)?,
                project.original.device_image(&device.id).map_err(text)?,
            ),
        };
        if project.file.has_device_key() {
            return Err(
                "the devices are locked with a key (BCU key), which is not supported".into(),
            );
        }
        let (job, old_job) = jobs((&device, &image), (&old_device, &old_image)).map_err(text)?;
        let has_new_links = !device.has_same_objects(&old_device);
        let interface = interface(arguments, Some(&project.file))?;
        let settings = changed_settings(&project.file, &device, &old_device)?;

        let mut tunnel = connect(&interface)?;
        let before = job.read(&mut tunnel).map_err(text)?;
        let unexpected = old_job.unexpected(&before);
        let changes = job.changes(&before);
        let hidden = hidden_differences(&project.file, &device.id, &job.kept(&before), language)?;
        let mut answer = json!({
            "device": format!("{} {}", device.address, device.name),
            "settings": settings,
            "group_objects": changed_objects(project.file.groups().style(), &device, &old_device),
            "changed_bytes": bytes(&changes),
            "bytes_written": job.bytes_written(&before),
            "memory_before": hex_blocks(&before),
        });
        if device.filter_table.is_some() {
            answer["filter_table"] = filter_table(&project.file, &device, &old_device);
        }
        if !hidden.is_empty() {
            answer["hidden_settings_kept"] = json!({
                "note": "The device has other values than the project for these settings, which \
                    ETS does not show. Programming leaves them as they are. Tell the user.",
                "bytes": hidden,
            });
        }
        if !unexpected.is_empty() {
            let answer = json!({
                "problem": "The device does not have the settings or links of the project file as it \
                    was opened. Programming would also change the bytes below, so there is no plan. \
                    Nothing was written.",
                "unexpected_bytes": unexpected.iter().map(|c| json!({
                    "address": format_place(c.address),
                    "device": format!("{:02X}", c.before),
                    "project": format!("{:02X}", c.after),
                })).collect::<Vec<_>>(),
            });
            return Err(format!("{answer:#}"));
        }
        if changes.is_empty() {
            answer["note"] = json!(
                "The device has all visible settings and links already. There is nothing to do."
            );
            return Ok(answer);
        }
        answer["note"] = json!(
            "Nothing was written. ETS and KnxCraft write all settings or links again, but only \
             the changed bytes get a new content. The device restarts, except for a coupler \
             that does not need it. To undo it, \
             restore the old values and links and program again."
        );
        if device.filter_table.is_some() {
            answer["warning"] = json!(
                "No real coupler was programmed with KnxCraft yet. If that goes wrong, telegrams no \
                 longer get from one line to the other. Tell the user before you ask for the \
                 agreement."
            );
        } else if has_new_links {
            answer["warning"] = json!(
                "Links and group objects have only been programmed on one type of real push button \
                 so far. Other products, and an interrupted download to a real device, have not \
                 been tried. Tell the user before you ask for the agreement."
            );
        }
        let plan = Plan {
            project: arguments.text("project")?.to_owned(),
            device_id: device.id.clone(),
            job,
            before,
            started: false,
            interface,
            device,
            image,
        };
        let handle = self.handle("plan");
        self.plans.insert(handle.clone(), plan);
        answer["plan"] = json!(handle);
        Ok(answer)
    }

    fn program_device(&mut self, arguments: &Arguments) -> Outcome {
        let handle = arguments.text("plan")?;
        let plan = self
            .plans
            .get_mut(handle)
            .ok_or_else(|| format!("no plan {handle}, call plan_programming first"))?;
        if !arguments.is_agreed() {
            return Err("show the changes of the plan to the user and ask first".into());
        }
        // Before anything is sent, so that a wrong path does no harm.
        let log = match arguments.optional("telegram_log")? {
            Some(path) => Some(File::create_new(path).map_err(|e| format!("{path}: {e}"))?),
            None => None,
        };
        let mut tunnel = connect(&plan.interface)?;
        let result = plan
            .job
            .program(&mut tunnel, &plan.before, &mut plan.started);
        let log_error = log.and_then(|log| write_log(log, &tunnel).err());
        let after = result.map_err(text)?;

        let missing = plan.job.changes(&after);
        if !missing.is_empty() {
            return Err(format!(
                "the device was programmed, but these bytes are not as planned: {:#}",
                bytes(&missing)
            ));
        }
        let mut answer = json!({
            "result": "The device was programmed. It restarted if its type needs that. Its memory was read again and \
                holds the settings and links of the project.",
            "changed_bytes": bytes(&differences(&plan.before, &after)),
            "memory_after": hex_blocks(&after),
        });
        if let Some(error) = log_error {
            answer["telegram_log_error"] = json!(error.to_string());
        }
        // A plan is good for one time.
        if let Some(plan) = self.plans.remove(handle)
            && let Some(project) = self.projects.get_mut(&plan.project)
        {
            let current = project.file.device(&plan.device_id, "en").map_err(text)?;
            if current.has_same_settings(&plan.device) {
                project
                    .file
                    .set_parameters_loaded(&plan.device_id)
                    .map_err(text)?;
            }
            if current.has_same_objects(&plan.device) {
                project
                    .file
                    .set_links_loaded(&plan.device_id)
                    .map_err(text)?;
            }
            project
                .programmed
                .insert(plan.device_id, (plan.device, plan.image));
        }
        Ok(answer)
    }
}

/// The arguments of a call.
pub(crate) struct Arguments<'a>(&'a Value);

impl<'a> Arguments<'a> {
    /// Whether the assistant says that the user has agreed.
    pub(crate) fn is_agreed(&self) -> bool {
        self.0.get("user_agreed") == Some(&Value::Bool(true))
    }

    pub(crate) fn text(&self, name: &str) -> Result<&'a str, String> {
        self.optional(name)?
            .ok_or_else(|| format!("the argument {name} is missing"))
    }

    pub(crate) fn optional(&self, name: &str) -> Result<Option<&'a str>, String> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(format!("the argument {name} must be a text")),
        }
    }

    pub(crate) fn flag(&self, name: &str) -> Result<bool, String> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(format!("the argument {name} must be true or false")),
        }
    }

    fn number(&self, name: &str, default: u16) -> Result<u16, String> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(default),
            Some(value) => value
                .as_u64()
                .and_then(|value| u16::try_from(value).ok())
                .filter(|value| *value > 0)
                .ok_or_else(|| format!("the argument {name} must be a positive number")),
        }
    }

    /// A number from 0 on.
    pub(crate) fn count(&self, name: &str, default: u64) -> Result<u64, String> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(default),
            Some(value) => value
                .as_u64()
                .ok_or_else(|| format!("the argument {name} must be a number from 0 on")),
        }
    }

    pub(crate) fn list(&self, name: &str) -> Result<Vec<&'a str>, String> {
        let invalid = || format!("the argument {name} must be a list of texts");
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(entries)) => entries
                .iter()
                .map(|entry| entry.as_str().ok_or_else(invalid))
                .collect(),
            Some(_) => Err(invalid()),
        }
    }

    pub(crate) fn language(&self) -> Result<&'a str, String> {
        Ok(self.optional("language")?.unwrap_or("en"))
    }
}

fn not_open(handle: &str) -> String {
    format!("no open project {handle}, call open_project first")
}

pub(crate) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(crate) fn find(project: &ProjectFile, address: &str, language: &str) -> Result<Device, String> {
    let ids = project.device_ids(address);
    let id = match &ids[..] {
        [id] => id,
        // It may be the ID of a device.
        [] => address,
        _ => {
            return Err(format!(
                "several devices have the address {address}, so give the ID from list_devices"
            ));
        }
    };
    let device = project.device(id, language);
    device.map_err(|error| match error {
        ProjectError::NotFound(_) => format!("no device {address}, see list_devices"),
        error => text(error),
    })
}

fn page(parameter: &Parameter) -> String {
    let mut page = parameter.path.join(" / ");
    if let Some(heading) = &parameter.heading {
        let _ = write!(page, " / {heading}");
    }
    page
}

pub(crate) fn group_object(object: &GroupObject, style: GroupAddressStyle) -> Value {
    let links = object.links.iter();
    json!({
        "id": object.id,
        "number": object.number,
        "name": object.name,
        "function": object.function,
        "group_addresses": links
            .map(|link| format!("{} {}", link.address.format(style), link.name))
            .collect::<Vec<_>>(),
    })
}

/// Hidden settings that the device has with another value.
fn hidden_differences(
    project: &ProjectFile,
    device_id: &str,
    kept: &[Kept],
    language: &str,
) -> Result<Vec<Value>, String> {
    let ids: Vec<_> = kept.iter().flat_map(|k| k.settings.clone()).collect();
    let names = project
        .hidden_setting_names(device_id, &ids, language)
        .map_err(text)?;
    let entries = kept.iter().map(|kept| {
        let settings = kept.settings.iter();
        let settings = settings.map(|id| json!({ "id": id, "name": names.get(id) }));
        json!({
            "address": format_place(kept.address),
            "device": format!("{:02X}", kept.device),
            "project": format!("{:02X}", kept.project),
            "settings": settings.collect::<Vec<_>>(),
        })
    });
    Ok(entries.collect())
}

/// The settings that differ, with their places in the memory of the device.
fn changed_settings(
    project: &ProjectFile,
    device: &Device,
    old: &Device,
) -> Result<Vec<Value>, String> {
    let mut found = Vec::new();
    for parameter in &device.parameters {
        let before = old.parameters.iter().find(|p| p.id == parameter.id);
        if before.is_some_and(|p| p.value == parameter.value) {
            continue;
        }
        let location = project
            .parameter_location(&device.id, &parameter.id)
            .map_err(text)?;
        found.push(json!({
            "page": page(parameter),
            "name": parameter.name,
            "before": before.map_or_else(|| "(hidden)".to_owned(), Parameter::value_text),
            "after": parameter.value_text(),
            "location": location.map(|l| {
                let (byte, bit) = (l.bit_offset / 8, l.bit_offset % 8);
                format!("{} byte {byte} bit {bit}, {} bits", l.segment_id, l.bits)
            }),
        }));
    }
    Ok(found)
}

/// The group objects that differ, with the group addresses before and after.
/// What changes in the filter table of a coupler.
pub(crate) fn filter_table(project: &ProjectFile, device: &Device, old: &Device) -> Value {
    let style = project.groups().style();
    let changed = device.changed_filter(old);
    let list = |wanted: bool| {
        let addresses = changed.iter().filter(|(_, passes)| *passes == wanted);
        let addresses = addresses.map(|(address, _)| address.format(style));
        addresses.collect::<Vec<_>>()
    };
    json!({ "let_through_from_now_on": list(true), "no_longer_let_through": list(false) })
}

fn changed_objects(style: GroupAddressStyle, device: &Device, old: &Device) -> Vec<Value> {
    let visible = |device: &'_ Device| -> Vec<GroupObject> {
        let objects = device.objects.iter().filter(|o| o.number.is_some());
        objects.cloned().collect()
    };
    let (new, old) = (visible(device), visible(old));
    let links = |object: Option<&GroupObject>| match object {
        Some(object) => group_object(object, style)["group_addresses"].take(),
        None => json!("(hidden)"),
    };
    let entry = |object: &GroupObject, before: Option<&GroupObject>, after| {
        json!({
            "number": object.number,
            "name": object.name,
            "function": object.function,
            "before": links(before),
            "after": links(after),
        })
    };
    let mut found = Vec::new();
    for object in &new {
        let before = old.iter().find(|o| o.id == object.id);
        let addresses =
            |object: &GroupObject| object.links.iter().map(|l| l.address).collect::<Vec<_>>();
        if before.is_none_or(|before| addresses(before) != addresses(object)) {
            found.push(entry(object, before, Some(object)));
        }
    }
    let hidden = old.iter().filter(|o| new.iter().all(|n| n.id != o.id));
    found.extend(hidden.map(|object| entry(object, Some(object), None)));
    found
}

/// Without a project, there are no keys for KNX IP Secure.
pub(crate) fn interface(
    arguments: &Arguments,
    project: Option<&ProjectFile>,
) -> Result<Interface, String> {
    let settings = arguments
        .0
        .get("interface")
        .ok_or("the argument interface is missing")?;
    let host = Arguments(settings).text("host")?.to_owned();
    let port = Arguments(settings).number("port", PORT)?;
    let number = Arguments(settings).number("tunnel", 1)?;
    let user = match Arguments(settings).optional("secure_device")? {
        None => None,
        Some(address) => {
            let project = project.ok_or("secure_device needs a project, which has the keys")?;
            let tunnels = project.secure_tunnels(address).map_err(text)?;
            let skips_check = settings.get("skip_identity_check") == Some(&Value::Bool(true));
            let tunnel = tunnels
                .into_iter()
                .find(|tunnel| u16::from(tunnel.number) == number)
                .ok_or_else(|| {
                    format!("the project has no keys for tunnel {number} of {address}")
                })?;
            let identity = match tunnel.device_key {
                _ if skips_check => Identity::Unchecked,
                Some(key) => Identity::Checked(key),
                None => {
                    return Err(format!(
                        "the project has no key to check the identity of {address}. Ask the user \
                         whether to connect with skip_identity_check"
                    ));
                }
            };
            Some(SecureUser {
                // User 1 is for management.
                id: tunnel.number.saturating_add(1),
                key: tunnel.user_key,
                identity,
            })
        }
    };
    Ok(Interface { host, port, user })
}

fn find_interfaces_tool() -> Value {
    tool(
        "find_interfaces",
        "Searches the local network for KNX IP interfaces, for about 3 seconds. The host, port \
         and individual address in the answer are for the argument interface of \
         the other tools. Sends nothing to the bus.",
        [true, false],
        json!({
            "host": {
                "type": "string",
                "description": "Only ask this IP address or name, for example if the search \
                    does not find an interface that should be there"
            },
            "port": { "type": "integer", "description": "Only with host. Default: 3671" }
        }),
        vec![],
    )
}

fn find_interfaces(arguments: &Arguments) -> Outcome {
    let mut found = Vec::new();
    let mut report = |all: &[FoundInterface]| found = all.to_vec();
    match arguments.optional("host")? {
        Some(host) => {
            let addresses = (host, arguments.number("port", PORT)?).to_socket_addrs();
            let mut addresses = addresses.map_err(|error| format!("{host}: {error}"))?;
            let address = addresses.find(SocketAddr::is_ipv4);
            let address = address.ok_or_else(|| format!("{host} has no IPv4 address"))?;
            search_at(address, Duration::from_secs(2), &mut report)
        }
        None => search(&mut report),
    }
    .map_err(text)?;
    let interfaces = found.iter().map(|interface| {
        json!({
            "host": interface.address.ip().to_string(),
            "port": interface.address.port(),
            "name": interface.name,
            "individual_address": interface.individual_address,
            "needs_secure": interface.needs_secure,
        })
    });
    let mut answer = json!({ "interfaces": interfaces.collect::<Vec<_>>() });
    if found.is_empty() {
        answer["note"] = json!(
            "No interface has answered. The search only reaches the network of this computer, \
             and a firewall can block the answers. The user may know the IP address."
        );
    } else if found.iter().any(|f| f.needs_secure != Some(false)) {
        answer["note"] = json!(
            "If needs_secure is true, give the individual_address as secure_device. The project \
             needs the keys of the interface. If it is null, the interface does not tell."
        );
    }
    Ok(answer)
}

pub(crate) fn connect(interface: &Interface) -> Result<Tunnel, String> {
    let failed = |error| format!("{}: {error}", interface.host);
    interface.connect().map_err(failed)
}

fn bytes(changes: &[Change]) -> Value {
    let changes = changes.iter().map(|change| {
        json!({
            "address": format_place(change.address),
            "before": format!("{:02X}", change.before),
            "after": format!("{:02X}", change.after),
        })
    });
    changes.collect()
}

fn hex_blocks(blocks: &[Block]) -> Value {
    let blocks = blocks.iter().map(|block| {
        let data: String = block.data.iter().map(|b| format!("{b:02X}")).collect();
        json!({ "address": format_place(block.address), "data": data })
    });
    blocks.collect()
}

pub(crate) fn write_log(mut log: File, tunnel: &Tunnel) -> std::io::Result<()> {
    for telegram in tunnel.recording() {
        let direction = match telegram.direction {
            Direction::Sent => ">",
            Direction::Received => "<",
        };
        let hex: String = telegram.cemi.iter().map(|b| format!("{b:02X}")).collect();
        writeln!(
            log,
            "{:9.3} {direction} {}  [{hex}]",
            telegram.time.as_secs_f32(),
            describe(&telegram.cemi)
        )?;
    }
    log.sync_all()
}
