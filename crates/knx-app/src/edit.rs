//! Changes to the project that the user can make.
//!
//! An edit works on a copy of the project, so that it can run in the
//! background and be dropped if the user does not agree to its effects.

use std::sync::Arc;

use knx_project::{
    DatapointType, Error, GroupAddress, GroupAddressStyle, Product, ProductFile, ProjectFile,
    Property, Step,
};

use crate::model::{Model, Selection, device_label, join};

/// Texts are as the user typed them. The IDs are those of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    SetParameter {
        device: String,
        parameter: String,
        value: String,
    },
    SetProperty {
        id: String,
        property: Property,
        value: String,
    },
    SetAddress {
        id: String,
        address: String,
    },
    SetType {
        id: String,
        datapoint_type: String,
    },
    Add {
        kind: NewKind,
        address: String,
        name: String,
        datapoint_type: String,
    },
    AddDevice(Box<NewDevice>),
    AddLocation {
        /// ID of the location around it, if there is one.
        parent: Option<String>,
        /// As ETS stores it, for example `Room`.
        kind: &'static str,
        name: String,
    },
    DeleteGroup(String),
    DeleteRange(String),
    Link(LinkId),
    Unlink(LinkId),
    /// Makes the group address the one that the object sends to.
    Send(LinkId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDevice {
    /// ID of the part of the building, if there is one.
    pub place: Option<String>,
    pub address: String,
    pub name: String,
    pub product: Product,
    /// Where the product comes from, if the project does not have it.
    pub source: Option<Arc<ProductFile>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkId {
    pub device: String,
    pub object: String,
    pub group: String,
}

/// What can be added to the group addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    MainGroup,
    MiddleGroup,
    Group,
}

/// The project after an edit, with the way back.
pub struct Edited {
    pub version: Version,
    pub change: Change,
    /// Links that were deleted without the user asking for it.
    pub lost_links: Vec<String>,
    /// How many other settings have a new value.
    pub other_settings: usize,
    /// Something new to show.
    pub select: Option<Selection>,
}

/// A version of the project with what the user interface shows of it.
pub struct Version {
    pub file: ProjectFile,
    pub model: Model,
}

/// An edit for the list of things that can be undone.
#[derive(Debug, Clone)]
pub struct Change {
    pub back: Step,
    pub forward: Step,
    /// IDs of the devices to read again.
    pub devices: Vec<String>,
}

impl Edit {
    pub fn apply(&self, old: &ProjectFile, model: &Model, language: &str) -> Result<Edited, Error> {
        let mut file = old.clone();
        let mut devices = Vec::new();
        let mut lost_links = Vec::new();
        let mut other_settings = 0;
        let mut select = None;
        match self {
            Self::SetParameter {
                device,
                parameter,
                value,
            } => {
                let effects = file
                    .set_parameter(device, parameter, value, language)?
                    .effects;
                other_settings = effects.changed.len();
                devices.push(device.clone());
                for object in effects.hidden_objects {
                    let number = object.number.map(|n| n.to_string()).unwrap_or_default();
                    let name = join(&[&number, &object.name, &object.function], " ");
                    lost_links.extend(object.links.iter().map(|link| {
                        let address = link.address.format(model.style);
                        format!("{name} – {}", join(&[&address, &link.name], " "))
                    }));
                }
            }
            Self::SetProperty {
                id,
                property,
                value,
            } => {
                file.set_property(id, *property, value.trim())?;
                if model.device(id).is_some() {
                    devices.push(id.clone());
                }
            }
            Self::SetAddress { id, address } => {
                let address = GroupAddress::parse(address.trim(), model.style)?;
                file.groups_mut().set_address(id, address)?;
            }
            Self::SetType { id, datapoint_type } => {
                let datapoint_type = parse_type(datapoint_type)?;
                file.groups_mut().set_datapoint_type(id, datapoint_type)?;
            }
            Self::Add {
                kind,
                address,
                name,
                datapoint_type,
            } => {
                let (groups, address, name) = (file.groups_mut(), address.trim(), name.trim());
                select = Some(match kind {
                    NewKind::MainGroup => {
                        let main = number(address)?;
                        Selection::Range(groups.add_main_group(main, name)?)
                    }
                    NewKind::MiddleGroup => {
                        let parts = address.split_once('/');
                        let (main, middle) =
                            parts.ok_or_else(|| Error::InvalidAddress(address.to_owned()))?;
                        let (main, middle) = (number(main)?, number(middle)?);
                        Selection::Range(groups.add_middle_group(main, middle, name)?)
                    }
                    NewKind::Group => {
                        let address = GroupAddress::parse(address, model.style)?;
                        let datapoint_type = parse_type(datapoint_type)?;
                        Selection::Group(groups.add_group(address, name, datapoint_type)?)
                    }
                });
            }
            Self::AddDevice(new) => {
                if let Some(source) = &new.source {
                    file.import_product(source, &new.product)?;
                }
                let id = file.add_device(new.address.trim(), &new.product, new.name.trim())?;
                if let Some(place) = &new.place {
                    file.place_device(&id, place)?;
                }
                select = Some(Selection::Device(id.clone()));
                devices.push(id);
            }
            Self::AddLocation { parent, kind, name } => {
                let id = file.add_location(parent.as_deref(), kind, name.trim())?;
                select = Some(Selection::Place(id));
            }
            Self::DeleteGroup(id) => {
                for usage in model.uses(id) {
                    let (device, object) = model.object(*usage);
                    file.groups_mut().remove_link(&device.id, &object.id, id)?;
                    devices.push(device.id.clone());
                    let number = object.number.map(|n| n.to_string()).unwrap_or_default();
                    lost_links.push(format!(
                        "{} – {}",
                        device_label(device),
                        join(&[&number, &object.name, &object.function], " ")
                    ));
                }
                devices.dedup();
                file.groups_mut().remove_group(id)?;
            }
            Self::DeleteRange(id) => file.groups_mut().remove_range(id)?,
            Self::Link(link) => {
                let all = model.devices.iter().map(|device| &**device);
                file.add_link_among(all, &link.device, &link.object, &link.group)?;
                devices.push(link.device.clone());
            }
            Self::Unlink(link) => {
                let groups = file.groups_mut();
                groups.remove_link(&link.device, &link.object, &link.group)?;
                devices.push(link.device.clone());
            }
            Self::Send(link) => {
                let groups = file.groups_mut();
                groups.set_sending_link(&link.device, &link.object, &link.group)?;
                devices.push(link.device.clone());
            }
        }
        Ok(Edited {
            change: Change {
                back: file.step_to(old),
                forward: old.step_to(&file),
                devices: devices.clone(),
            },
            version: Version {
                model: model.updated(&file, &devices, language)?,
                file,
            },
            lost_links,
            other_settings,
            select,
        })
    }
}

/// Undoes an edit, or makes it again.
pub fn go(
    file: &ProjectFile,
    model: &Model,
    step: &Step,
    devices: &[String],
    language: &str,
) -> Result<Version, Error> {
    let mut file = file.clone();
    file.go(step)?;
    let model = model.updated(&file, devices, language)?;
    Ok(Version { file, model })
}

fn number(text: &str) -> Result<u16, Error> {
    let is_number = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let number = text.parse().ok().filter(|_| is_number);
    number.ok_or_else(|| Error::InvalidAddress(text.to_owned()))
}

/// Accepts `1.001`, and `1` or `1.*` for a type without subtype.
pub fn parse_type(text: &str) -> Result<Option<DatapointType>, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let main = text.strip_suffix(".*").unwrap_or(text);
    if main.bytes().all(|b| b.is_ascii_digit()) {
        let main = main.parse();
        let main = main.map_err(|_| Error::InvalidDatapointType(text.to_owned()))?;
        return Ok(Some(DatapointType { main, sub: None }));
    }
    text.parse().map(Some)
}

impl Model {
    /// An unused address for something new, near the selection.
    pub fn free_address(&self, kind: NewKind, selection: &Selection) -> String {
        let main = self
            .ranges
            .iter()
            .find(|main| match selection {
                Selection::Range(id) => {
                    main.id == *id || main.ranges.iter().any(|middle| middle.id == *id)
                }
                Selection::Group(id) => self
                    .group(id)
                    .is_some_and(|g| (main.start..=main.end).contains(&g.address.raw())),
                _ => false,
            })
            .or(self.ranges.first());
        match (kind, main) {
            (NewKind::MainGroup, _) => {
                let is_used = |n: &u16| self.ranges.iter().any(|range| range.start >> 11 == *n);
                let free = (0..32).find(|n| !is_used(n));
                free.map(|n| n.to_string()).unwrap_or_default()
            }
            (NewKind::MiddleGroup, Some(main)) => {
                let is_used = |n: &u16| main.ranges.iter().any(|r| r.start >> 8 & 7 == *n);
                let free = (0..8).find(|n| !is_used(n));
                free.map(|n| format!("{}/{n}", main.start >> 11))
                    .unwrap_or_default()
            }
            (NewKind::Group, Some(main)) => {
                let range = match self.style {
                    GroupAddressStyle::ThreeLevel => {
                        let middle = main.ranges.iter().find(|middle| match selection {
                            Selection::Range(id) => middle.id == *id,
                            Selection::Group(id) => middle.groups.iter().any(|g| g.id == *id),
                            _ => false,
                        });
                        middle.or(main.ranges.first())
                    }
                    _ => Some(main),
                };
                let Some(range) = range else {
                    return String::new();
                };
                let mut used: Vec<_> = range.groups.iter().map(|g| g.address.raw()).collect();
                used.sort_unstable();
                // Behind the last one or, if there is no room, in a gap. Like
                // ETS, start with 1 in an empty group.
                let after = used
                    .last()
                    .map_or(range.start | 1, |last| last.saturating_add(1));
                let mut free = (after..=range.end).chain(range.start.max(1)..=range.end);
                let free = free.find(|raw| used.binary_search(raw).is_err());
                let address = free.and_then(|raw| GroupAddress::new(raw).ok());
                address.map(|a| a.format(self.style)).unwrap_or_default()
            }
            (_, None) => String::new(),
        }
    }
}
