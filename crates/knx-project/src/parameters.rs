//! Changes the settings of devices.

use std::collections::{HashMap, HashSet};

use crate::devices;
use crate::groups::find_mut;
use crate::program::{Parameter, Program, same_value};
use crate::xml::Element;
use crate::{Device, Error, GroupAddresses, GroupObject, ProjectFile};

const LIST: &str = "ParameterInstanceRefs";
const ENTRY: &str = "ParameterInstanceRef";

/// A change that was made, with the values as ETS shows them.
#[derive(Debug, Clone)]
pub struct ParameterEdit {
    pub name: String,
    pub before: String,
    pub after: String,
    pub effects: Effects,
}

/// What else an edit changed for the user.
#[derive(Debug, Clone, Default)]
pub struct Effects {
    /// Visible settings with a new value, with the old one as ETS shows it.
    pub changed: Vec<(Parameter, String)>,
    pub shown: Vec<Parameter>,
    pub hidden: Vec<Parameter>,
    pub shown_objects: Vec<GroupObject>,
    /// As they were before. Their links are gone, as in ETS.
    pub hidden_objects: Vec<GroupObject>,
}

impl Effects {
    /// Leaves out the setting `edited`, which the user knows about.
    fn between(old: &Device, new: &Device, edited: &str) -> Self {
        let before: HashMap<_, _> = old.parameters.iter().map(|p| (&p.id, p)).collect();
        let after: HashSet<_> = new.parameters.iter().map(|p| &p.id).collect();
        let mut effects = Self::default();
        for parameter in new.parameters.iter().filter(|p| p.id != edited) {
            match before.get(&parameter.id) {
                None => effects.shown.push(parameter.clone()),
                Some(old) if !same_value(&old.value, &parameter.value) => {
                    effects.changed.push((parameter.clone(), old.value_text()));
                }
                Some(_) => {}
            }
        }
        let hidden = old.parameters.iter().filter(|p| !after.contains(&p.id));
        effects.hidden = hidden.cloned().collect();

        let only_in = |device: &Device, other: &Device| -> Vec<GroupObject> {
            let others = other.objects.iter().filter(|o| o.number.is_some());
            let others: HashSet<_> = others.map(|o| &o.id).collect();
            let objects = device.objects.iter();
            objects
                .filter(|o| o.number.is_some() && !others.contains(&o.id))
                .cloned()
                .collect()
        };
        effects.shown_objects = only_in(new, old);
        effects.hidden_objects = only_in(old, new);
        effects
    }
}

impl ProjectFile {
    /// Changes a visible setting, and all others that the product calculates
    /// from it. `value` is the stored value or the text of a choice, in the
    /// product language `language`.
    ///
    /// Group objects that the change hides lose their links. ETS asks the user
    /// before it does that, and the links do not come back with the setting.
    ///
    /// The device itself keeps the old value until it is programmed.
    pub fn set_parameter(
        &mut self,
        device_id: &str,
        parameter_id: &str,
        value: &str,
        language: &str,
    ) -> Result<ParameterEdit, Error> {
        let device = self.device(device_id, language)?;
        if !device.has_product_data {
            return Err(Error::NoProductData(device_id.to_owned()));
        }
        let parameter = device
            .parameters
            .iter()
            .find(|parameter| parameter.id == parameter_id)
            .ok_or_else(|| Error::NotFound(parameter_id.to_owned()))?;
        if parameter.read_only {
            return Err(Error::NotEditable(parameter.name.clone()));
        }
        let new = parameter.parse(value).ok_or_else(|| Error::InvalidValue {
            parameter: parameter.name.clone(),
            value: value.to_owned(),
            allowed: parameter.allowed(),
        })?;
        let mut edit = ParameterEdit {
            name: parameter.name.clone(),
            before: parameter.value_text(),
            after: parameter.kind.show(&new),
            effects: Effects::default(),
        };
        if same_value(&parameter.value, &new) {
            return Ok(edit);
        }

        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, language)
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(device_id)?;
        let changes = program.with_dependents(
            &devices::stored(&element, Some(&program)),
            parameter_id,
            &new,
        )?;
        let backup = self.groups().clone();
        let store = || {
            for (id, value) in changes {
                self.groups_mut()
                    .store_parameter(device_id, &id, &value, &program)?;
            }
            let after = self.device(device_id, language)?;
            let effects = Effects::between(&device, &after, parameter_id);
            for object in &effects.hidden_objects {
                for link in &object.links {
                    self.groups_mut()
                        .remove_link(device_id, &object.id, &link.id)?;
                }
            }
            Ok(effects)
        };
        match store() {
            Ok(effects) => edit.effects = effects,
            Err(error) => {
                *self.groups_mut() = backup;
                return Err(error);
            }
        }
        Ok(edit)
    }

    /// Notes that the device has all settings now, after programming it.
    pub fn set_parameters_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        self.set_loaded(device_id, "ParametersLoaded")
    }

    /// Notes that the device has all links now, after programming it.
    pub fn set_links_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        self.set_loaded(device_id, "CommunicationPartLoaded")
    }

    /// Notes that the device has other settings or links than the project.
    pub fn set_not_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        self.clear_loaded(device_id, &["CommunicationPartLoaded", "ParametersLoaded"])
    }

    /// The same, only for the links or the filter table of a coupler.
    pub fn set_links_not_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        self.clear_loaded(device_id, &["CommunicationPartLoaded"])
    }

    fn clear_loaded(&mut self, device_id: &str, parts: &[&str]) -> Result<(), Error> {
        let device = self.device_mut(device_id)?;
        for part in parts {
            if device.attribute(part).is_some() {
                device.set_attribute(part, "false", "");
            }
        }
        Ok(())
    }

    /// Notes that a new device has its address and everything else now.
    pub fn set_all_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        let device = self.device_mut(device_id)?;
        for part in [
            "ApplicationProgramLoaded",
            "CommunicationPartLoaded",
            "IndividualAddressLoaded",
            "MediumConfigLoaded",
            "ParametersLoaded",
        ] {
            set_part_loaded(device, part);
        }
        Ok(())
    }

    fn device_mut(&mut self, device_id: &str) -> Result<&mut Element, Error> {
        let (root, _) = self.groups_mut().root_mut();
        let is_device =
            |e: &Element| e.name == "DeviceInstance" && e.attribute("Id") == Some(device_id);
        let found = find_mut(root, 0, &is_device);
        let (device, _) = found.ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
        Ok(device)
    }

    fn set_loaded(&mut self, device_id: &str, part: &str) -> Result<(), Error> {
        set_part_loaded(self.device_mut(device_id)?, part);
        Ok(())
    }

    pub(crate) fn program_document(
        &self,
        application_id: &str,
    ) -> Result<crate::xml::Document, Error> {
        let missing = || Error::NoProductData(application_id.to_owned());
        let (manufacturer, _) = application_id.split_once('_').ok_or_else(missing)?;
        self.document(&format!("{manufacturer}/{application_id}.xml"))?
            .ok_or_else(missing)
    }
}

/// ETS leaves the attribute out if the part is not loaded.
fn set_part_loaded(device: &mut Element, part: &str) {
    // ETS writes the parts in the order of the alphabet, in front of these.
    let next = [
        "CommunicationPartLoaded",
        "IndividualAddressLoaded",
        "MediumConfigLoaded",
        "ParametersLoaded",
        "IsActivityCalculated",
        "LastModified",
        "Puid",
    ];
    let next = next
        .into_iter()
        .skip_while(|n| n.ends_with("Loaded") && *n <= part);
    let next = next.into_iter().find(|n| device.attribute(n).is_some());
    device.set_attribute(part, "true", next.unwrap_or_default());
}

impl GroupAddresses {
    fn store_parameter(
        &mut self,
        device_id: &str,
        parameter_id: &str,
        value: &str,
        program: &Program,
    ) -> Result<(), Error> {
        let (root, layout) = self.root_mut();
        let is_device =
            |e: &Element| e.name == "DeviceInstance" && e.attribute("Id") == Some(device_id);
        let (device, depth) =
            find_mut(root, 0, &is_device).ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
        let is_entry = |e: &Element| {
            e.name == ENTRY
                && e.attribute("RefId").map(|id| program.short(id)) == Some(parameter_id)
        };
        if let Some((entry, _)) = find_mut(device, 0, &is_entry) {
            entry.set_attribute("Value", value, "");
        } else {
            if !device.elements().any(|e| e.name == LIST) {
                device.insert_after(&[], Element::new(LIST, &[]), depth, layout);
            }
            let list = device.elements_mut().find(|e| e.name == LIST);
            let list = list.expect("just added");
            // Older projects write the full ID, so do as the other entries do.
            let full = list
                .elements()
                .filter_map(|e| e.attribute("RefId"))
                .any(|id| program.short(id) != id);
            let id = if full {
                format!("{}_{parameter_id}", program.id())
            } else {
                parameter_id.to_owned()
            };
            let new = Element::new(ENTRY, &[("RefId", &id), ("Value", value)]);
            list.append(new, depth + 1, layout);
        }
        // The device itself still has the old value until it is programmed.
        if device.attribute("ParametersLoaded") == Some("true") {
            device.set_attribute("ParametersLoaded", "false", "");
        }
        Ok(())
    }
}
