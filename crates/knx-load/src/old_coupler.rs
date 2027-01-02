//! Couplers with two bus coupling units of the first generation, the system types
//! 0x0910 and 0x0911, and the products for 0x0912 that are made like them. Both
//! units have the same settings in their memory. There is no load state.
//!
//! The order of the telegrams for the settings comes from recordings of ETS 6.4.1
//! with a coupler of the type 0x0911 and two of the type 0x0912. The filter table
//! is different on purpose: ETS loads a program of its own into the coupler that
//! clears the table. KnxCraft writes the bytes that differ, also those that have
//! to be 0, and reads each of them back.

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use knx_ip::{Access, Device, Tunnel, parse_address};
use knx_project::{DeviceImage, SegmentKind};

use crate::coupler::{Coupler, Kind, TABLE, is_table};
use crate::system_b::areas;
use crate::{
    Area, Block, Error, Family, Job, PID_DEVICE_CONTROL, PID_MAX_APDU, RESTART_TIMEOUT, Step,
    VERIFY_MODE, family::optional, same, set_verify_mode,
};

/// This type has properties and a verify mode.
const WITH_PROPERTIES: u16 = 0x0912;
/// Marks addresses in the second bus coupling unit.
const SECOND: u32 = 2 << 24;
const START: u32 = 0x0100;
const SIZE: usize = 0x0100;
/// What ETS writes: first address and the one after it.
const WRITTEN: [(u32, u32); 2] = [(0x010E, 0x0116), (0x011A, 0x01FF)];
const RUN_ERROR: u16 = 0x010D;
/// ETS clears the lowest bit before it writes the filter table.
const MODE: u16 = 0x0119;
const ERRORS: u32 = 0x011A;
/// Settings for group telegrams. ETS sets the bits that no setting uses.
const GROUP_CONFIG: u32 = 0x011C;
/// The table has no place for the main groups 14 and above.
pub const TABLE_SIZE: usize = 0x0E00;
/// Most bytes in one telegram, for the second unit and for the filter table.
const BLOCK: usize = 11;

pub fn is_old(image: &DeviceImage) -> bool {
    matches!(image.mask_version, 0x0910 | 0x0911)
        || image.mask_version == WITH_PROPERTIES && !image.has_new_coupler_style
}

pub fn for_settings(image: &DeviceImage, other: &DeviceImage) -> Result<Job, Error> {
    let unsupported = |what: &str| Err(Error::Unsupported(what.to_owned()));
    if image.load_procedure_style != "DefaultProcedure" || !image.load_steps.is_empty() {
        return unsupported("a load procedure of the product");
    }
    if let Some(problem) = image.problems.first() {
        return unsupported(problem);
    }
    if !image.properties.is_empty() || !image.typed_properties.is_empty() {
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
    if segment.defined.iter().any(|bits| *bits != 0) {
        // Not seen yet.
        return unsupported("fixed data of the product");
    }
    let same_segment = other.segments.first().filter(|s| s.id == segment.id);
    let same_segment = same_segment.unwrap_or(segment);
    let masks = segment.settings.iter().zip(&same_segment.settings);
    let is_covered: Vec<bool> = masks.map(|(a, b)| a | b != 0).collect();
    for (address, _) in (START..).zip(&is_covered).filter(|(_, is)| **is) {
        let mut places = WRITTEN.iter();
        if !places.any(|(start, end)| (*start..*end).contains(&address)) {
            return unsupported(&format!("a setting at the address 0x{address:04X}"));
        }
    }
    let mut segment = segment.clone();
    let group_config = (GROUP_CONFIG - START) as usize;
    segment.data[group_config] |= !segment.settings[group_config];
    let first = areas(&segment, is_covered, &segment.settings);
    if first.is_empty() {
        return unsupported("no settings in memory");
    }
    let second = first.iter().cloned().map(|mut area| {
        area.block.address |= SECOND;
        area
    });
    let [m1, m2] = image.manufacturer.to_be_bytes();
    let [n1, n2] = image.application_number.to_be_bytes();
    Ok(Job {
        address,
        // Not used here.
        family: Family::System705,
        manufacturer: image.manufacturer,
        original_manufacturer: image.original_manufacturer,
        is_prepared: false,
        application: [m1, m2, n1, n2, image.application_version],
        pei_type: image.pei_type,
        checks: Vec::new(),
        areas: first.iter().cloned().chain(second).collect(),
        links: None,
        system_b: None,
        interface: None,
        coupler: Some(Coupler::old(image.mask_version)),
    })
}

/// ETS checks nothing but the type either: the coupler does not know its product.
fn identify(device: &mut Device, system_type: u16) -> Result<(), Error> {
    let found = device.descriptor()?.to_be_bytes();
    same("the system type", &system_type.to_be_bytes(), &found)?;
    if system_type == WITH_PROPERTIES {
        optional(device.read_property(0, PID_MAX_APDU, 1))?;
    }
    Ok(())
}

fn read_memory(device: &mut Device, address: u32, length: usize) -> Result<Vec<u8>, Error> {
    let start = address as u16;
    if !is_table(address) && address & SECOND == 0 {
        return Ok(device.read_memory(start, length)?);
    }
    let mut found = Vec::new();
    while found.len() < length {
        let count = (length - found.len()).min(BLOCK);
        let next = start + found.len() as u16;
        found.extend(if is_table(address) {
            device.read_filter_table(next, count)?
        } else {
            device.read_second_memory(next, count)?
        });
    }
    Ok(found)
}

/// Whether it is the right type. Nothing in the device can change.
pub fn check(job: &Job, tunnel: &mut Tunnel, system_type: u16) -> Result<(), Error> {
    let mut device = Device::connect(tunnel, job.address, Access::ReadOnly)?;
    identify(&mut device, system_type)
}

pub fn read(job: &Job, tunnel: &mut Tunnel, system_type: u16) -> Result<Vec<Block>, Error> {
    let mut device = Device::connect(tunnel, job.address, Access::ReadOnly)?;
    identify(&mut device, system_type)?;
    let blocks = job.areas.iter().map(|area| &area.block);
    let read = |block: &Block| {
        Ok(Block {
            address: block.address,
            data: read_memory(&mut device, block.address, block.data.len())?,
        })
    };
    blocks.map(read).collect()
}

/// Writes memory of one of the two units. In verify mode, the device answers with
/// what it has stored. Otherwise, only what differs is written and read again.
fn write_memory(
    device: &mut Device,
    address: u32,
    data: &[u8],
    is_verifying: bool,
) -> Result<(), Error> {
    let is_second = address & SECOND != 0;
    let mut offset = 0;
    let mut data = data;
    if !is_verifying {
        let found = read_memory(device, address, data.len())?;
        let differs = |index: &usize| found[*index] != data[*index];
        let Some(first) = (0..data.len()).find(differs) else {
            return Ok(());
        };
        let last = (0..data.len()).rfind(differs).unwrap_or(first);
        data = &data[first..=last];
        offset = first as u32;
    }
    let start = (address + offset) as u16;
    match (is_second, is_verifying) {
        (false, true) => device.write_memory_verified(start, data)?,
        (false, false) => device.write_memory(start, data)?,
        (true, true) => device.write_second_memory_verified(start, data)?,
        (true, false) => {
            device.write_second_memory(start, data)?;
            if device.read_second_memory(start, data.len())? != data {
                return Err(Error::NotStored(address + offset));
            }
        }
    }
    Ok(())
}

/// The bytes of one unit in blocks that fit into a telegram.
fn blocks_of(unit: u32, areas: &[Area], kind: Kind) -> Vec<Block> {
    let blocks = areas.iter().map(|area| &area.block);
    let of_unit = blocks.filter(|b| !is_table(b.address) && b.address & SECOND == unit);
    let mut bytes: BTreeMap<u32, u8> = of_unit
        .flat_map(|block| (block.address..).zip(block.data.iter().copied()))
        .collect();
    if kind == Kind::New {
        bytes.insert(unit | ERRORS, 0xFF);
    }
    let mut found: Vec<Block> = Vec::new();
    for (address, byte) in bytes {
        match found.last_mut() {
            Some(last)
                if last.address + last.data.len() as u32 == address && last.data.len() < BLOCK =>
            {
                last.data.push(byte);
            }
            _ => found.push(Block {
                address,
                data: vec![byte],
            }),
        }
    }
    found
}

/// The part that changes the device.
pub fn write(
    job: &Job,
    areas: &[Area],
    tunnel: &mut Tunnel,
    (system_type, writes_table): (u16, bool),
    kind: Kind,
    started: &mut bool,
    report: &mut dyn FnMut(Step),
) -> Result<(), Error> {
    let settings = [0, SECOND].map(|unit| blocks_of(unit, areas, kind));
    let table: Vec<Block> = match kind {
        _ if !writes_table => Vec::new(),
        // All of it, because nobody knows what the coupler has there.
        Kind::New => {
            let mut all = vec![0; TABLE_SIZE];
            for block in areas.iter().map(|area| &area.block) {
                if is_table(block.address) {
                    let start = (block.address - TABLE) as usize;
                    all[start..start + block.data.len()].copy_from_slice(&block.data);
                }
            }
            let blocks = all.chunks(BLOCK).enumerate();
            let block = |(index, data): (usize, &[u8])| Block {
                address: TABLE + (index * BLOCK) as u32,
                data: data.to_vec(),
            };
            blocks.map(block).collect()
        }
        Kind::Update => {
            let blocks = areas.iter().map(|area| &area.block);
            blocks.filter(|b| is_table(b.address)).cloned().collect()
        }
    };
    let blocks = settings.iter().flatten().chain(&table);
    let total = blocks.map(|block| block.data.len()).sum();
    let mut done = 0;
    let mut written = |length| {
        done += length;
        report(Step::Writing { done, total });
    };
    written(0);

    let mut device = Device::connect(tunnel, job.address, Access::ReadWrite)?;
    identify(&mut device, system_type)?;
    *started = true;
    let is_verifying = system_type == WITH_PROPERTIES;
    if is_verifying {
        set_verify_mode(&mut device)?;
    }
    for block in settings.iter().flatten() {
        write_memory(&mut device, block.address, &block.data, is_verifying)?;
        written(block.data.len());
    }
    for unit in [0, SECOND] {
        write_memory(
            &mut device,
            unit | u32::from(RUN_ERROR),
            &[0xFF],
            is_verifying,
        )?;
    }
    if is_verifying {
        let control = device.read_property(0, PID_DEVICE_CONTROL, 1)?;
        let control = control.first().copied().unwrap_or(0) & !VERIFY_MODE;
        device.write_property(0, PID_DEVICE_CONTROL, 1, &[control])?;
    }
    if !writes_table {
        return Ok(());
    }

    let mode = device.read_memory(MODE, 1)?[0];
    device.write_memory(MODE, &[mode & !1])?;
    device.restart()?;
    let end = Instant::now() + RESTART_TIMEOUT;
    let mut device = loop {
        thread::sleep(Duration::from_secs(1));
        // The device may still be starting.
        let is_over = Instant::now() >= end || !tunnel.is_alive();
        match check(job, tunnel, system_type) {
            Ok(()) => break Device::connect(tunnel, job.address, Access::ReadWrite)?,
            Err(Error::Bus(_)) if !is_over => {}
            Err(error) => return Err(error),
        }
    };
    device.open_filter_table()?;
    for Block { address, data } in &table {
        let found = read_memory(&mut device, *address, data.len())?;
        let differs = |index: &usize| found[*index] != data[*index];
        if let Some(first) = (0..data.len()).find(differs) {
            let last = (0..data.len()).rfind(differs).unwrap_or(first);
            let start = address + first as u32;
            let part = &data[first..=last];
            device.write_filter_table_unverified(start as u16, part)?;
            if read_memory(&mut device, start, part.len())? != part {
                return Err(Error::NotStored(start));
            }
        }
        written(data.len());
    }
    Ok(())
}
