use crate::program::same_value;
use crate::{Device, Error, Flags, GroupObject, LinkedGroup, Parameter, ProjectFile};

/// The devices of a project, compared with an earlier or original version.
#[derive(Debug, Clone)]
pub struct Comparison {
    pub devices: Vec<DeviceComparison>,
    /// Devices that exist only in the reference.
    pub removed: Vec<Device>,
}

#[derive(Debug, Clone)]
pub struct DeviceComparison {
    pub device: Device,
    pub state: DeviceState,
    /// Address, name and description in the reference, if they differ.
    pub old_address: Option<String>,
    pub old_name: Option<String>,
    pub old_description: Option<String>,
    /// One entry for each of `device.parameters`.
    pub parameters: Vec<ParameterChange>,
    /// One entry for each of `device.objects`.
    pub objects: Vec<ObjectChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Unchanged,
    Changed,
    /// The device does not exist in the reference.
    New,
    /// The reference has another product or another version of the application
    /// program at this place. Its settings cannot be compared.
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterChange {
    /// Same value as in the reference, or as in a newly added device. Also for
    /// settings that ETS only displays.
    None,
    /// The value has to be set. Holds the text of the value before.
    Changed(String),
}

/// The parts of a group object that differ, with their value before.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObjectChange {
    pub links: Option<Vec<LinkedGroup>>,
    pub flags: Option<Flags>,
    pub description: Option<String>,
}

impl ObjectChange {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// Compares the devices of `project` with those of `reference`.
///
/// The question behind it is what a user has to enter in ETS to get from the
/// reference to the project. For new and replaced devices, that is everything
/// that differs from a newly added device. A setting that was hidden in the reference counts
/// as changed only if its value there, though hidden, was another one.
pub fn compare(
    project: &ProjectFile,
    reference: &ProjectFile,
    language: &str,
) -> Result<Comparison, Error> {
    let same_project = project.is_version_of(reference);
    let devices = project.devices(language)?;
    let (matches, removed) =
        match_devices(&devices, reference.devices(language)?, same_project, |d| d);
    Ok(Comparison {
        devices: devices
            .into_iter()
            .zip(matches)
            .map(|(device, old)| compare_device(device, old.as_ref()))
            .collect(),
        removed,
    })
}

/// Finds the old device for each of `devices`, and those that are left over.
pub(crate) fn match_devices<D>(
    devices: &[D],
    old_devices: Vec<D>,
    same_project: bool,
    get: impl Fn(&D) -> &Device,
) -> (Vec<Option<D>>, Vec<D>) {
    let mut old_devices: Vec<Option<D>> = old_devices.into_iter().map(Some).collect();
    let mut take = |test: &dyn Fn(&Device) -> bool| {
        let mut slots = old_devices.iter_mut();
        let slot = slots.find(|slot| slot.as_ref().is_some_and(|old| test(get(old))));
        slot?.take()
    };
    // IDs mean the same device only within one project. An import can assign new
    // ones, so the address is the second choice.
    let mut matches: Vec<Option<D>> = devices
        .iter()
        .map(|device| take(&|old| same_project && short_id(old) == short_id(get(device))))
        .collect();
    for (device, found) in devices.iter().zip(&mut matches) {
        let address = &get(device).address;
        if found.is_none() && !address.contains('-') {
            *found = take(&|old| old.address == *address);
        }
    }
    (matches, old_devices.into_iter().flatten().collect())
}

/// Whether both have the same product and version of the application program,
/// so that their settings mean the same.
pub(crate) fn is_comparable(device: &Device, other: &Device) -> bool {
    other.application_id == device.application_id
        && other.order_number == device.order_number
        && other.product == device.product
}

/// The ID without the project, `DI-3`.
fn short_id(device: &Device) -> &str {
    device.id.rsplit_once('_').map_or(&device.id, |(_, id)| id)
}

fn compare_device(device: Device, old: Option<&Device>) -> DeviceComparison {
    let differs = |old: Option<&String>, new: &String| old.filter(|old| *old != new).cloned();
    let old_address = differs(old.map(|old| &old.address), &device.address);
    let old_name = differs(old.map(|old| &old.name), &device.name);
    let old_description = differs(old.map(|old| &old.description), &device.description);

    let comparable = old.filter(|old| is_comparable(&device, old));
    let parameters: Vec<_> = device
        .parameters
        .iter()
        .map(|parameter| compare_parameter(parameter, comparable))
        .collect();
    let objects: Vec<_> = device
        .objects
        .iter()
        .map(|object| compare_object(object, comparable))
        .collect();

    let state = match (old, comparable) {
        (None, _) => DeviceState::New,
        (Some(_), None) => DeviceState::Replaced,
        _ if old_address.is_some()
            || old_name.is_some()
            || old_description.is_some()
            || parameters.iter().any(|c| *c != ParameterChange::None)
            || objects.iter().any(|c| !c.is_none()) =>
        {
            DeviceState::Changed
        }
        _ => DeviceState::Unchanged,
    };
    DeviceComparison {
        device,
        state,
        old_address,
        old_name,
        old_description,
        parameters,
        objects,
    }
}

fn compare_parameter(parameter: &Parameter, old: Option<&Device>) -> ParameterChange {
    // Nobody can enter these. They follow from other settings.
    if parameter.read_only {
        return ParameterChange::None;
    }
    let visible = old.and_then(|old| old.parameters.iter().find(|p| p.id == parameter.id));
    let old_value = visible
        .map(|old| old.value.as_str())
        .or_else(|| old?.stored.get(&parameter.id).map(String::as_str))
        .unwrap_or(&parameter.default);
    if same_value(old_value, &parameter.value) {
        ParameterChange::None
    } else {
        ParameterChange::Changed(parameter.kind.show(old_value))
    }
}

fn compare_object(object: &GroupObject, old: Option<&Device>) -> ObjectChange {
    let old = old.and_then(|old| old.objects.iter().find(|o| o.id == object.id));
    let old_links = old.map_or(&[][..], |old| &old.links);
    let old_flags = old.map_or(object.default_flags, |old| old.flags);
    let old_description = old.map_or("", |old| &old.description);
    let addresses =
        |links: &[LinkedGroup]| links.iter().map(|link| link.address).collect::<Vec<_>>();
    ObjectChange {
        links: (addresses(old_links) != addresses(&object.links)).then(|| old_links.to_vec()),
        flags: (old_flags != object.flags).then_some(old_flags),
        description: (old_description != object.description).then(|| old_description.to_owned()),
    }
}
