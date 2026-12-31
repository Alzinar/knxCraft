//! What a project knows about the addresses in telegrams.

use std::collections::{HashMap, HashSet};

use knx_ip::{format_address, parse_address};
use knx_project::{DatapointType, Device, GroupAddress, GroupAddressStyle, GroupRange, Place};

use crate::{Language, Telegram, describe_value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Time,
    Destination,
    DestinationName,
    Source,
    SourceName,
    Service,
    Value,
}

impl Column {
    pub const ALL: [Self; 7] = [
        Self::Time,
        Self::Destination,
        Self::DestinationName,
        Self::Source,
        Self::SourceName,
        Self::Service,
        Self::Value,
    ];
}

/// A telegram in words, in the order of [`Column::ALL`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row(pub [String; 7]);

impl Row {
    pub fn text(&self, column: Column) -> &str {
        &self.0[column as usize]
    }
}

struct Group {
    name: String,
    datapoint_type: Option<DatapointType>,
}

/// Names and places of the addresses. The default knows no project.
pub struct Names {
    style: GroupAddressStyle,
    groups: HashMap<u16, Group>,
    devices: HashMap<u16, String>,
    /// By the ID of a location: the devices directly in it, and the group
    /// addresses that they use.
    places: HashMap<String, Members>,
}

#[derive(Default)]
pub(crate) struct Members {
    pub devices: HashSet<u16>,
    pub groups: HashSet<u16>,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            style: GroupAddressStyle::ThreeLevel,
            groups: HashMap::new(),
            devices: HashMap::new(),
            places: HashMap::new(),
        }
    }
}

impl Names {
    pub fn new<'a>(
        style: GroupAddressStyle,
        ranges: &[GroupRange],
        buildings: &[Place],
        devices: impl IntoIterator<Item = &'a Device>,
    ) -> Self {
        let mut names = Self {
            style,
            ..Self::default()
        };
        names.add_groups(ranges);
        let mut by_id = HashMap::new();
        for device in devices {
            let address = parse_address(&device.address);
            if let Some(address) = address {
                let name = device.display_name().to_owned();
                names.devices.entry(address).or_insert(name);
            }
            let mut used = HashSet::new();
            for object in &device.objects {
                for link in &object.links {
                    let raw = link.address.raw();
                    used.insert(raw);
                    let Some(group) = names.groups.get_mut(&raw) else {
                        continue;
                    };
                    // Many projects only have types at the group objects.
                    if group.datapoint_type.is_none() {
                        group.datapoint_type = first_type(object.datapoint_type.as_deref());
                    }
                }
            }
            by_id.insert(device.id.as_str(), (address, used));
        }
        names.add_places(buildings, &by_id);
        names
    }

    fn add_groups(&mut self, ranges: &[GroupRange]) {
        for range in ranges {
            self.add_groups(&range.ranges);
            for group in &range.groups {
                let entry = Group {
                    name: group.name.clone(),
                    datapoint_type: first_type(group.datapoint_type.as_deref()),
                };
                self.groups.insert(group.address.raw(), entry);
            }
        }
    }

    fn add_places(
        &mut self,
        places: &[Place],
        devices: &HashMap<&str, (Option<u16>, HashSet<u16>)>,
    ) {
        for place in places {
            let mut members = Members::default();
            for id in &place.devices {
                if let Some((address, groups)) = devices.get(id.as_str()) {
                    members.devices.extend(address);
                    members.groups.extend(groups);
                }
            }
            self.places.insert(place.id.clone(), members);
            self.add_places(&place.places, devices);
        }
    }

    pub(crate) fn members<'a>(
        &'a self,
        places: impl IntoIterator<Item = &'a String>,
    ) -> impl Iterator<Item = &'a Members> {
        places.into_iter().filter_map(|id| self.places.get(id))
    }

    pub fn row(&self, telegram: &Telegram, language: Language) -> Row {
        let content = &telegram.content;
        let device = |address: u16| self.devices.get(&address).cloned().unwrap_or_default();
        let (destination, name, datapoint_type) = match telegram.group() {
            Some(raw) => {
                let address = GroupAddress::new(raw).map(|address| address.format(self.style));
                let group = self.groups.get(&raw);
                (
                    address.unwrap_or_default(),
                    group.map(|group| group.name.clone()).unwrap_or_default(),
                    group.and_then(|group| group.datapoint_type),
                )
            }
            None if content.to_group => {
                let all = match language {
                    Language::German => "Alle Geräte",
                    Language::English => "All devices",
                };
                ("0/0/0".to_owned(), all.to_owned(), None)
            }
            None => {
                let address = content.destination;
                (format_address(address), device(address), None)
            }
        };
        let (service, details) = telegram.describe();
        let value = match telegram.data() {
            Some((data, is_small)) => describe_value(&data, is_small, datapoint_type, language),
            None => details,
        };
        Row([
            telegram.local_time(),
            destination,
            name,
            format_address(content.source),
            device(content.source),
            service,
            value,
        ])
    }
}

/// ETS may store several types. One with a subtype tells more.
fn first_type(stored: Option<&str>) -> Option<DatapointType> {
    let types = stored?.split_whitespace();
    let types: Vec<DatapointType> = types.filter_map(|text| text.parse().ok()).collect();
    let exact = types.iter().find(|t| t.sub.is_some());
    exact.or(types.first()).copied()
}
