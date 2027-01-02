//! The tables in the memory of a device that hold its group objects and their
//! links.
//!
//! Three tables belong together: the group addresses that the device listens
//! to, the associations between them and the objects, and the flags and sizes of
//! the objects. Their form was compared with recordings of ETS 6.4.1 for
//! devices of the system types 0x0012, 0x0021, 0x0025, 0x0701, 0x0705 and 0x07B0 (System B).

use std::collections::{BTreeMap, BTreeSet};

use crate::Device;
use crate::devices::GroupObject;
use crate::image::{Segment, SegmentKind};
use crate::program::{Program, Visible, collect};
use crate::xml::Element;

const COMMUNICATION: u8 = 1 << 2;
const READ: u8 = 1 << 3;
const WRITE: u8 = 1 << 4;
const TRANSMIT: u8 = 1 << 6;
const UPDATE: u8 = 1 << 7;
/// Priorities in the lowest two bits.
const HIGH: u8 = 1;
const ALERT: u8 = 2;
const LOW: u8 = 3;

/// Sizes in the order of their codes, which start at 0.
const SIZES: [&str; 15] = [
    "1 Bit", "2 Bit", "3 Bit", "4 Bit", "5 Bit", "6 Bit", "7 Bit", "1 Byte", "2 Bytes", "3 Bytes",
    "4 Bytes", "6 Bytes", "8 Bytes", "10 Bytes", "14 Bytes",
];

/// System type whose devices decide where their tables are.
const SYSTEM_B: &str = "MV-07B0";
/// System types with short pointers.
const BCU_1: [&str; 4] = ["MV-0010", "MV-0011", "MV-0012", "MV-0013"];
const BCU_2: [&str; 3] = ["MV-0020", "MV-0021", "MV-0025"];
/// This is always set for a bus coupling unit 1.
const BCU_1_FLAG: u8 = 1 << 7;
/// It leaves one byte free after its addresses.
const BCU_2_FREE: u32 = 1;
const SHORT_POINTER: u32 = 0x0111;
/// Number of an address for an object without links there.
pub const NO_ADDRESS: u16 = 0xFE;
/// System B also has this flag. For other devices, the application knows it.
const READ_ON_INIT: u8 = 1 << 5;
/// The same bit means something else with short pointers.
const SHORT_PART: u8 = 1 << 5;

/// Addresses are as in [`SegmentKind::start`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tables {
    pub form: Form,
    /// Where the table of group addresses starts.
    pub addresses_at: u32,
    /// In ascending order.
    pub addresses: Vec<u16>,
    pub associations_at: u32,
    /// Position of the group address, which starts at 1, and number of the
    /// object. The first one of an object is the address that it sends to. For
    /// bus coupling units, it is the one at the position of the object.
    pub associations: Vec<(u16, u16)>,
    pub objects_at: u32,
    /// The whole table of the objects.
    pub objects: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// All counts and numbers have one byte. The table of the group addresses
    /// also holds the address of the device itself in front of them. In front of
    /// the objects is a pointer of the product. Each object starts with another
    /// one and has 4 bytes, or 3 with short pointers.
    Fixed {
        /// Bytes that the table takes with the most addresses that it can hold.
        /// The memory after it belongs to the product.
        addresses_size: usize,
        associations_size: usize,
        /// The number of objects that a full download by ETS leaves in the table.
        product_objects: u8,
        /// The table of the associations comes right after the one of the
        /// addresses, and not at the place of the product. Both end here.
        shared_end: Option<u32>,
        /// Where the device finds the table of the associations. Only bus
        /// coupling units have this byte in their memory for the settings.
        associations_pointer: Option<u32>,
    },
    /// All counts and numbers have two bytes, and so has each object.
    SystemB,
}

/// The tables for programming, if it is known how ETS does that.
pub(crate) fn build(
    device: &Device,
    element: &Element,
    program: &Program,
    visible: &Visible,
    segments: &[Segment],
) -> Result<Tables, String> {
    let links = Links::new(device)?;
    if program.root().attribute("MaskVersion") == Some(SYSTEM_B) {
        return system_b(&links, element, program, visible);
    }
    let root = program.root();
    let system_type = root.attribute("MaskVersion").unwrap_or_default();
    let is_bcu_1 = BCU_1.contains(&system_type);
    let is_short = is_bcu_1 || BCU_2.contains(&system_type);
    let place = |name: &str| -> Result<(u16, &Segment, usize), String> {
        let known = || {
            let table = table(root, name)?;
            let id = table.attribute("CodeSegment")?;
            let offset: usize = table.attribute("Offset").unwrap_or("0").parse().ok()?;
            if offset != 0 && !is_bcu_1 && !(is_short && name == "ComObjectTable") {
                return None;
            }
            let segment = segments.iter().find(|s| s.id == id)?;
            let SegmentKind::Absolute(start) = segment.kind else {
                return None;
            };
            let start = usize::try_from(start).ok()? + offset;
            Some((start.try_into().ok()?, segment, max_entries(table)))
        };
        known().ok_or_else(|| format!("the place of the {name} is unknown"))
    };
    let (addresses_at, addresses_memory, max_addresses) = place("AddressTable")?;
    let (associations_at, associations_memory, max_associations) = place("AssociationTable")?;
    let (objects_at, objects_memory, _) = place("ComObjectTable")?;

    // All tables of a bus coupling unit 1 are in the same part of the memory.
    let room = |at: u16, segment: &Segment, entries: usize| {
        let offset = (u32::from(at) - segment.kind.start()) as usize;
        let rest = segment.data.len().saturating_sub(offset);
        if is_bcu_1 {
            rest.min(1 + 2 * entries)
        } else {
            rest
        }
    };
    let addresses_room = room(addresses_at, addresses_memory, max_addresses + 1);
    let associations_room = room(associations_at, associations_memory, max_associations);
    let fits = |count: usize, max: usize, room: usize| count <= max.min(255) && 2 * count < room;
    // The address of the device itself counts too.
    if !fits(links.addresses.len() + 1, max_addresses, addresses_room) {
        return Err(NO_ROOM.to_owned());
    }

    let last = last_number(program)?;
    let too_high = |number: &u16| u8::try_from(*number).is_err();
    let numbers = links.by_number.keys().copied().chain(last);
    if let Some(number) = numbers.into_iter().find(too_high) {
        return Err(format!("group object {number}"));
    }
    let count = last.map_or(0, |last| usize::from(last) + 1);
    let associations = if is_short {
        short_associations(&links, count as u16)
    } else {
        links.associations.clone()
    };
    if !fits(associations.len(), max_associations, associations_room) {
        return Err(NO_ROOM.to_owned());
    }
    let mut product_list = Vec::new();
    for part in root.elements().filter(|e| e.name != "ModuleDefs") {
        collect(part, "ComObject", &mut product_list);
    }
    let pointer = if is_short { 1 } else { 2 };
    let (head, size) = (1 + pointer, pointer + 2);
    let objects_offset = u32::from(objects_at) - objects_memory.kind.start();
    let objects = objects_memory.data.get(objects_offset as usize..);
    let mut objects = objects.unwrap_or_default().to_vec();
    let product_objects = objects.first().copied().unwrap_or(0);
    if count > usize::from(product_objects) || objects.len() < head + size * count {
        return Err("the group objects do not fit into their table".to_owned());
    }
    objects.truncate(head + size * count);
    objects[0] = count as u8;
    for (number, entry) in objects[head..].chunks_mut(size).enumerate() {
        let entry = &mut entry[pointer..];
        let Some(object) = links.by_number.get(&(number as u16)) else {
            let own = number.to_string();
            let object = product_list
                .iter()
                .find(|object| object.attribute("Number") == Some(own.as_str()));
            entry[0] = match object.filter(|_| is_short) {
                Some(object) => {
                    let flags = hidden_flags(object);
                    flags.ok_or_else(|| format!("the priority of the object {number}"))?
                        | entry[0] & SHORT_PART
                }
                None => entry[0] & !COMMUNICATION,
            };
            continue;
        };
        // The table does not hold whether the object reads its value after a start:
        // the application knows it. So a change of that has no known form.
        let instance = instance(object, element, program);
        if instance.is_some_and(|e| e.attribute("ReadOnInitFlag").is_some()) {
            return Err(format!(
                "it was changed whether the object {number} reads its value after a start"
            ));
        }
        let known = entry_of(object, instance, visible)?;
        // There, the product says in which part of the memory the value is.
        let part = if is_short { entry[0] & SHORT_PART } else { 0 };
        entry.copy_from_slice(&[known[0] | part, known[1]]);
    }
    if is_bcu_1 {
        for entry in objects[head..].chunks_mut(size) {
            entry[pointer] |= BCU_1_FLAG;
        }
    }
    let mut associations_at = u32::from(associations_at);
    let shared_end = if root.attribute("DynamicTableManagement") == Some("true") {
        let addresses_end = u32::from(addresses_at) + addresses_room as u32;
        if addresses_end != associations_at {
            return Err("the tables for the links are not next to each other".to_owned());
        }
        let end = associations_at + associations_room as u32;
        let free = if is_short && !is_bcu_1 { BCU_2_FREE } else { 0 };
        associations_at = u32::from(addresses_at) + 3 + 2 * links.addresses.len() as u32 + free;
        if associations_at + 1 + 2 * associations.len() as u32 > end {
            return Err(NO_ROOM.to_owned());
        }
        Some(end)
    } else {
        None
    };
    Ok(Tables {
        form: Form::Fixed {
            // The address of the device itself comes on top.
            addresses_size: 1 + 2 * (max_addresses + 1),
            associations_size: 1 + 2 * max_associations,
            product_objects,
            shared_end,
            associations_pointer: is_short.then_some(SHORT_POINTER),
        },
        addresses_at: addresses_at.into(),
        addresses: links.addresses,
        associations_at,
        associations,
        objects_at: objects_at.into(),
        objects,
    })
}

const NO_ROOM: &str = "the device has no room for so many links";

/// The first two tables in a form that does not depend on the system type, and
/// the objects that ETS shows.
struct Links<'a> {
    by_number: BTreeMap<u16, &'a GroupObject>,
    addresses: Vec<u16>,
    associations: Vec<(u16, u16)>,
}

impl<'a> Links<'a> {
    fn new(device: &'a Device) -> Result<Self, String> {
        let mut by_number: BTreeMap<u16, &GroupObject> = BTreeMap::new();
        for object in &device.objects {
            let number = object.number.ok_or_else(|| {
                format!(
                    "a hidden group object has links: {} {}",
                    object.id, object.name
                )
            })?;
            let number = u16::try_from(number).map_err(|_| format!("group object {number}"))?;
            if by_number.insert(number, object).is_some() {
                return Err(format!("the group object {number} is there twice"));
            }
        }
        let addresses: BTreeSet<u16> = device
            .objects
            .iter()
            .flat_map(|object| &object.links)
            .map(|link| link.address.raw())
            .collect();
        let addresses: Vec<u16> = addresses.into_iter().collect();
        // First the address that each object sends to, then all others.
        let position = |raw: u16| addresses.iter().position(|a| *a == raw).unwrap_or(0) as u16 + 1;
        let mut associations = Vec::new();
        let mut others = Vec::new();
        for (number, object) in &by_number {
            for (index, link) in object.links.iter().enumerate() {
                let list = if index == 0 {
                    &mut associations
                } else {
                    &mut others
                };
                list.push((position(link.address.raw()), *number));
            }
        }
        associations.append(&mut others);
        Ok(Self {
            by_number,
            addresses,
            associations,
        })
    }
}

/// Here the association at the position of an object holds the address that it
/// sends to, or none. The others are where ETS puts them: the last one at the
/// first position without an address, and the rest at the end.
fn short_associations(links: &Links, count: u16) -> Vec<(u16, u16)> {
    let mut all: Vec<_> = (0..count).map(|number| (NO_ADDRESS, number)).collect();
    let mut others = Vec::new();
    for (address, number) in &links.associations {
        match all.get_mut(usize::from(*number)) {
            Some(place) if place.0 == NO_ADDRESS => place.0 = *address,
            _ => others.push((*address, *number)),
        }
    }
    let free = all.iter_mut().find(|(address, _)| *address == NO_ADDRESS);
    if let (Some(free), Some(last)) = (free, others.last()) {
        *free = *last;
        others.pop();
    }
    all.append(&mut others);
    all
}

/// The flags of an object that ETS does not show, as the product has them. It
/// does not communicate.
fn hidden_flags(object: &Element) -> Option<u8> {
    let priority = match object.attribute("Priority") {
        None | Some("Low") => LOW,
        Some("High") => HIGH,
        Some("Alert") => ALERT,
        Some(_) => return None,
    };
    let flags = [
        ("ReadFlag", READ),
        ("WriteFlag", WRITE),
        ("TransmitFlag", TRANSMIT),
        ("UpdateFlag", UPDATE),
    ];
    let flags = flags.into_iter();
    let set = flags.filter(|(name, _)| object.attribute(name) == Some("Enabled"));
    Some(set.fold(priority, |all, (_, bit)| all | bit))
}

/// Here the device decides about the places, and the product data says nothing
/// about the content.
fn system_b(
    links: &Links,
    element: &Element,
    program: &Program,
    visible: &Visible,
) -> Result<Tables, String> {
    for (name, count) in [
        ("AddressTable", links.addresses.len()),
        ("AssociationTable", links.associations.len()),
    ] {
        let table = table(program.root(), name);
        let table = table.ok_or_else(|| format!("the place of the {name} is unknown"))?;
        if table.attribute("CodeSegment").is_some() {
            return Err(format!("the {name} has a fixed place"));
        }
        if count > max_entries(table) {
            return Err(NO_ROOM.to_owned());
        }
    }
    let count = last_number(program)?.unwrap_or(0);
    let mut objects = count.to_be_bytes().to_vec();
    objects.resize(2 + 2 * usize::from(count), 0);
    for (number, object) in &links.by_number {
        // The objects count from 1 here.
        let index = usize::from(*number) * 2;
        let invalid = || format!("group object {number}");
        if *number == 0 {
            return Err(invalid());
        }
        let entry = objects.get_mut(index..index + 2).ok_or_else(invalid)?;
        let known = entry_of(object, instance(object, element, program), visible)?;
        entry.copy_from_slice(&known);
        if object.flags.read_on_init {
            entry[0] |= READ_ON_INIT;
        }
    }
    let [addresses_at, associations_at, objects_at] =
        [1, 2, 3].map(|object| SegmentKind::Relative(object).start());
    Ok(Tables {
        form: Form::SystemB,
        addresses_at,
        addresses: links.addresses.clone(),
        associations_at,
        associations: links.associations.clone(),
        objects_at,
        objects,
    })
}

fn table<'a>(root: &'a Element, name: &str) -> Option<&'a Element> {
    let mut found = Vec::new();
    collect(root, name, &mut found);
    found.into_iter().next()
}

/// How many group addresses fit into the device, if the product says so.
pub(crate) fn max_group_addresses(root: &Element) -> Option<usize> {
    let table = table(root, "AddressTable")?;
    table.attribute("MaxEntries")?.parse().ok()
}

fn max_entries(table: &Element) -> usize {
    let entries = table.attribute("MaxEntries").and_then(|n| n.parse().ok());
    entries.unwrap_or(0)
}

/// The flags with the priority, and the size.
fn entry_of(
    object: &GroupObject,
    instance: Option<&Element>,
    visible: &Visible,
) -> Result<[u8; 2], String> {
    let priority = priority(object, instance, visible)
        .ok_or_else(|| format!("the priority of the object {}", object.number.unwrap_or(0)))?;
    let flags = object.flags;
    // An object without links does not communicate.
    let communicates = flags.communication && !object.links.is_empty();
    let flags = [
        (communicates, COMMUNICATION),
        (flags.read, READ),
        (flags.write, WRITE),
        (flags.transmit, TRANSMIT),
        (flags.update, UPDATE),
    ];
    let flags = flags.into_iter().filter(|(is_set, _)| *is_set);
    let size = SIZES.iter().position(|size| *size == object.size);
    let size = size.ok_or_else(|| format!("the size {} is unknown", object.size))?;
    Ok([flags.fold(priority, |all, (_, bit)| all | bit), size as u8])
}

fn module_definitions(root: &Element) -> impl Iterator<Item = &Element> {
    let lists = root.elements().filter(|e| e.name == "ModuleDefs");
    lists.flat_map(Element::elements)
}

/// The highest number of all group objects of the product, visible or not. In a
/// module, the numbers count from an argument of each use of the module.
fn last_number(program: &Program) -> Result<Option<u16>, String> {
    let root = program.root();
    let mut numbers = Vec::new();
    let mut add = |object: &Element, base: i64| {
        let number = object.attribute("Number").unwrap_or_default();
        let number = number.parse::<i64>().ok().map(|n| n.saturating_add(base));
        let number = number.and_then(|n| u16::try_from(n).ok());
        numbers.push(number.ok_or_else(|| {
            let id = object.attribute("Id").unwrap_or_default();
            format!("the number of the group object {}", program.short(id))
        })?);
        Ok::<_, String>(())
    };
    let mut objects = Vec::new();
    for part in root.elements().filter(|e| e.name != "ModuleDefs") {
        collect(part, "ComObject", &mut objects);
    }
    for object in objects {
        add(object, 0)?;
    }
    let mut uses = Vec::new();
    collect(root, "Module", &mut uses);
    for definition in module_definitions(root) {
        let id = definition.attribute("Id");
        let mut objects = Vec::new();
        collect(definition, "ComObject", &mut objects);
        for module in uses.iter().filter(|e| e.attribute("RefId") == id) {
            for object in &objects {
                let Some(base) = object.attribute("BaseNumber") else {
                    add(object, 0)?;
                    continue;
                };
                let mut arguments = module.elements();
                let argument = arguments.find(|e| e.attribute("RefId") == Some(base));
                // Numbers that depend on the modules in use have not been checked.
                let is_fixed = |e: &&Element| {
                    e.attribute("AllocatorRefId").is_none() && e.attribute("BaseValue").is_none()
                };
                let value = argument.filter(is_fixed).and_then(|e| e.attribute("Value"));
                let value = value.and_then(|value| value.parse().ok());
                add(
                    object,
                    value.ok_or("the numbers of the group objects are not fixed")?,
                )?;
            }
        }
    }
    Ok(numbers.into_iter().max())
}

/// The element with the changes of the group object in the project.
fn instance<'a>(
    object: &GroupObject,
    device: &'a Element,
    program: &Program,
) -> Option<&'a Element> {
    let mut instances = Vec::new();
    collect(device, "ComObjectInstanceRef", &mut instances);
    instances.into_iter().find(|e| {
        let id = e.attribute("RefId").map(|id| program.short(id));
        id == Some(object.id.as_str())
    })
}

fn priority(object: &GroupObject, instance: Option<&Element>, visible: &Visible) -> Option<u8> {
    let known = visible.objects.iter().find(|o| o.id == object.id);
    let product = known.map(|o| [o.reference, o.base]);
    let mut elements = instance.into_iter().chain(product.into_iter().flatten());
    let priority = elements.find_map(|e| e.attribute("Priority"));
    match priority {
        None | Some("Low") => Some(LOW),
        Some("High") => Some(HIGH),
        Some("Alert") => Some(ALERT),
        // Only for the management of devices.
        Some(_) => None,
    }
}
