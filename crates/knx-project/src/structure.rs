//! The buildings and the topology of a project, and the properties that only
//! describe an entry.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::devices::find_devices;
use crate::groups::{check_name, find_mut};
use crate::rtf::plain_text;
use crate::xml::Element;
use crate::{Error, ProjectFile};

/// Something that contains devices: a part of a building or of the topology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    pub kind: PlaceKind,
    pub name: String,
    /// The address of an area or line, or the number that the user gave a room.
    pub number: String,
    pub description: String,
    pub comment: String,
    /// ID of the medium of a line, for example `MT-0` for twisted pair.
    pub medium: Option<String>,
    pub places: Vec<Place>,
    /// IDs of the devices directly in this place.
    pub devices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceKind {
    Area,
    Line,
    /// Part of a building with its type as ETS stores it, for example `Room`.
    Space(String),
}

/// The types of locations that can be added to one of type `parent`, or to the
/// project itself. The most likely one is first.
pub fn location_types(parent: Option<&str>) -> &'static [&'static str] {
    match parent {
        None => &["Building", "Area", "Ground"],
        Some("Area" | "Ground") => &[
            "Building",
            "Area",
            "Floor",
            "Room",
            "Corridor",
            "Stairway",
            "DistributionBoard",
        ],
        Some("Building" | "BuildingPart") => &[
            "Floor",
            "BuildingPart",
            "Room",
            "Corridor",
            "Stairway",
            "DistributionBoard",
        ],
        Some("Floor" | "Corridor" | "Stairway") => {
            &["Room", "Corridor", "Stairway", "DistributionBoard"]
        }
        Some("Room") => &["DistributionBoard"],
        Some(_) => &[],
    }
}

/// Properties of a group address, or of a main or middle group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDetails {
    pub description: String,
    pub comment: String,
    pub central: bool,
    /// Line couplers let the telegrams through without a filter.
    pub unfiltered: bool,
    /// `Auto`, `On` or `Off`. `None` if the project does not say.
    pub security: Option<String>,
}

/// Properties of a device that neither its settings nor its links use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDetails {
    pub comment: String,
    pub installation_hints: String,
    /// For example `00FA:12345678`.
    pub serial_number: Option<String>,
    /// Date and time as ETS stores them.
    pub last_modified: Option<String>,
    pub last_download: Option<String>,
    pub loaded: Loaded,
}

/// The parts that ETS has loaded into the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Loaded {
    pub address: bool,
    pub application: bool,
    pub parameters: bool,
    pub group_objects: bool,
}

impl ProjectFile {
    /// The areas with their lines, in file order. Devices without a line are
    /// not included.
    pub fn topology(&self) -> Vec<Place> {
        let mut places = Vec::new();
        find_topology(self.groups().root(), &mut places);
        places
    }

    /// The buildings with their floors, rooms and so on, in file order.
    /// Devices without a location are not included.
    pub fn buildings(&self) -> Vec<Place> {
        let mut places = Vec::new();
        find_spaces(self.groups().root(), &mut places);
        places
    }

    /// Adds a building, floor, room and so on, and returns its ID.
    ///
    /// `parent` is the ID of the location around it, if there is one. `kind` is
    /// one of the [`location_types`] for it.
    pub fn add_location(
        &mut self,
        parent: Option<&str>,
        kind: &str,
        name: &str,
    ) -> Result<String, Error> {
        const SPACES: [&str; 2] = ["Space", "BuildingPart"];
        self.groups().check_format()?;
        check_name(name)?;
        let groups = self.groups_mut();
        let (id, puid) = groups.new_ids("BP")?;
        let puid_text = puid.to_string();
        let new = |element: &str| {
            let attributes = [
                ("Type", kind),
                ("Id", &id),
                ("Name", name),
                ("Puid", &puid_text),
            ];
            Element::new(element, &attributes)
        };
        let check = |parent: Option<&str>| match location_types(parent).contains(&kind) {
            true => Ok(()),
            false => Err(Error::WrongLocation(kind.to_owned())),
        };
        let (root, layout) = groups.root_mut();
        if let Some(parent) = parent {
            let is_parent =
                |e: &Element| SPACES.contains(&&*e.name) && e.attribute("Id") == Some(parent);
            let (parent, depth) =
                find_mut(root, 0, &is_parent).ok_or_else(|| Error::NotFound(parent.to_owned()))?;
            check(parent.attribute("Type"))?;
            let child = new(&parent.name);
            // In front of the devices.
            parent.insert_after(&SPACES, child, depth, layout);
        } else {
            check(None)?;
            let is_list = |e: &Element| matches!(e.name.as_str(), "Locations" | "Buildings");
            if find_mut(root, 0, &is_list).is_none() {
                let (installation, depth) = find_mut(root, 0, &|e| e.name == "Installation")
                    .ok_or_else(|| Error::NotFound("Installation".to_owned()))?;
                let list = Element::new("Locations", &[]);
                installation.insert_after(&["Topology"], list, depth, layout);
            }
            let (list, depth) = find_mut(root, 0, &is_list).expect("it was just added");
            let is_old = list.name == "Buildings";
            list.append(new(SPACES[usize::from(is_old)]), depth, layout);
        }
        groups.set_last_used_puid(puid);
        Ok(id)
    }

    /// Properties of a group address, or of a main or middle group.
    pub fn group_details(&self, id: &str) -> Option<GroupDetails> {
        let element = find(self.groups().root(), &["GroupAddress", "GroupRange"], id)?;
        let flag = |name| matches!(element.attribute(name), Some("true" | "1"));
        Some(GroupDetails {
            description: text(element, "Description"),
            comment: plain_text(&text(element, "Comment")),
            central: flag("Central"),
            unfiltered: flag("Unfiltered"),
            security: element.attribute("Security").map(str::to_owned),
        })
    }

    /// What ETS has loaded into each device, by the ID of the device.
    pub fn loaded_parts(&self) -> HashMap<String, Loaded> {
        let mut devices = Vec::new();
        find_devices(self.groups().root(), ["-", "-"], &mut devices);
        let parts = devices.into_iter().filter_map(|(_, element)| {
            let id = element.attribute("Id")?;
            Some((id.to_owned(), loaded(element)))
        });
        parts.collect()
    }

    pub fn device_details(&self, id: &str) -> Option<DeviceDetails> {
        let element = find(self.groups().root(), &["DeviceInstance"], id)?;
        let filled = |name| {
            let value = element.attribute(name).filter(|value| !value.is_empty());
            value.map(str::to_owned)
        };
        Some(DeviceDetails {
            comment: plain_text(&text(element, "Comment")),
            installation_hints: plain_text(&text(element, "InstallationHints")),
            serial_number: element.attribute("SerialNumber").and_then(serial_number),
            last_modified: filled("LastModified"),
            last_download: filled("LastDownload"),
            loaded: loaded(element),
        })
    }
}

fn loaded(device: &Element) -> Loaded {
    let flag = |name| matches!(device.attribute(name), Some("true" | "1"));
    Loaded {
        address: flag("IndividualAddressLoaded"),
        application: flag("ApplicationProgramLoaded"),
        parameters: flag("ParametersLoaded"),
        group_objects: flag("CommunicationPartLoaded"),
    }
}

fn text(element: &Element, attribute: &str) -> String {
    element.attribute(attribute).unwrap_or_default().to_owned()
}

fn find<'a>(element: &'a Element, names: &[&str], id: &str) -> Option<&'a Element> {
    if names.contains(&element.name.as_str()) && element.attribute("Id") == Some(id) {
        return Some(element);
    }
    element.elements().find_map(|child| find(child, names, id))
}

fn place(element: &Element, kind: PlaceKind, number: &str) -> Place {
    Place {
        id: text(element, "Id"),
        kind,
        name: text(element, "Name"),
        number: text(element, number),
        description: text(element, "Description"),
        comment: plain_text(&text(element, "Comment")),
        medium: None,
        places: Vec::new(),
        devices: Vec::new(),
    }
}

fn find_topology(element: &Element, found: &mut Vec<Place>) {
    for child in element.elements() {
        match child.name.as_str() {
            "Area" => {
                let mut area = place(child, PlaceKind::Area, "Address");
                find_topology(child, &mut area.places);
                found.push(area);
            }
            "Line" => {
                let mut line = place(child, PlaceKind::Line, "Address");
                line.medium = medium(child);
                line_devices(child, &mut line.devices);
                found.push(line);
            }
            "DeviceInstance" => {}
            _ => find_topology(child, found),
        }
    }
}

/// Since ETS 6, the medium belongs to the segments of a line.
fn medium(line: &Element) -> Option<String> {
    let segments = line.elements().filter(|e| e.name == "Segment");
    let medium = [line]
        .into_iter()
        .chain(segments)
        .find_map(|e| e.attribute("MediumTypeRefId"));
    medium.map(str::to_owned)
}

fn line_devices(element: &Element, found: &mut Vec<String>) {
    for child in element.elements() {
        if child.name == "DeviceInstance" {
            found.extend(child.attribute("Id").map(str::to_owned));
        } else {
            line_devices(child, found);
        }
    }
}

fn find_spaces(element: &Element, found: &mut Vec<Place>) {
    for child in element.elements() {
        if matches!(child.name.as_str(), "Space" | "BuildingPart") {
            let kind = PlaceKind::Space(text(child, "Type"));
            let mut space = place(child, kind, "Number");
            space.devices = child
                .elements()
                .filter(|e| e.name == "DeviceInstanceRef")
                .filter_map(|e| e.attribute("RefId").map(str::to_owned))
                .collect();
            find_spaces(child, &mut space.places);
            found.push(space);
        } else {
            find_spaces(child, found);
        }
    }
}

/// Six bytes in Base64: two for the manufacturer, four for the number.
fn serial_number(stored: &str) -> Option<String> {
    let bytes = STANDARD.decode(stored).ok()?;
    let [a, b, rest @ ..] = bytes.as_slice() else {
        return None;
    };
    if rest.len() != 4 || bytes.iter().all(|byte| *byte == 0) {
        return None;
    }
    let rest: String = rest.iter().map(|byte| format!("{byte:02X}")).collect();
    Some(format!("{a:02X}{b:02X}:{rest}"))
}
