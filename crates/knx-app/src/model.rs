//! The open project in the form that the user interface shows.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use knx_project::{
    DatapointType, Device, Error, Group, GroupAddressStyle, GroupObject, GroupRange, LinkedGroup,
    Place, PlaceKind, ProjectFile,
};

use crate::icons::Icon;
use crate::texts::Texts;
use crate::tree::Node;

/// What the editor shows. The IDs are those of the project.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Selection {
    Project,
    Place(String),
    Device(String),
    Range(String),
    Group(String),
}

/// A group object that uses a group address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Use {
    pub device: usize,
    pub object: usize,
    /// The object sends to this address.
    pub sends: bool,
}

/// Everything read from a project, with product texts in one language.
pub struct Model {
    pub style: GroupAddressStyle,
    /// Shared, because an edit changes only few of them.
    pub devices: Vec<Arc<Device>>,
    pub buildings: Vec<Place>,
    pub topology: Vec<Place>,
    pub ranges: Vec<GroupRange>,
    device_index: HashMap<String, usize>,
    uses: HashMap<String, Vec<Use>>,
}

impl Model {
    pub fn read(file: &ProjectFile, language: &str) -> Result<Self, Error> {
        let devices = file.devices(language)?;
        Self::new(file, devices.into_iter().map(Arc::new).collect())
    }

    /// The model after an edit. Only the devices with these IDs are read again.
    /// They may be new, or may be gone.
    pub fn updated(
        &self,
        file: &ProjectFile,
        changed: &[String],
        language: &str,
    ) -> Result<Self, Error> {
        let mut devices = self.devices.clone();
        for id in changed {
            let position = devices.iter().position(|device| device.id == *id);
            match (file.device(id, language), position) {
                (Ok(device), Some(index)) => devices[index] = Arc::new(device),
                (Ok(device), None) => {
                    devices.push(Arc::new(device));
                    devices.sort_by_cached_key(|device| address_key(device));
                }
                (Err(Error::NotFound(_)), Some(index)) => {
                    devices.remove(index);
                }
                (Err(error), _) => return Err(error),
            }
        }
        // Links show the name and address of the group address.
        let mut groups = HashMap::new();
        let ranges = file.groups().ranges()?;
        index_groups(&ranges, &mut groups);
        for device in &mut devices {
            let is_old = |link: &LinkedGroup| {
                let group = groups.get(link.id.as_str());
                group.is_some_and(|g| g.address != link.address || g.name != link.name)
            };
            if !device.objects.iter().any(|o| o.links.iter().any(is_old)) {
                continue;
            }
            let objects = Arc::make_mut(device).objects.iter_mut();
            for link in objects.flat_map(|object| &mut object.links) {
                if let Some(group) = groups.get(link.id.as_str()) {
                    link.address = group.address;
                    link.name.clone_from(&group.name);
                }
            }
        }
        // What goes through a coupler depends on the links of all other devices.
        for device in &mut devices {
            if device.filter_table.is_some() {
                let table = Some(file.filter_table(&device.id)?);
                if device.filter_table != table {
                    Arc::make_mut(device).filter_table = table;
                }
            }
        }
        let mut model = Self::new(file, devices)?;
        model.update_locations();
        Ok(model)
    }

    /// Devices know the names of the rooms and so on that they are in.
    fn update_locations(&mut self) {
        fn walk<'a>(
            places: &'a [Place],
            path: &mut Vec<&'a str>,
            found: &mut Vec<(&'a str, Vec<String>)>,
        ) {
            for place in places {
                path.push(&place.name);
                let names = || path.iter().map(|name| (*name).to_owned()).collect();
                found.extend(place.devices.iter().map(|id| (id.as_str(), names())));
                walk(&place.places, path, found);
                path.pop();
            }
        }
        let mut found = Vec::new();
        walk(&self.buildings, &mut Vec::new(), &mut found);
        for (id, location) in found {
            if let Some(index) = self.device_index.get(id)
                && self.devices[*index].location != location
            {
                Arc::make_mut(&mut self.devices[*index]).location = location;
            }
        }
    }

    fn new(file: &ProjectFile, devices: Vec<Arc<Device>>) -> Result<Self, Error> {
        let device_index = devices
            .iter()
            .enumerate()
            .map(|(index, device)| (device.id.clone(), index))
            .collect();
        let mut uses: HashMap<String, Vec<Use>> = HashMap::new();
        for (device, entry) in devices.iter().enumerate() {
            for (object, entry) in entry.objects.iter().enumerate() {
                for (position, link) in entry.links.iter().enumerate() {
                    uses.entry(link.id.clone()).or_default().push(Use {
                        device,
                        object,
                        sends: position == 0,
                    });
                }
            }
        }
        Ok(Self {
            style: file.groups().style(),
            buildings: file.buildings(),
            topology: file.topology(),
            ranges: file.groups().ranges()?,
            devices,
            device_index,
            uses,
        })
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.device_index
            .get(id)
            .map(|index| &*self.devices[*index])
    }

    /// Where the device is in the list of devices.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.device_index.get(id).copied()
    }

    pub fn object(&self, usage: Use) -> (&Device, &GroupObject) {
        let device = &self.devices[usage.device];
        (device, &device.objects[usage.object])
    }

    /// The group objects that use a group address, by device.
    pub fn uses(&self, group_id: &str) -> &[Use] {
        self.uses.get(group_id).map_or(&[], Vec::as_slice)
    }

    /// The size of the objects that use a group address, if it is known.
    pub fn group_size(&self, group_id: &str) -> Option<&str> {
        let mut sizes = self.uses(group_id).iter().map(|usage| {
            let (_, object) = self.object(*usage);
            object.size.as_str()
        });
        sizes.find(|size| !size.is_empty())
    }

    pub fn place(&self, id: &str) -> Option<&Place> {
        find_place(&self.buildings, id).or_else(|| find_place(&self.topology, id))
    }

    /// A main or middle group with its level, starting at 0.
    pub fn range(&self, id: &str) -> Option<(&GroupRange, usize)> {
        find_range(&self.ranges, id, 0)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        find_group(&self.ranges, id)
    }

    pub fn contains(&self, selection: &Selection) -> bool {
        match selection {
            Selection::Project => true,
            Selection::Place(id) => self.place(id).is_some(),
            Selection::Device(id) => self.device(id).is_some(),
            Selection::Range(id) => self.range(id).is_some(),
            Selection::Group(id) => self.group(id).is_some(),
        }
    }

    /// The buildings or the topology as a tree. Devices that are missing there
    /// follow in an entry of their own.
    pub fn place_tree(&self, places: &[Place], t: &Texts, others: &str) -> Vec<Node> {
        let mut nodes: Vec<_> = places
            .iter()
            .map(|place| self.place_node(place, "", t))
            .collect();
        let mut placed = HashSet::new();
        collect_devices(places, &mut placed);
        let missing: Vec<_> = self
            .devices
            .iter()
            .filter(|device| !placed.contains(device.id.as_str()))
            .map(|device| device_node(device, "others"))
            .collect();
        if !missing.is_empty() {
            nodes.push(Node {
                key: "others".to_owned(),
                target: None,
                label: others.to_owned(),
                icon: Icon::Folder,
                devices: Vec::new(),
                status: None,
                children: missing,
            });
        }
        nodes
    }

    fn place_node(&self, place: &Place, address: &str, t: &Texts) -> Node {
        let address = place_address(place, address);
        let places = place.places.iter();
        let mut children: Vec<_> = places
            .map(|child| self.place_node(child, &address, t))
            .collect();
        let mut devices: Vec<_> = place
            .devices
            .iter()
            .filter_map(|id| self.device_index.get(id))
            .collect();
        // By address, like the list of devices.
        devices.sort();
        let devices = devices.into_iter().map(|index| &self.devices[*index]);
        children.extend(devices.map(|device| device_node(device, &place.id)));
        Node {
            key: place.id.clone(),
            target: Some(Selection::Place(place.id.clone())),
            label: place_label(place, &address, t),
            icon: Icon::of_place(&place.kind),
            devices: Vec::new(),
            status: None,
            children,
        }
    }

    /// The group addresses. They know the devices that use them, for the status.
    pub fn group_tree(&self) -> Vec<Node> {
        let ranges = self.ranges.iter();
        ranges.map(|range| self.range_node(range, 0)).collect()
    }

    fn range_node(&self, range: &GroupRange, level: usize) -> Node {
        let ranges = range.ranges.iter();
        let mut children: Vec<_> = ranges
            .map(|child| self.range_node(child, level + 1))
            .collect();
        children.extend(range.groups.iter().map(|group| {
            let mut devices: Vec<_> = self.uses(&group.id).iter().map(|u| u.device).collect();
            devices.dedup();
            let ids = devices.iter().map(|index| self.devices[*index].id.clone());
            Node {
                key: group.id.clone(),
                target: Some(Selection::Group(group.id.clone())),
                label: join(&[&group.address.format(self.style), &group.name], " "),
                icon: Icon::Group,
                devices: ids.map(|id| (id, None)).collect(),
                status: None,
                children: Vec::new(),
            }
        }));
        Node {
            key: range.id.clone(),
            target: Some(Selection::Range(range.id.clone())),
            label: join(&[&self.range_address(range, level), &range.name], " "),
            icon: Icon::Folder,
            devices: Vec::new(),
            status: None,
            children,
        }
    }

    /// The address of a main or middle group as ETS shows it.
    pub fn range_address(&self, range: &GroupRange, level: usize) -> String {
        match (self.style, level) {
            (GroupAddressStyle::ThreeLevel | GroupAddressStyle::TwoLevel, 0) => {
                (range.start >> 11).to_string()
            }
            (GroupAddressStyle::ThreeLevel, 1) => {
                format!("{}/{}", range.start >> 11, range.start >> 8 & 7)
            }
            _ => format!("{}–{}", range.start, range.end),
        }
    }

    /// The address of an area or line, such as `1.1`.
    pub fn topology_address(&self, id: &str) -> Option<String> {
        self.topology.iter().find_map(|area| {
            let address = place_address(area, "");
            if area.id == id {
                return Some(address);
            }
            let line = area.places.iter().find(|line| line.id == id)?;
            Some(place_address(line, &address))
        })
    }
}

/// For the order of the project file.
fn address_key(device: &Device) -> Vec<u32> {
    let parts = device.address.split('.');
    parts.map(|part| part.parse().unwrap_or(u32::MAX)).collect()
}

fn place_address(place: &Place, parent: &str) -> String {
    match place.kind {
        PlaceKind::Area | PlaceKind::Line => join(&[parent, &place.number], "."),
        PlaceKind::Space(_) => String::new(),
    }
}

pub fn place_label(place: &Place, address: &str, t: &Texts) -> String {
    let name = if place.name.is_empty() {
        t.place(&place.kind)
    } else {
        place.name.clone()
    };
    join(&[address, &name], " ")
}

fn device_node(device: &Device, parent: &str) -> Node {
    Node {
        key: format!("{parent}/{}", device.id),
        target: Some(Selection::Device(device.id.clone())),
        label: device_label(device),
        icon: Icon::Device,
        devices: vec![(device.id.clone(), None)],
        status: None,
        children: Vec::new(),
    }
}

pub fn device_name(device: &Device) -> &str {
    device.display_name()
}

pub fn device_label(device: &Device) -> String {
    join(&[&device.address, device_name(device)], " ")
}

fn collect_devices<'a>(places: &'a [Place], found: &mut HashSet<&'a str>) {
    for place in places {
        found.extend(place.devices.iter().map(String::as_str));
        collect_devices(&place.places, found);
    }
}

fn find_place<'a>(places: &'a [Place], id: &str) -> Option<&'a Place> {
    places.iter().find_map(|place| {
        if place.id == id {
            Some(place)
        } else {
            find_place(&place.places, id)
        }
    })
}

fn find_range<'a>(
    ranges: &'a [GroupRange],
    id: &str,
    level: usize,
) -> Option<(&'a GroupRange, usize)> {
    ranges.iter().find_map(|range| {
        if range.id == id {
            Some((range, level))
        } else {
            find_range(&range.ranges, id, level + 1)
        }
    })
}

fn index_groups<'a>(ranges: &'a [GroupRange], found: &mut HashMap<&'a str, &'a Group>) {
    for range in ranges {
        found.extend(range.groups.iter().map(|group| (group.id.as_str(), group)));
        index_groups(&range.ranges, found);
    }
}

fn find_group<'a>(ranges: &'a [GroupRange], id: &str) -> Option<&'a Group> {
    ranges.iter().find_map(|range| {
        let group = range.groups.iter().find(|group| group.id == id);
        group.or_else(|| find_group(&range.ranges, id))
    })
}

/// One page of settings of a device.
pub struct Page {
    /// `None` for a mere heading.
    pub id: Option<String>,
    pub title: String,
    pub depth: usize,
    /// Positions in the list of parameters. Empty for a mere heading.
    pub parameters: Vec<usize>,
}

/// The pages of a device in the order of ETS.
pub fn pages(device: &Device, no_title: &str) -> Vec<Page> {
    let mut pages: Vec<Page> = Vec::new();
    let mut known = HashMap::new();
    let mut shown: &[String] = &[];
    for (index, parameter) in device.parameters.iter().enumerate() {
        let path = parameter.path.as_slice();
        let position = *known.entry((&parameter.page_id, path)).or_insert_with(|| {
            let (title, parents) = match path.split_last() {
                Some((title, parents)) => (title.as_str(), parents),
                None => (no_title, path),
            };
            // Headings for the pages above, unless they are there already.
            let common = parents
                .iter()
                .zip(shown)
                .take_while(|(a, b)| a == b)
                .count();
            for (depth, title) in parents.iter().enumerate().skip(common) {
                pages.push(Page {
                    id: None,
                    title: title.clone(),
                    depth,
                    parameters: Vec::new(),
                });
            }
            shown = path;
            pages.push(Page {
                id: parameter.page_id.clone(),
                title: title.to_owned(),
                depth: parents.len(),
                parameters: Vec::new(),
            });
            pages.len() - 1
        });
        pages[position].parameters.push(index);
    }
    pages
}

/// Writes types such as `DPST-1-1 DPT-5` as `1.001, 5.*`.
pub fn datapoint_types(stored: &str) -> String {
    let types = stored
        .split_whitespace()
        .map(|text| match text.parse::<DatapointType>() {
            Ok(DatapointType {
                main,
                sub: Some(sub),
            }) => format!("{main}.{sub:03}"),
            Ok(DatapointType { main, sub: None }) => format!("{main}.*"),
            Err(_) => text.to_owned(),
        });
    types.collect::<Vec<_>>().join(", ")
}

/// The high half of the version is the main version, as in ETS.
pub fn version_text(version: Option<u32>) -> String {
    let text = version.map(|version| format!("V{}.{}", version >> 4, version & 15));
    text.unwrap_or_default()
}

/// Joins the parts that are not empty.
pub fn join(parts: &[&str], separator: &str) -> String {
    let parts: Vec<_> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    parts.join(separator)
}

/// Shows whether a file has changed, without keeping its content.
pub fn fingerprint(content: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}
