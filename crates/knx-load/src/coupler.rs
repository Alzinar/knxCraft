//! Couplers between two lines with twisted pair, of the system type 0x0912.
//! Their settings are properties of an object of the type 6, and their filter
//! table has memory of its own, with one bit for each group address.
//!
//! The order of the telegrams comes from recordings of ETS 6.4.1 with the
//! Siemens N 140/13, for a new coupler and for a changed setting. How only the
//! filter table is loaded comes from the KNX master data, and a recording confirms it.

use knx_ip::{Access, Device, Tunnel, parse_address};
use knx_project::{DeviceImage, Segment};

use crate::{
    ADDRESSES, APPLICATION, Area, Block, DEFAULT_KEY, Error, Family, Job, LOAD_COMPLETED, LOADED,
    LOADING, PID_LOAD_CONTROL, PID_MANUFACTURER, PID_MAX_APDU, PID_SERIAL_NUMBER, START_LOADING,
    Step, UNLOAD, UNLOADED, family::optional, load_control, number, old_coupler, parse_hex, same,
    set_verify_mode,
};

pub const SYSTEM_TYPES: std::ops::RangeInclusive<u16> = 0x0900..=0x09FF;
const SYSTEM_TYPE: u16 = 0x0912;
/// Type of the object that has all settings of a coupler.
const ROUTER: u8 = 6;
const PID_OBJECT_TYPE: u8 = 1;
const PID_MAX_ROUTING_APDU: u8 = 58;
/// What ETS writes for all couplers of this type, before the settings are put in.
const PROPERTIES: [(u8, u8); 4] = [(52, 0x77), (53, 0x77), (54, 0x17), (55, 0x17)];
/// Most objects that a coupler may have.
const MAX_OBJECTS: u8 = 16;
/// First byte of the filter table.
pub const TABLE: u32 = 0x0200;
/// Bytes of the filter table in one telegram.
const BLOCK: usize = 11;

#[derive(Debug, Clone)]
pub struct Coupler {
    writes_table: bool,
    /// The system type of a coupler with its settings in the memory.
    old: Option<u16>,
}

/// What [`Coupler::write`] does besides the content.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    New,
    Update,
}

pub fn for_settings(image: &DeviceImage, other: &DeviceImage) -> Result<Job, Error> {
    if old_coupler::is_old(image) {
        return old_coupler::for_settings(image, other);
    }
    let unsupported = |what: &str| Err(Error::Unsupported(what.to_owned()));
    if image.mask_version != SYSTEM_TYPE || !image.has_new_coupler_style {
        return unsupported(&format!(
            "a coupler of the system type 0x{:04X}",
            image.mask_version
        ));
    }
    if image.load_procedure_style != "MergedProcedure" {
        return unsupported(&format!("load procedure {}", image.load_procedure_style));
    }
    if let Some(problem) = image.problems.first() {
        return unsupported(problem);
    }
    // Some products define memory without using it.
    let is_used = |segment: &Segment| {
        let mut bits = segment.defined.iter().chain(&segment.settings);
        bits.any(|bits| *bits != 0)
    };
    if image.segments.iter().any(is_used) || !image.properties.is_empty() {
        return unsupported("a setting that is not in the properties of the coupler");
    }
    let Some(address) = parse_address(&image.address) else {
        return unsupported(&format!("address {}", image.address));
    };

    let mut ids: Vec<(u8, u8)> = PROPERTIES.to_vec();
    let mut checks = Vec::new();
    let mut place = "";
    for (name, attributes) in &image.load_steps {
        let get = |name: &str| {
            let found = attributes.iter().find(|(n, _)| n == name);
            found.map(|(_, value)| value.as_str())
        };
        let byte = |name| number(attributes, name).and_then(|n| u8::try_from(n).ok());
        match (place, name.as_str()) {
            (_, "LoadProcedure") => place = get("MergeId").unwrap_or_default(),
            ("1", "LdCtrlCompareProp") => {
                let value = get("InlineData").and_then(parse_hex);
                match (byte("ObjIdx"), byte("PropId"), value) {
                    (Some(object), Some(id), Some(value)) => checks.push((object, id, value)),
                    _ => return unsupported("a check of the product"),
                }
            }
            ("3", "LdCtrlWriteProp")
                if byte("ObjType") == Some(ROUTER) && get("InlineData").is_none() =>
            {
                match byte("PropId") {
                    Some(id) => ids.push((id, 0)),
                    None => return unsupported("the load step LdCtrlWriteProp"),
                }
            }
            _ => return unsupported(&format!("the load step {name}")),
        }
    }
    let manufacturer = (0, PID_MANUFACTURER);
    if !checks
        .iter()
        .any(|check| (check.0, check.1) == manufacturer)
    {
        let value = image.manufacturer.to_be_bytes().to_vec();
        checks.insert(0, (manufacturer.0, manufacturer.1, value));
    }

    let mut areas = Vec::new();
    for (id, fixed) in ids {
        let mut data = vec![fixed];
        let property = image.typed_properties.iter().find(|p| p.id == id);
        if let Some(property) = property {
            data.resize(property.data.len().max(1), 0);
            let bits = property.data.iter().zip(&property.mask);
            for (byte, (value, mask)) in data.iter_mut().zip(bits) {
                *byte = *byte & !mask | value & mask;
            }
        }
        let block = Block {
            address: u32::from(ROUTER) << 24 | u32::from(id),
            data,
        };
        let is_written = vec![true; block.data.len()];
        areas.push(Area::new(APPLICATION, block, is_written));
    }
    let is_loaded = |object_type: u8, id: u8| {
        object_type == ROUTER && areas.iter().any(|area| area.block.address as u8 == id)
    };
    let mut settings = image.typed_properties.iter();
    if let Some(setting) = settings.find(|p| !is_loaded(p.object_type, p.id)) {
        return unsupported(&format!("a setting in the property {}", setting.id));
    }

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
        checks,
        areas,
        links: None,
        system_b: None,
        interface: None,
        coupler: Some(Coupler {
            writes_table: false,
            old: None,
        }),
    })
}

/// Adds the filter table. The job is about all bytes of it that are not zero here
/// or in the `other` state.
pub fn with_table(
    mut job: Job,
    image: &DeviceImage,
    other: &DeviceImage,
    with_settings: bool,
) -> Result<Job, Error> {
    let mut bytes = filter_table(image)?;
    let other = filter_table(other)?;
    let old = job.coupler.as_ref().and_then(|coupler| coupler.old);
    if old.is_some() {
        // A setting says what happens to the main groups above.
        bytes.truncate(old_coupler::TABLE_SIZE);
    }
    let mut blocks: Vec<Block> = Vec::new();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == 0 && other[index] == 0 {
            continue;
        }
        let address = TABLE + index as u32;
        match blocks.last_mut() {
            Some(last)
                if last.address + last.data.len() as u32 == address && last.data.len() < BLOCK =>
            {
                last.data.push(*byte);
            }
            _ => blocks.push(Block {
                address,
                data: vec![*byte],
            }),
        }
    }
    if !with_settings {
        job.areas.clear();
    }
    job.areas.extend(blocks.into_iter().map(|block| {
        let is_written = vec![true; block.data.len()];
        Area::new(ADDRESSES, block, is_written)
    }));
    job.coupler = Some(Coupler {
        writes_table: true,
        old,
    });
    Ok(job)
}

/// One bit for each group address. The lowest bit of the first byte is for 0.
fn filter_table(image: &DeviceImage) -> Result<Vec<u8>, Error> {
    let table = image.filter_table.as_ref();
    let table = table.ok_or_else(|| Error::Unsupported("the filter table".to_owned()))?;
    let table = table.as_ref();
    let addresses = table.map_err(|what| Error::Unsupported(what.clone()))?;
    let mut bytes = vec![0; 0x2000];
    for address in addresses.iter().map(|address| address.raw()) {
        bytes[usize::from(address / 8)] |= 1 << (address % 8);
    }
    Ok(bytes)
}

/// ETS clears the table first, so each of its bytes can be 0 for a while.
pub fn is_temporary(address: u32, byte: u8) -> bool {
    is_table(address) && byte == 0
}

pub fn is_table(address: u32) -> bool {
    address >> 24 == 0 && address >= TABLE
}

impl Coupler {
    pub fn old(system_type: u16) -> Self {
        Self {
            writes_table: false,
            old: Some(system_type),
        }
    }

    pub fn writes_table(&self) -> bool {
        self.writes_table
    }

    /// Checks that it is the right device. Returns its object with the settings
    /// and the load state of that.
    fn identify(&self, job: &Job, device: &mut Device) -> Result<(u8, u8), Error> {
        let descriptor = device.descriptor()?.to_be_bytes();
        same("the system type", &SYSTEM_TYPE.to_be_bytes(), &descriptor)?;
        optional(device.read_property(0, PID_MAX_APDU, 1))?;
        device.authorize(DEFAULT_KEY)?;
        device.read_property(0, PID_SERIAL_NUMBER, 1)?;
        let mut router = None;
        for object in 0..MAX_OBJECTS {
            if device.read_property(object, PID_OBJECT_TYPE, 1)? == [0, ROUTER] {
                router = Some(object);
                break;
            }
        }
        let router =
            router.ok_or_else(|| Error::Unsupported("a coupler without settings".into()))?;
        optional(device.read_property(router, PID_MAX_ROUTING_APDU, 1))?;
        for (object, property, value) in &job.checks {
            let found = device.read_property(*object, *property, 1)?;
            same("the hardware", value, &found)?;
        }
        let state = device.read_property(router, PID_LOAD_CONTROL, 1)?;
        let state = *state.first().ok_or(Error::NotLoaded(UNLOADED))?;
        Ok((router, state))
    }

    pub fn state(&self, job: &Job, tunnel: &mut Tunnel) -> Result<u8, Error> {
        if let Some(system_type) = self.old {
            // It does not say whether it was loaded. This still finds another type.
            old_coupler::check(job, tunnel, system_type)?;
            return Ok(UNLOADED);
        }
        let mut device = Device::connect(tunnel, job.address, Access::ReadOnly)?;
        Ok(self.identify(job, &mut device)?.1)
    }

    /// The content that the job is about, and the load state.
    pub fn read(&self, job: &Job, tunnel: &mut Tunnel) -> Result<(Vec<Block>, u8), Error> {
        if let Some(system_type) = self.old {
            return Ok((old_coupler::read(job, tunnel, system_type)?, LOADED));
        }
        let mut device = Device::connect(tunnel, job.address, Access::ReadOnly)?;
        let (router, state) = self.identify(job, &mut device)?;
        let mut found = Vec::new();
        for Block { address, data } in job.areas.iter().map(|area| &area.block) {
            let content = if address >> 24 == 0 {
                device.read_filter_table(*address as u16, data.len())?
            } else {
                device.read_property(router, *address as u8, 1)?
            };
            if content.len() != data.len() {
                return Err(Error::MemoryChanged(*address));
            }
            found.push(Block {
                address: *address,
                data: content,
            });
        }
        Ok((found, state))
    }

    /// Reads the settings of a coupler that was just loaded. It has answered with
    /// its filter table already.
    pub fn verify(&self, job: &Job, tunnel: &mut Tunnel) -> Result<(), Error> {
        let mut settings = job.clone();
        settings.areas.retain(|area| area.machine == APPLICATION);
        let (found, state) = self.read(&settings, tunnel)?;
        if state != LOADED {
            return Err(Error::NotLoaded(state));
        }
        match settings.changes(&found).first() {
            Some(change) => Err(Error::NotStored(change.address)),
            None => Ok(()),
        }
    }

    /// The part that changes the device.
    pub fn write(
        &self,
        job: &Job,
        areas: &[Area],
        tunnel: &mut Tunnel,
        kind: Kind,
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        if let Some(system_type) = self.old {
            let what = (system_type, self.writes_table);
            return old_coupler::write(job, areas, tunnel, what, kind, started, report);
        }
        let total = areas.iter().map(|area| area.block.data.len()).sum();
        let mut done = 0;
        report(Step::Writing { done, total });
        let mut device = Device::connect(tunnel, job.address, Access::ReadWrite)?;
        let (router, state) = self.identify(job, &mut device)?;
        if kind == Kind::Update && state != LOADED && state != LOADING {
            return Err(Error::NotLoaded(state));
        }
        let event = |device: &mut Device, event: u8, expected: u8| {
            let value = [event, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            load_control(device, router, &value, expected)
        };
        *started = true;
        if kind == Kind::New {
            event(&mut device, UNLOAD, UNLOADED)?;
        }
        event(&mut device, START_LOADING, LOADING)?;
        let blocks = |is_table: bool| {
            let blocks = areas.iter().map(|area| &area.block);
            blocks.filter(move |block| (block.address >> 24 == 0) == is_table)
        };
        for Block { address, data } in blocks(false) {
            if device.write_property(router, *address as u8, 1, data)? != *data {
                return Err(Error::NotStored(*address));
            }
            done += data.len();
            report(Step::Writing { done, total });
        }
        if self.writes_table {
            device.clear_filter_table(router)?;
            set_verify_mode(&mut device)?;
            device.open_filter_table()?;
            for Block { address, data } in blocks(true) {
                // What has to be 0 was cleared.
                let mut start = 0;
                for part in data.split_inclusive(|byte| *byte == 0) {
                    let used = part.strip_suffix(&[0]).unwrap_or(part);
                    if !used.is_empty() {
                        device.write_filter_table(*address as u16 + start, used)?;
                    }
                    start += part.len() as u16;
                }
                done += data.len();
                report(Step::Writing { done, total });
            }
        }
        event(&mut device, LOAD_COMPLETED, LOADED)?;
        Ok(())
    }
}
