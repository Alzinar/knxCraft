//! Changes the settings of devices.

use crate::groups::find_mut;
use crate::program::{Program, same_value};
use crate::xml::Element;
use crate::{Error, GroupAddresses, ProjectFile};

const LIST: &str = "ParameterInstanceRefs";
const ENTRY: &str = "ParameterInstanceRef";

/// A change that was made, with the values as ETS shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterEdit {
    pub name: String,
    pub before: String,
    pub after: String,
}

impl ProjectFile {
    /// Changes a visible setting. `value` is the stored value or the text of a
    /// choice, in the product language `language`.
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
        let edit = ParameterEdit {
            name: parameter.name.clone(),
            before: parameter.value_text(),
            after: parameter.kind.show(&new),
        };
        if same_value(&parameter.value, &new) {
            return Ok(edit);
        }

        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, language)
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        if program.has_dependents(parameter_id) {
            return Err(Error::HasDependents(parameter.name.clone()));
        }
        self.groups_mut()
            .store_parameter(device_id, parameter_id, &new, &program)?;
        Ok(edit)
    }

    /// Notes that the device has all settings now, after programming it.
    pub fn set_parameters_loaded(&mut self, device_id: &str) -> Result<(), Error> {
        let (root, _) = self.groups_mut().root_mut();
        let is_device =
            |e: &Element| e.name == "DeviceInstance" && e.attribute("Id") == Some(device_id);
        let (device, _) =
            find_mut(root, 0, &is_device).ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
        if device.attribute("ParametersLoaded").is_some() {
            device.set_attribute("ParametersLoaded", "true", "");
        }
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

impl Program<'_> {
    /// Whether an `Assign` calculates other settings from this one. ETS stores
    /// their results, which would have to be updated as well.
    fn has_dependents(&self, parameter_id: &str) -> bool {
        // Module instances have longer IDs, so compare the end only. That may
        // find too many, never too few.
        let last = |id: &str| -> Option<String> {
            let parameter = self.get(id)?.attribute("RefId")?;
            parameter.rsplit('_').next().map(str::to_owned)
        };
        let mut parts = parameter_id.rsplit('_').skip(1);
        let Some(own) = parts.next() else {
            return true;
        };
        let is_own = |id: Option<&str>| id.and_then(last).as_deref() == Some(own);
        self.root().any(&mut |e| match e.name.as_str() {
            "Assign" => is_own(e.attribute("SourceParamRefRef")),
            "choose" => {
                is_own(e.attribute("ParamRefId")) && e.any(&mut |inner| inner.name == "Assign")
            }
            _ => false,
        })
    }
}
