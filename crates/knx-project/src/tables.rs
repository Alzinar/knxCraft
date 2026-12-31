//! The tables in the memory of a device that hold its group objects and their
//! links.
//!
//! Three tables belong together: the group addresses that the device listens
//! to, the associations between them and the objects, and the flags and sizes of
//! the objects. Their form was compared with recordings of ETS 6.4.1 for a
//! device of system type 0x0705.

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tables {
    /// Where the table of group addresses starts.
    pub addresses_at: u16,
    /// In ascending order. The table also holds the address of the device
    /// itself in front of them.
    pub addresses: Vec<u16>,
    /// Bytes that the table takes with the most addresses that it can hold. The
    /// memory after it belongs to the product.
    pub addresses_size: usize,
    pub associations_at: u16,
    pub associations_size: usize,
    /// Position of the group address, which starts at 1, and number of the
    /// object. The first one of an object is the address that it sends to.
    pub associations: Vec<(u8, u8)>,
    pub objects_at: u16,
    /// Number of objects, a pointer of the product, and 4 bytes per object.
    pub objects: Vec<u8>,
    /// The number of objects that a full download by ETS leaves in the table.
    pub product_objects: u8,
}

/// The tables for programming, if it is known how ETS does that.
pub(crate) fn build(
    device: &Device,
    element: &Element,
    program: &Program,
    visible: &Visible,
    segments: &[Segment],
) -> Result<Tables, String> {
    let root = program.root();
    let place = |name: &str| -> Result<(u16, &Segment, usize), String> {
        let mut found = Vec::new();
        collect(root, name, &mut found);
        let known = || {
            let table = found.first()?;
            let id = table.attribute("CodeSegment")?;
            if !matches!(table.attribute("Offset"), None | Some("0")) {
                return None;
            }
            let segment = segments.iter().find(|s| s.id == id)?;
            let SegmentKind::Absolute(start) = segment.kind else {
                return None;
            };
            let entries = table.attribute("MaxEntries").and_then(|n| n.parse().ok());
            Some((start.try_into().ok()?, segment, entries.unwrap_or(0)))
        };
        known().ok_or_else(|| format!("the place of the {name} is unknown"))
    };
    let (addresses_at, addresses_memory, max_addresses) = place("AddressTable")?;
    let (associations_at, associations_memory, max_associations) = place("AssociationTable")?;
    let (objects_at, objects_memory, _) = place("ComObjectTable")?;

    let mut by_number: BTreeMap<u8, &GroupObject> = BTreeMap::new();
    for object in &device.objects {
        let number = object.number.ok_or_else(|| {
            format!(
                "a hidden group object has links: {} {}",
                object.id, object.name
            )
        })?;
        let number = u8::try_from(number).map_err(|_| format!("group object {number}"))?;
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
    let position = |raw: u16| addresses.iter().position(|a| *a == raw).unwrap_or(0) as u8 + 1;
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
    let fits = |count: usize, max: usize, segment: &Segment| {
        count <= max.min(255) && 2 * count < segment.data.len()
    };
    // The address of the device itself counts too.
    if !fits(addresses.len() + 1, max_addresses, addresses_memory)
        || !fits(associations.len(), max_associations, associations_memory)
    {
        return Err("the device has no room for so many links".to_owned());
    }

    let last = last_number(program)?;
    let count = last.map_or(0, |last| usize::from(last) + 1);
    let mut objects = objects_memory.data.clone();
    let product_objects = objects.first().copied().unwrap_or(0);
    if count > usize::from(product_objects) || objects.len() < 3 + 4 * count {
        return Err("the group objects do not fit into their table".to_owned());
    }
    objects.truncate(3 + 4 * count);
    objects[0] = count as u8;
    for (number, entry) in objects[3..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let Some(object) = by_number.get(&(number as u8)) else {
            entry[2] &= !COMMUNICATION;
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
        let priority = priority(object, instance, visible)
            .ok_or_else(|| format!("the priority of the object {number}"))?;
        let flags = object.flags;
        // An object without links does not communicate.
        let communicates = flags.communication && !object.links.is_empty();
        entry[2] = priority;
        for (is_set, bit) in [
            (communicates, COMMUNICATION),
            (flags.read, READ),
            (flags.write, WRITE),
            (flags.transmit, TRANSMIT),
            (flags.update, UPDATE),
        ] {
            if is_set {
                entry[2] |= bit;
            }
        }
        let size = SIZES.iter().position(|size| *size == object.size);
        entry[3] = size.ok_or_else(|| format!("the size {} is unknown", object.size))? as u8;
    }
    Ok(Tables {
        addresses_at,
        // The address of the device itself comes on top.
        addresses_size: 1 + 2 * (max_addresses + 1),
        addresses,
        associations_at,
        associations_size: 1 + 2 * max_associations,
        associations,
        objects_at,
        objects,
        product_objects,
    })
}

fn module_definitions(root: &Element) -> impl Iterator<Item = &Element> {
    let lists = root.elements().filter(|e| e.name == "ModuleDefs");
    lists.flat_map(Element::elements)
}

/// The highest number of all group objects of the product, visible or not. In a
/// module, the numbers count from an argument of each use of the module.
fn last_number(program: &Program) -> Result<Option<u8>, String> {
    let root = program.root();
    let mut numbers = Vec::new();
    let mut add = |object: &Element, base: i64| {
        let number = object.attribute("Number").unwrap_or_default();
        let number = number.parse::<i64>().ok().map(|n| n.saturating_add(base));
        let number = number.and_then(|n| u8::try_from(n).ok());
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
