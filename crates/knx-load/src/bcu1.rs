//! Bus coupling units 1, the system types 0x0010 to 0x0013. They have no
//! properties and no load states: ETS writes their memory directly.
//!
//! The order of the telegrams was compared with a recording of ETS 6.4.1 for the
//! system type 0x0012. The master data has the same procedure for all of them.

use knx_ip::Device;
use knx_project::{DeviceImage, Form, SegmentKind};

use crate::interface::{ADDRESS_COUNT, CLEARED, HARDWARE, RUN_ERROR, SIZE, START};
use crate::system_b::areas;
use crate::{
    APPLICATION, Area, Block, Error, Family, Job, LOADED, LOADING, Step, UNLOADED, address_table,
    association_table, parse_address, same,
};

const MANUFACTURER: u16 = 0x0104;
/// Number and version of the application, after the manufacturer.
const PROGRAM: u16 = 0x0105;
/// What ETS writes when it loads everything: first address and the one after it.
const WRITTEN: [(u32, u32); 4] = [
    (0x0100, 0x0101),
    (0x0105, HARDWARE),
    (0x010E, 0x0116),
    (0x0119, 0x01FF),
];
/// Longest block in one telegram.
const BLOCK: usize = 12;

pub fn for_settings(image: &DeviceImage, other: &DeviceImage) -> Result<Job, Error> {
    let unsupported = |what: &str| Err(Error::Unsupported(what.to_owned()));
    if image.load_procedure_style != "DefaultProcedure" || !image.load_steps.is_empty() {
        return unsupported("a load procedure of the product");
    }
    if let Some(problem) = image.problems.first() {
        return unsupported(problem);
    }
    if !image.properties.is_empty() {
        return unsupported("a setting that is not in the memory");
    }
    let Some(address) = parse_address(&image.address) else {
        return unsupported(&format!("address {}", image.address));
    };
    let [segment] = &image.segments[..] else {
        return unsupported("more than one part of memory");
    };
    if segment.kind != SegmentKind::Absolute(START) || segment.data.len() != SIZE {
        return unsupported(&segment.id);
    }
    let tables = image.tables.as_ref();
    let tables = tables.map_err(|what| Error::Unsupported(what.clone()))?;
    let same_segment = other.segments.first().filter(|s| s.id == segment.id);
    let same_segment = same_segment.unwrap_or(segment);
    let masks = segment.settings.iter().zip(&same_segment.settings);
    let is_covered = masks.map(|(a, b)| a | b != 0).collect();
    let mut areas = areas(segment, is_covered, &segment.settings);
    if areas.is_empty() {
        return unsupported("no settings in memory");
    }
    // While the settings change, the device listens to no group. Its number of
    // addresses has to come back after that.
    let count = Block {
        address: ADDRESS_COUNT,
        data: address_table(tables)[..1].to_vec(),
    };
    areas.insert(0, Area::new(crate::ADDRESSES, count, vec![true]));
    let [m1, m2] = image.manufacturer.to_be_bytes();
    let [n1, n2] = image.application_number.to_be_bytes();
    Ok(Job {
        address,
        family: Family::Bcu1 {
            system_type: image.mask_version,
            hardware: segment.data[(HARDWARE - START) as usize],
        },
        manufacturer: image.manufacturer,
        original_manufacturer: image.original_manufacturer,
        is_prepared: false,
        application: [m1, m2, n1, n2, image.application_version],
        pei_type: image.pei_type,
        checks: Vec::new(),
        areas,
        links: None,
        system_b: None,
        interface: None,
        coupler: None,
    })
}

/// All memory of a device that has no application yet.
pub fn for_new_device(image: &DeviceImage, job: &Job) -> Result<Area, Error> {
    let unsupported = |what: &str| Error::Unsupported(what.to_owned());
    let tables = image.tables.as_ref();
    let tables = tables.map_err(|what| Error::Unsupported(what.clone()))?;
    let Form::Fixed {
        shared_end: Some(tables_end),
        associations_pointer: Some(pointer),
        ..
    } = tables.form
    else {
        return Err(unsupported("tables for the links at fixed places"));
    };
    let [segment] = &image.segments[..] else {
        return Err(unsupported("more than one part of memory"));
    };
    let mut data = segment.data.clone();
    let is_used = segment.defined.iter().zip(&segment.settings);
    let mut is_written: Vec<bool> = is_used.map(|(a, b)| a | b != 0).collect();
    let index = |address: u32| (address - START) as usize;
    let is_in_order = tables.addresses_at == ADDRESS_COUNT
        && tables.associations_at < tables_end
        && tables_end as usize <= START as usize + data.len();
    if !is_in_order {
        return Err(unsupported("the place of the tables"));
    }
    // ETS leaves out what is free after the tables for the links.
    is_written[index(tables.addresses_at)..index(tables_end)].fill(false);
    let associations = association_table(tables);
    let parts = [
        (u32::from(PROGRAM), &job.application[2..]),
        (pointer, &[tables.associations_at as u8]),
        (tables.addresses_at, &address_table(tables)),
        (tables.associations_at, &associations),
        // Here ETS keeps the number of objects of the product.
        (tables.objects_at + 1, &tables.objects[1..]),
    ];
    for (address, bytes) in parts {
        let range = index(address)..index(address) + bytes.len();
        let target = data.get_mut(range.clone());
        let target = target.ok_or_else(|| unsupported("the place of the tables"))?;
        target.copy_from_slice(bytes);
        is_written[range].fill(true);
    }
    for (address, is_written) in (START..).zip(&mut is_written) {
        *is_written &= address == ADDRESS_COUNT
            || WRITTEN
                .iter()
                .any(|(start, end)| (*start..*end).contains(&address));
    }
    let block = Block {
        address: START,
        data,
    };
    Ok(Area::new(APPLICATION, block, is_written))
}

/// A device may have a newer version than the product needs.
pub fn check_type(device: &mut Device, system_type: u16) -> Result<(), Error> {
    let found = device.descriptor()?;
    if (system_type..=0x0013).contains(&found) {
        return Ok(());
    }
    same(
        "the system type",
        &system_type.to_be_bytes(),
        &found.to_be_bytes(),
    )
}

pub fn application(device: &mut Device) -> Result<Vec<u8>, Error> {
    let found = device.read_memory(MANUFACTURER, 4)?;
    Ok([&[0], &found[..]].concat())
}

pub fn state(device: &mut Device) -> Result<u8, Error> {
    let program = device.read_memory(PROGRAM, 3)?;
    if program == [0; 3] || program == [0xFF; 3] {
        return Ok(UNLOADED);
    }
    match device.read_memory(RUN_ERROR as u16, 1)?[..] {
        [0] => Ok(LOADING),
        _ => Ok(LOADED),
    }
}

pub fn check_hardware(
    device: &mut Device,
    manufacturer: u16,
    original: Option<u16>,
    hardware: u8,
) -> Result<(), Error> {
    let found = device.read_memory(MANUFACTURER, 1)?;
    if !original.is_some_and(|original| found == [original as u8]) {
        same("the manufacturer", &[manufacturer as u8], &found)?;
    }
    let found = device.read_memory(HARDWARE as u16, 1)?;
    same("the hardware", &[hardware], &found)
}

/// Whether a byte only has this content while the device is being loaded.
pub fn is_temporary(address: u32, byte: u8) -> bool {
    (address, byte) == (ADDRESS_COUNT, 1)
}

/// The part that changes the device, after all checks.
pub fn write(
    mut device: Device,
    mut blocks: Vec<Block>,
    report: &mut dyn FnMut(Step),
) -> Result<(), Error> {
    blocks.sort_by_key(|block| block.address);
    let total = blocks.iter().map(|block| block.data.len()).sum();
    let mut done = 0;
    let mut count = None;
    device.write_memory(RUN_ERROR as u16, &[0])?;
    device.write_memory(ADDRESS_COUNT as u16, &[1])?;
    for block in blocks {
        // The number of addresses comes at the end.
        let index = ADDRESS_COUNT.checked_sub(block.address);
        let index = index
            .map(|index| index as usize)
            .filter(|index| *index < block.data.len());
        if let Some(index) = index {
            count = Some(block.data[index]);
            update(&mut device, block.address, &block.data[..index])?;
            update(&mut device, ADDRESS_COUNT + 1, &block.data[index + 1..])?;
        } else {
            update(&mut device, block.address, &block.data)?;
        }
        done += block.data.len();
        report(Step::Writing { done, total });
    }
    for place in CLEARED {
        update(&mut device, place, &[0; 9])?;
    }
    // Every job has this byte.
    let count = count.ok_or(Error::MemoryChanged(ADDRESS_COUNT))?;
    device.write_memory(ADDRESS_COUNT as u16, &[count])?;
    device.write_memory(RUN_ERROR as u16, &[0xFF])?;
    device.restart()?;
    Ok(())
}

/// Like ETS, writes only from the first to the last byte that differs. That
/// saves time and the memory, which can only be written so many times.
fn update(device: &mut Device, address: u32, data: &[u8]) -> Result<(), Error> {
    for (index, new) in data.chunks(BLOCK).enumerate() {
        let start = address as u16 + (index * BLOCK) as u16;
        let old = device.read_memory(start, new.len())?;
        let differs = |i: &usize| old[*i] != new[*i];
        let first = (0..new.len()).find(differs);
        let last = (0..new.len()).rfind(differs);
        if let (Some(first), Some(last)) = (first, last) {
            device.write_memory(start + first as u16, &new[first..=last])?;
        }
    }
    Ok(())
}
