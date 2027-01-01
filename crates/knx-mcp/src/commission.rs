//! The tools that load a new device for the first time.

use std::fs::File;

use knx_ip::{
    Interface, assign_address, check_new_device, in_programming_mode, is_used, parse_address,
};
use knx_load::FullDownload;
use serde_json::{Value, json};

use crate::tools::{Arguments, Outcome, Server, connect, find, interface, text, tool, write_log};

pub(crate) struct Plan {
    pub(crate) project: String,
    pub(crate) device_id: String,
    address: u16,
    download: FullDownload,
    interface: Interface,
}

/// `interface` describes the argument of the same name.
pub fn list(interface: &Value) -> Vec<Value> {
    vec![
        tool(
            "plan_commissioning",
            "For a new device that ETS has never loaded: checks that its address is free and that \
             it is the only device in programming mode, or that it has the address already and is \
             empty. Ask the user to press the programming button of the device first. Only reads. \
             Returns a plan for commission_device.",
            [true, false],
            json!({
                "project": { "type": "string", "description": "Handle from open_project" },
                "address": {
                    "type": "string",
                    "description": "Individual address of the device in the project"
                },
                "interface": interface
            }),
            vec!["project", "address", "interface"],
        ),
        tool(
            "commission_device",
            "Gives the new device its individual address, loads its application, settings and \
             links, restarts it and reads its memory again. Only call this after the user has \
             seen the plan and has agreed to it. If it is interrupted, call it again with the \
             same plan.",
            [false, true],
            json!({
                "plan": { "type": "string", "description": "Handle from plan_commissioning" },
                "user_agreed": {
                    "type": "boolean",
                    "description": "True if the user has agreed to this plan"
                },
                "telegram_log": {
                    "type": "string",
                    "description": "New file for all telegrams, to compare them with ETS"
                }
            }),
            vec!["plan", "user_agreed"],
        ),
    ]
}

impl Server {
    pub(crate) fn plan_commissioning(&mut self, arguments: &Arguments) -> Outcome {
        let project = self.project(arguments)?;
        let device = find(&project.file, arguments.text("address")?, "en")?;
        let details = project.file.device_details(&device.id);
        if details.is_some_and(|details| details.loaded.application) {
            return Err(
                "according to the project, the device is loaded already. Use plan_programming."
                    .into(),
            );
        }
        if project.file.has_device_key() {
            return Err(
                "the devices are locked with a key (BCU key), which is not supported".into(),
            );
        }
        let image = project.file.device_image(&device.id).map_err(text)?;
        let download = FullDownload::new(&image).map_err(text)?;
        let address = parse_address(&device.address)
            .ok_or_else(|| format!("{} is no individual address", device.address))?;
        let interface = interface(arguments, Some(&project.file))?;

        let mut tunnel = connect(&interface)?;
        let has_address = is_used(&mut tunnel, address).map_err(text)?;
        if has_address {
            download.check(&mut tunnel).map_err(|error| {
                format!("the device with the address {}: {error}", device.address)
            })?;
        } else {
            let found = in_programming_mode(&mut tunnel).map_err(text)?;
            check_new_device(&found, address).map_err(|error| {
                format!("{error}. Only the new device may be in programming mode.")
            })?;
        }
        let writes = download.writes();
        let mut answer = json!({
            "device": format!("{} {}", device.address, device.name),
            "product": format!("{} {}", device.manufacturer, device.product),
            "address": if has_address {
                "An empty device of this kind has the address already."
            } else {
                "The address is free, and the device in programming mode gets it. Whether it is \
                 the right product is checked after that, before anything is loaded. A wrong \
                 device keeps the address. To correct that, give it another address with ETS."
            },
            "bytes_written": writes.iter().map(|block| block.data.len()).sum::<usize>(),
            "note": "Nothing was written. The device restarts at the end.",
            "warning": "New devices have only been loaded on a simulated bus so far, not on a \
                real one. Tell the user before you ask for the agreement."
        });
        let plan = Plan {
            project: arguments.text("project")?.to_owned(),
            device_id: device.id,
            address,
            download,
            interface,
        };
        if !has_address {
            answer["check_first"] = json!(
                "Tell the user to press the programming button of this one device only, and to \
                 make sure that no other programming LED is on. Two new devices may look like one \
                 on the bus, and then both would get the address."
            );
        }
        let handle = self.handle("commissioning");
        self.commissionings.insert(handle.clone(), plan);
        answer["plan"] = json!(handle);
        Ok(answer)
    }

    pub(crate) fn commission_device(&mut self, arguments: &Arguments) -> Outcome {
        let handle = arguments.text("plan")?;
        let plan = self
            .commissionings
            .get(handle)
            .ok_or_else(|| format!("no plan {handle}, call plan_commissioning first"))?;
        if !arguments.is_agreed() {
            return Err("show the plan to the user and ask first".into());
        }
        let project = self.projects.get_mut(&plan.project);
        let project = project.ok_or("the project of the plan is not open")?;
        let device = project.file.device(&plan.device_id, "en").map_err(text)?;
        let image = project.file.device_image(&device.id).map_err(text)?;
        let current = FullDownload::new(&image).map_err(text)?;
        if current.writes() != plan.download.writes() {
            return Err(
                "the device was changed in the project after the plan. Nothing was sent. Call \
                 plan_commissioning again."
                    .into(),
            );
        }
        // Before anything is sent, so that a wrong path does no harm.
        let log = match arguments.optional("telegram_log")? {
            Some(path) => Some(File::create_new(path).map_err(|e| format!("{path}: {e}"))?),
            None => None,
        };
        let mut tunnel = connect(&plan.interface)?;
        let result = (|| {
            // After an interruption, the device may have its address already.
            if !is_used(&mut tunnel, plan.address).map_err(text)? {
                assign_address(&mut tunnel, plan.address).map_err(text)?;
            }
            plan.download.program(&mut tunnel).map_err(|error| {
                format!("the device has its address, but it is not loaded: {error}")
            })
        })();
        let log_error = log.and_then(|log| write_log(log, &tunnel).err());
        result?;

        project.file.set_all_loaded(&device.id).map_err(text)?;
        project
            .programmed
            .insert(device.id.clone(), (device, image));
        // A plan is good for one time.
        self.commissionings.remove(handle);
        let mut answer = json!({
            "result": "The device has its address, was loaded. It restarted, unless it is a coupler. Its memory was read \
                again and holds what was written. Save the project to keep this state."
        });
        if let Some(error) = log_error {
            answer["telegram_log_error"] = json!(error.to_string());
        }
        Ok(answer)
    }
}
