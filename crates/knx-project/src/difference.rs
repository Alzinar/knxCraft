//! What differs between two projects, seen from neither of them.
//!
//! [`compare`](crate::compare) answers another question: what has to be entered
//! in ETS to get from an older version to the project.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::compare::{is_comparable, match_devices};
use crate::program::same_value;
use crate::{
    Device, DeviceDetails, Error, Flags, GroupEntry, GroupObject, LinkedGroup, Parameter,
    ProjectFile,
};

/// Only what differs. Both lists are sorted by address.
#[derive(Debug, Clone, Default)]
pub struct ProjectDifference {
    pub devices: Vec<DeviceDifference>,
    pub groups: Vec<GroupDifference>,
}

/// One of the two projects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    First,
    Second,
}

/// At least one of the projects has the device.
#[derive(Debug, Clone)]
pub struct DeviceDifference {
    pub first: Option<Arc<Device>>,
    pub second: Option<Arc<Device>>,
    /// The products or the versions of their application programs differ, so
    /// settings and group objects cannot be compared.
    pub has_other_product: bool,
    /// For a device that is in one project only: what is set there.
    pub values: Vec<Difference>,
}

/// A group address, or a main or middle group. At least one project has it.
#[derive(Debug, Clone)]
pub struct GroupDifference {
    pub first: Option<GroupEntry>,
    pub second: Option<GroupEntry>,
    pub values: Vec<Difference>,
}

/// `None` stands for something that this project does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub aspect: Aspect,
    pub first: Option<Value>,
    pub second: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aspect {
    Address,
    Name,
    Description,
    Comment,
    InstallationHints,
    SerialNumber,
    Location,
    Manufacturer,
    Product,
    OrderNumber,
    Application,
    DatapointType,
    Central,
    Unfiltered,
    Security,
    /// A setting, with the pages it is on.
    Parameter {
        path: Vec<String>,
        name: String,
    },
    Links(ObjectName),
    Flags(ObjectName),
    ObjectDescription(ObjectName),
}

/// How a group object is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectName {
    pub number: Option<i64>,
    pub name: String,
    pub function: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    /// A raw group address.
    Address(u16),
    /// As stored, see [`GroupEntry::datapoint_type`].
    DatapointType(String),
    Switch(bool),
    /// `Auto`, `On` or `Off`.
    Security(String),
    Setting {
        text: String,
        /// Other settings hide it at the moment.
        is_hidden: bool,
    },
    Links(Vec<LinkedGroup>),
    Flags(Flags),
}

/// Compares two projects. The devices are those of the files, read in the
/// language for the texts of their products.
pub fn differences(
    first: (&ProjectFile, &[Arc<Device>]),
    second: (&ProjectFile, &[Arc<Device>]),
) -> Result<ProjectDifference, Error> {
    let same_project = first.0.is_version_of(second.0);
    let (matches, left) =
        match_devices(second.1, first.1.to_vec(), same_project, |device| &**device);
    let pairs = second.1.iter().cloned().map(Some).zip(matches);
    let pairs = pairs.chain(left.into_iter().map(|device| (None, Some(device))));
    let mut devices: Vec<_> = pairs
        .map(|(b, a)| compare_devices((first.0, a), (second.0, b)))
        .filter(|device| {
            !device.values.is_empty() || device.first.is_none() || device.second.is_none()
        })
        .collect();
    devices.sort_by_cached_key(|entry| {
        let device = entry.second.as_ref().or(entry.first.as_ref());
        let address = device.map_or("", |device| &device.address);
        let parts = address.split('.');
        parts
            .map(|part| part.parse().unwrap_or(u32::MAX))
            .collect::<Vec<_>>()
    });
    let groups = (first.0.groups().entries()?, second.0.groups().entries()?);
    Ok(ProjectDifference {
        devices,
        groups: compare_groups(groups.0, groups.1, same_project),
    })
}

impl ProjectDifference {
    /// The group addresses, and main and middle groups, that this project has
    /// and the other one lacks or has with other data.
    ///
    /// Comments do not count, because the import of ETS has no place for them.
    pub fn groups_to_import(&self, from: Side) -> impl Iterator<Item = &GroupEntry> {
        self.groups.iter().filter_map(move |group| {
            let (own, other) = match from {
                Side::First => (&group.first, &group.second),
                Side::Second => (&group.second, &group.first),
            };
            let mut values = group.values.iter();
            let is_wanted = other.is_none() || values.any(|v| v.aspect != Aspect::Comment);
            own.as_ref().filter(|_| is_wanted)
        })
    }

    /// Those groups as a file for "Import group addresses" in ETS. `project` is
    /// the one they come from.
    pub fn to_ets_import(&self, project: &ProjectFile, from: Side) -> Result<String, Error> {
        let ids: HashSet<_> = self.groups_to_import(from).map(|g| g.id.as_str()).collect();
        project.groups().to_ets_import_of(&ids)
    }
}

/// Collects what differs.
#[derive(Default)]
struct Found(Vec<Difference>);

impl Found {
    fn add(&mut self, aspect: Aspect, first: Option<Value>, second: Option<Value>) {
        if first != second {
            self.0.push(Difference {
                aspect,
                first,
                second,
            });
        }
    }

    /// An empty text is the same as none if only one project has the entry.
    fn text(&mut self, aspect: Aspect, first: Option<&str>, second: Option<&str>) {
        if first.unwrap_or_default() != second.unwrap_or_default() {
            let value = |text: Option<&str>| text.map(|text| Value::Text(text.to_owned()));
            self.add(aspect, value(first), value(second));
        }
    }

    /// The same for something that is off.
    fn switch(&mut self, aspect: Aspect, first: Option<bool>, second: Option<bool>) {
        if first.unwrap_or_default() != second.unwrap_or_default() {
            self.add(aspect, first.map(Value::Switch), second.map(Value::Switch));
        }
    }
}

type InProject<'a> = (&'a ProjectFile, Option<Arc<Device>>);

fn compare_devices(first: InProject, second: InProject) -> DeviceDifference {
    let mut found = Found::default();
    let details = |(file, device): &InProject| file.device_details(&device.as_ref()?.id);
    let details = (details(&first), details(&second));
    let (first, second) = (first.1, second.1);
    let (a, b) = (first.as_deref(), second.as_deref());

    let mut text = |aspect, get: &dyn Fn(&Device) -> String| {
        let (a, b) = (a.map(get), b.map(get));
        found.text(aspect, a.as_deref(), b.as_deref());
    };
    text(Aspect::Address, &|d| d.address.clone());
    text(Aspect::Name, &|d| d.name.clone());
    text(Aspect::Description, &|d| d.description.clone());
    text(Aspect::Location, &|d| d.location.join(" › "));
    text(Aspect::Manufacturer, &|d| d.manufacturer.clone());
    text(Aspect::Product, &|d| d.product.clone());
    text(Aspect::OrderNumber, &|d| d.order_number.clone());
    text(Aspect::Application, &|d| {
        // The high half is the main version, as in ETS.
        let version = d.application_version;
        let version = version.map(|v| format!(" V{}.{}", v >> 4, v & 15));
        format!("{}{}", d.application, version.unwrap_or_default())
    });
    let mut detail = |aspect, get: &dyn Fn(&DeviceDetails) -> String| {
        let (a, b) = (details.0.as_ref().map(get), details.1.as_ref().map(get));
        found.text(aspect, a.as_deref(), b.as_deref());
    };
    detail(Aspect::Comment, &|d| d.comment.clone());
    detail(Aspect::InstallationHints, &|d| d.installation_hints.clone());
    detail(Aspect::SerialNumber, &|d| {
        d.serial_number.clone().unwrap_or_default()
    });

    let has_other_product = a.zip(b).is_some_and(|(a, b)| !is_comparable(a, b));
    if !has_other_product {
        compare_parameters(a, b, &mut found);
        compare_objects(a, b, &mut found);
    }
    DeviceDifference {
        first,
        second,
        has_other_product,
        values: found.0,
    }
}

fn compare_parameters(first: Option<&Device>, second: Option<&Device>, found: &mut Found) {
    let visible = |device: Option<&Device>| -> HashSet<String> {
        let parameters = device.into_iter().flat_map(|device| &device.parameters);
        parameters.map(|parameter| parameter.id.clone()).collect()
    };
    let (in_first, in_second) = (visible(first), visible(second));
    // In the order of the second project. Then come those that only the first one shows.
    let all = second.into_iter().flat_map(|device| &device.parameters);
    let others = first.into_iter().flat_map(|device| &device.parameters);
    let all = all.chain(others.filter(|parameter| !in_second.contains(&parameter.id)));
    let stored: [HashMap<_, _>; 2] = [first, second].map(|device| {
        let parameters = device.into_iter().flat_map(|device| &device.parameters);
        parameters
            .map(|p| (p.id.as_str(), p.value.as_str()))
            .collect()
    });
    // Nobody can enter those that are read-only. They follow from other settings.
    for parameter in all.filter(|parameter| !parameter.read_only) {
        let id = parameter.id.as_str();
        // A hidden setting keeps its value.
        let raw = |device: Option<&Device>, shown: &HashMap<&str, &str>| {
            let value = shown.get(id).copied().map(str::to_owned);
            let value = value.or_else(|| device?.stored.get(id).cloned());
            value.unwrap_or_else(|| parameter.default.clone())
        };
        let (a, b) = (raw(first, &stored[0]), raw(second, &stored[1]));
        if same_value(&a, &b) {
            continue;
        }
        let value = |device: Option<&Device>, raw: &str, shown: &HashSet<String>| {
            device.map(|_| Value::Setting {
                text: setting_text(parameter, raw),
                is_hidden: !shown.contains(id),
            })
        };
        let mut path = parameter.path.clone();
        path.extend(parameter.heading.clone());
        let aspect = Aspect::Parameter {
            path,
            name: parameter.name.clone(),
        };
        let first = value(first, &a, &in_first);
        found.add(aspect, first, value(second, &b, &in_second));
    }
}

fn setting_text(parameter: &Parameter, raw: &str) -> String {
    let text = parameter.kind.show(raw);
    if text.is_empty() || parameter.suffix.is_empty() {
        text
    } else {
        format!("{text} {}", parameter.suffix)
    }
}

fn compare_objects(first: Option<&Device>, second: Option<&Device>, found: &mut Found) {
    let objects = |device: Option<&Device>| -> Vec<GroupObject> {
        device.map_or_else(Vec::new, |device| device.objects.clone())
    };
    let mut left = objects(first);
    let mut pairs = Vec::new();
    for object in objects(second) {
        let position = left.iter().position(|old| old.id == object.id);
        pairs.push((position.map(|index| left.remove(index)), Some(object)));
    }
    pairs.extend(left.into_iter().map(|object| (Some(object), None)));
    pairs.sort_by_key(|(a, b)| {
        let number = |object: &Option<GroupObject>| object.as_ref()?.number;
        number(b).or(number(a)).unwrap_or(i64::MAX)
    });
    for (a, b) in &pairs {
        let (a, b) = (a.as_ref(), b.as_ref());
        // One without a number is hidden, so the other one may know more.
        let known = b.filter(|object| object.number.is_some()).or(a).or(b);
        let Some(known) = known else { continue };
        let name = || ObjectName {
            number: known.number,
            name: known.name.clone(),
            function: known.function.clone(),
        };
        let links = |object: Option<&GroupObject>| {
            object.map_or_else(Vec::new, |object| object.links.clone())
        };
        let addresses =
            |links: &[LinkedGroup]| -> Vec<_> { links.iter().map(|link| link.address).collect() };
        let (old, new) = (links(a), links(b));
        if addresses(&old) != addresses(&new) {
            let value = |device: Option<&Device>, links| device.map(|_| Value::Links(links));
            let aspect = Aspect::Links(name());
            found.add(aspect, value(first, old), value(second, new));
        }
        let flags = |o: Option<&GroupObject>| o.map_or(known.default_flags, |o| o.flags);
        if flags(a) != flags(b) {
            let value = |o: Option<&GroupObject>| o.map(|o| Value::Flags(o.flags));
            found.add(Aspect::Flags(name()), value(a), value(b));
        }
        let text = |object: Option<&GroupObject>| object.map(|o| o.description.clone());
        let (old, new) = (text(a), text(b));
        let aspect = Aspect::ObjectDescription(name());
        found.text(aspect, old.as_deref(), new.as_deref());
    }
}

fn compare_groups(
    first: Vec<GroupEntry>,
    second: Vec<GroupEntry>,
    same_project: bool,
) -> Vec<GroupDifference> {
    let key = |group: &GroupEntry| (group.level.is_some(), group.start, group.end);
    let mut by_address: HashMap<_, VecDeque<usize>> = HashMap::new();
    for (index, group) in first.iter().enumerate() {
        by_address.entry(key(group)).or_default().push_back(index);
    }
    let mut first: Vec<_> = first.into_iter().map(Some).collect();
    // The address counts first, as when ETS imports group addresses.
    let mut pairs: Vec<_> = second
        .into_iter()
        .map(|group| {
            let index = by_address.get_mut(&key(&group));
            let index = index.and_then(VecDeque::pop_front);
            (index.and_then(|index| first[index].take()), group)
        })
        .collect();
    // One that has moved keeps its ID. In two copies of a project, new groups can
    // get the same ID by chance, so the name has to be the same too.
    if same_project {
        let mut left: HashMap<_, _> = first
            .iter_mut()
            .filter(|slot| slot.as_ref().is_some_and(|group| group.level.is_none()))
            .filter_map(|slot| {
                let group = slot.as_ref()?;
                Some(((short_id(&group.id), group.name.clone()), slot))
            })
            .collect();
        for (old, group) in &mut pairs {
            if old.is_none() && group.level.is_none() {
                let slot = left.remove(&(short_id(&group.id), group.name.clone()));
                *old = slot.and_then(Option::take);
            }
        }
    }
    let pairs = pairs.into_iter().map(|(old, new)| (old, Some(new)));
    let left = first.into_iter().flatten().map(|old| (Some(old), None));
    let mut groups: Vec<_> = pairs
        .chain(left)
        .map(|(first, second)| GroupDifference {
            values: group_values(first.as_ref(), second.as_ref()),
            first,
            second,
        })
        .filter(|group| !group.values.is_empty() || group.first.is_none() || group.second.is_none())
        .collect();
    // A group comes before what it contains.
    groups.sort_by_key(|entry| {
        let group = entry.second.as_ref().or(entry.first.as_ref());
        group.map(|g| (g.start, u16::MAX - g.end, g.level.is_none(), g.level))
    });
    groups
}

/// The ID without the project, `GA-3`.
fn short_id(id: &str) -> String {
    id.rsplit_once('_').map_or(id, |(_, id)| id).to_owned()
}

fn group_values(a: Option<&GroupEntry>, b: Option<&GroupEntry>) -> Vec<Difference> {
    let mut found = Found::default();
    if let (Some(a), Some(b)) = (a, b)
        && a.start != b.start
    {
        let (old, new) = (Value::Address(a.start), Value::Address(b.start));
        found.add(Aspect::Address, Some(old), Some(new));
    }
    let mut text =
        |aspect, get: fn(&GroupEntry) -> &str| found.text(aspect, a.map(get), b.map(get));
    text(Aspect::Name, |g| &g.name);
    text(Aspect::Description, |g| &g.description);
    text(Aspect::Comment, |g| &g.comment);
    let types = |group: Option<&GroupEntry>| group.map(|g| g.datapoint_type.clone());
    let (old, new) = (types(a), types(b));
    if old.as_deref().unwrap_or_default() != new.as_deref().unwrap_or_default() {
        let (old, new) = (old.map(Value::DatapointType), new.map(Value::DatapointType));
        found.add(Aspect::DatapointType, old, new);
    }
    found.switch(Aspect::Central, a.map(|g| g.central), b.map(|g| g.central));
    let unfiltered = |group: Option<&GroupEntry>| group.map(|g| g.unfiltered);
    found.switch(Aspect::Unfiltered, unfiltered(a), unfiltered(b));
    // Older projects do not say anything, which means the same as `Auto`.
    let security = |g: Option<&GroupEntry>| -> String {
        let security = g.and_then(|g| g.security.clone());
        security.unwrap_or_else(|| "Auto".to_owned())
    };
    let (old, new) = (security(a), security(b));
    if old != new {
        let value = |g: Option<&GroupEntry>, text| g.map(|_| Value::Security(text));
        found.add(Aspect::Security, value(a, old), value(b, new));
    }
    found.0
}
