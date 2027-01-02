//! Writes changed settings and links to a device, as ETS does with "Program
//! (partial)".
//!
//! [`Job::read`] only reads. [`Job::program`] writes, and only if the device
//! still has exactly the memory that the caller expects. So a caller can show
//! what will change, ask, and be sure that nothing else changes.
//!
//! The order of the telegrams was taken from recordings of ETS 6.4.1 with
//! devices of the system types 0x0021, 0x0025, 0x0701, 0x0705, 0x07B0 (System B) and 0x0912
//! (couplers), and devices and an interface of the system type 0x0012. The system types 0x0010, 0x0011,
//! 0x0013, 0x0020 and 0x0910 are loaded like their relatives. Other system types are refused.

mod bcu1;
mod coupler;
mod family;
mod full;
mod interface;
mod old_coupler;
mod system_b;

use std::fmt;
use std::thread;
use std::time::{Duration, Instant};

use knx_ip::{Access, Device, Tunnel, parse_address};
use knx_project::{
    Device as ProjectDevice, DeviceImage, Form, HiddenSetting, NO_ADDRESS, SegmentKind, Tables,
};

use coupler::Coupler;
use family::Family;
pub use full::FullDownload;
use interface::Interface;
use system_b::SystemB;

/// Key of devices that are not protected.
const DEFAULT_KEY: u32 = 0xFFFF_FFFF;
/// Load state machines, which are also the object indexes.
const ADDRESSES: u8 = 1;
const ASSOCIATIONS: u8 = 2;
const APPLICATION: u8 = 3;

const PID_LOAD_CONTROL: u8 = 5;
const PID_SERIAL_NUMBER: u8 = 11;
const PID_MANUFACTURER: u8 = 12;
const PID_PROGRAM_VERSION: u8 = 13;
const PID_DEVICE_CONTROL: u8 = 14;
const PID_MAX_APDU: u8 = 56;
const PID_HARDWARE_TYPE: u8 = 78;
const HARDWARE_TYPE_SIZE: usize = 6;
const VERIFY_MODE: u8 = 4;

const START_LOADING: u8 = 1;
const LOAD_COMPLETED: u8 = 2;
const LOAD_CONTROL: u8 = 3;
const UNLOAD: u8 = 4;
/// Kinds of `LOAD_CONTROL`.
const TASK_SEGMENT: u8 = 2;
const TASK_POINTERS: u8 = 3;
const TASK_CONTROL_1: u8 = 4;
const TASK_CONTROL_2: u8 = 5;
const UNLOADED: u8 = 0;
const LOADED: u8 = 1;
const LOADING: u8 = 2;

const BLOCK: usize = 12;
const SECOND_APPLICATION: u8 = 4;
const ATTEMPTS: usize = 3;
const RESTART_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// KnxCraft cannot program this device yet.
    Unsupported(String),
    /// The device on the bus is not the one of the project.
    WrongDevice {
        what: &'static str,
        expected: String,
        found: String,
    },
    /// The application is not loaded, so a partial download is not possible.
    NotLoaded(u8),
    /// The memory differs from what the caller expects, first at this address.
    /// Nothing was written.
    MemoryChanged(u32),
    /// The device has an application already, so it is not a new one.
    AlreadyLoaded,
    /// After programming, the memory is not as written, first at this address.
    NotStored(u32),
    /// While loading, the device has chosen another place for its settings. So the
    /// rest of the application is not there any more.
    Moved,
    /// Programming failed after writing had started. The device does not work
    /// until it is programmed again. The same job can be repeated.
    Incomplete(Box<Error>),
    /// Everything was written, but the device could not be read again. The same
    /// job can be repeated.
    NotChecked(Box<Error>),
    Bus(knx_ip::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "programming is not supported: {what}"),
            Self::WrongDevice {
                what,
                expected,
                found,
            } => write!(
                f,
                "the device does not match the project: {what} is {found}, expected {expected}"
            ),
            Self::NotLoaded(state) => write!(
                f,
                "the device has no loaded application (state {state}), so it needs a full download"
            ),
            Self::MemoryChanged(address) => write!(
                f,
                "the memory of the device is not as expected at {}, nothing was written",
                format_place(*address)
            ),
            Self::AlreadyLoaded => write!(
                f,
                "the device has an application already, so it is not a new one"
            ),
            Self::NotStored(address) => write!(
                f,
                "the device was programmed, but its memory is not as written at {}",
                format_place(*address)
            ),
            Self::Moved => write!(
                f,
                "the device has moved its application, so it has to be loaded completely with ETS"
            ),
            Self::Incomplete(error) => write!(
                f,
                "programming was interrupted, repeat it because the device does not work now: {error}"
            ),
            Self::NotChecked(error) => write!(
                f,
                "the device was written and restarted, but it could not be checked, so repeat it: \
                 {error}"
            ),
            Self::Bus(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<knx_ip::Error> for Error {
    fn from(error: knx_ip::Error) -> Self {
        Self::Bus(error)
    }
}

/// A place in the memory as text. See [`SegmentKind::start`] for memory whose
/// place only the device knows.
pub fn format_place(address: u32) -> String {
    match address >> 24 {
        0 => format!("0x{address:04X}"),
        object => format!("{object}:0x{:04X}", address & 0xFF_FFFF),
    }
}

/// The content of the memory that holds the settings. Its place can be shown
/// with [`format_place`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub address: u32,
    pub data: Vec<u8>,
}

/// What [`Job::program_with`] is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Reads whether the device still is as expected.
    Checking,
    /// So many bytes of all are written.
    Writing {
        done: usize,
        total: usize,
    },
    Restarting,
    /// The device has the right memory after its restart.
    Checked,
}

/// A byte of the device that programming changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub address: u32,
    pub before: u8,
    pub after: u8,
}

/// A byte of hidden settings that the device has with another value than the
/// project. Programming leaves it as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub address: u32,
    pub device: u8,
    pub project: u8,
    /// IDs of the settings, see [`HiddenSetting::id`]. Several settings can
    /// share a place in the memory.
    pub settings: Vec<String>,
}

/// A part of the memory that a job is about.
#[derive(Debug, Clone)]
struct Area {
    /// Load state machine that the memory belongs to.
    machine: u8,
    block: Block,
    /// Which bytes the job writes.
    is_written: Vec<bool>,
    /// Bytes at the start that the state of this job needs. The rest is there
    /// because another state needs it.
    used: usize,
    /// Bits of settings that are hidden in the state of this job.
    hidden: Vec<u8>,
    hidden_settings: Vec<HiddenSetting>,
    /// Bits that are written as the device has them.
    kept: Vec<u8>,
}

/// What a job for links needs besides the memory.
#[derive(Debug, Clone)]
struct Links {
    tables: Tables,
    /// Load state machine, and what reserves the memory of its table and names
    /// the application.
    controls: Vec<(u8, [u8; 10], [u8; 10])>,
}

/// What is needed to bring the settings or links of one device into its memory.
#[derive(Debug, Clone)]
pub struct Job {
    address: u16,
    family: Family,
    manufacturer: u16,
    /// The one that has developed the application, if the product names it.
    original_manufacturer: Option<u16>,
    /// Whether the product wants what [`Family::prepare`] does.
    is_prepared: bool,
    /// Manufacturer, number and version of the application.
    application: [u8; 5],
    pei_type: u8,
    /// Properties that the product wants to have checked: object, property and
    /// value.
    checks: Vec<(u8, u8, Vec<u8>)>,
    /// In the order of the telegrams.
    areas: Vec<Area>,
    links: Option<Links>,
    system_b: Option<SystemB>,
    interface: Option<Interface>,
    coupler: Option<Coupler>,
}

/// A state of a device in the project, with its memory.
pub type State<'a> = (&'a ProjectDevice, &'a DeviceImage);

/// A job for the new state, and one for the old state about the same memory.
/// Like ETS, they are only about the settings or only about the links if that is
/// enough.
///
/// Unlike ETS, the job for the new state keeps what the device has for settings
/// that are hidden in both states. Some devices change them on their own.
pub fn jobs(new: State, old: State) -> Result<(Job, Job), Error> {
    let mut job = Job::for_settings(new.1, old.1)?;
    let mut old_job = Job::for_settings(old.1, new.1)?;
    if !new.0.has_same_objects(old.0) {
        let settings = |job: &Job| {
            let areas = job.areas.iter().filter(|area| area.machine != ADDRESSES);
            areas.flat_map(Area::writes).collect::<Vec<_>>()
        };
        let with_settings = settings(&job) != settings(&old_job);
        job = Job::with_links(new.1, old.1, with_settings)?;
        old_job = Job::with_links(old.1, new.1, with_settings)?;
    }
    if let Some(system_b) = &mut job.system_b {
        system_b.writes_all = false;
    }
    for (area, old) in job.areas.iter_mut().zip(&old_job.areas) {
        area.keep_hidden(old);
    }
    Ok((job, old_job))
}

fn mask_of(setting: &HiddenSetting) -> impl Iterator<Item = (usize, u8)> {
    let bits = setting.bit_offset..setting.bit_offset + setting.bits;
    bits.map(|bit| (bit / 8, 0x80 >> (bit % 8)))
}

impl Area {
    fn new(machine: u8, block: Block, is_written: Vec<bool>) -> Self {
        let none = vec![0; block.data.len()];
        Self {
            machine,
            used: block.data.len(),
            block,
            is_written,
            hidden: none.clone(),
            hidden_settings: Vec::new(),
            kept: none,
        }
    }

    /// Keeps the bits that are hidden here and in the `old` state.
    fn keep_hidden(&mut self, old: &Self) {
        if (self.block.address, self.block.data.len()) != (old.block.address, old.block.data.len())
        {
            return;
        }
        let both = self.hidden.iter().zip(&old.hidden);
        self.kept = both.map(|(new, old)| new & old).collect();
        // The product may calculate hidden settings from others. If that has a
        // new result, or if a setting comes into use, it is written as a whole.
        let settings = self.hidden_settings.iter().chain(&old.hidden_settings);
        for setting in settings.filter(|setting| setting.is_in_use) {
            let is_same = self.hidden_settings.contains(setting)
                && old.hidden_settings.contains(setting)
                && mask_of(setting).all(|(index, mask)| {
                    (self.block.data[index] ^ old.block.data[index]) & mask == 0
                });
            if !is_same {
                mask_of(setting).for_each(|(index, mask)| self.kept[index] &= !mask);
            }
        }
    }

    /// The area with the bits of `mask` as they are in `memory`.
    fn with_bits_of(&self, memory: &[Block], mask: &[u8]) -> Self {
        let mut area = self.clone();
        for (index, (byte, mask)) in area.block.data.iter_mut().zip(mask).enumerate() {
            if *mask != 0
                && let Some(found) = byte_at(memory, self.block.address + index as u32)
            {
                *byte = *byte & !mask | found & mask;
            }
        }
        area
    }

    fn writes(&self) -> Vec<Block> {
        self.writes_of(BLOCK)
    }

    /// The same, with this many bytes in each block at most.
    fn writes_of(&self, size: usize) -> Vec<Block> {
        let mut found = Vec::new();
        let mut index = 0;
        while index < self.block.data.len() {
            let length = self.is_written[index..]
                .iter()
                .take(size)
                .take_while(|is| **is)
                .count();
            if length > 0 {
                found.push(Block {
                    address: self.block.address + index as u32,
                    data: self.block.data[index..index + length].to_vec(),
                });
            }
            index += length.max(1);
        }
        found
    }
}

impl Job {
    /// A job for the settings.
    pub fn new(image: &DeviceImage) -> Result<Self, Error> {
        Self::for_settings(image, image)
    }

    /// The same, about all memory that has settings here or in the `other` state.
    fn for_settings(image: &DeviceImage, other: &DeviceImage) -> Result<Self, Error> {
        let unsupported = |what: String| Err(Error::Unsupported(what));
        if image.mask_version == system_b::SYSTEM_TYPE {
            return system_b::for_settings(image, other);
        }
        if interface::is_interface(image) {
            return interface::for_settings(image, other);
        }
        if (0x0010..=0x0013).contains(&image.mask_version) {
            return bcu1::for_settings(image, other);
        }
        if coupler::SYSTEM_TYPES.contains(&image.mask_version) {
            return coupler::for_settings(image, other);
        }
        let Some(family) = Family::of(image.mask_version) else {
            return unsupported(format!("system type 0x{:04X}", image.mask_version));
        };
        if image.load_procedure_style != "ProductProcedure" {
            return unsupported(format!("load procedure {}", image.load_procedure_style));
        }
        if let Some(problem) = image.problems.first() {
            return unsupported(problem.clone());
        }
        let Some(address) = parse_address(&image.address) else {
            return unsupported(format!("address {}", image.address));
        };

        let mut checks = Vec::new();
        for (name, attributes) in &image.load_steps {
            if name != "LdCtrlCompareProp" {
                continue;
            }
            let get = |name| attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v);
            let check = || {
                let object = get("ObjIdx")?.parse().ok()?;
                let property = get("PropId")?.parse().ok()?;
                Some((object, property, parse_hex(get("InlineData")?)?))
            };
            match check() {
                Some(check) => checks.push(check),
                None => return unsupported("a check of the product".to_owned()),
            }
        }

        for check in hardware_checks(image)? {
            // Most products of this type have a load step for that.
            if !checks
                .iter()
                .any(|(object, property, _)| (*object, *property) == (check.0, check.1))
            {
                checks.push(check);
            }
        }

        let mut areas = Vec::new();
        for segment in &image.segments {
            if segment.settings.iter().all(|mask| *mask == 0) {
                continue;
            }
            let start = match segment.kind {
                SegmentKind::Absolute(start) => start,
                SegmentKind::Relative(_) => return unsupported(segment.id.clone()),
            };
            let is_loaded = |(name, attributes): &(String, Vec<(String, String)>)| {
                let is = |name: &str, value: u32| {
                    let found = attributes.iter().find(|(n, _)| n == name);
                    found.is_some_and(|(_, v)| *v == value.to_string())
                };
                name == "LdCtrlAbsSegment"
                    && is("Address", start)
                    && is("LsmIdx", APPLICATION.into())
            };
            let end = start as usize + segment.data.len();
            if end > 0x1_0000 || !image.load_steps.iter().any(is_loaded) {
                return unsupported(segment.id.clone());
            }
            let block = Block {
                address: start,
                data: segment.data.clone(),
            };
            let is_written = segment.settings.iter().map(|mask| *mask != 0).collect();
            areas.push(Area {
                hidden: segment.hidden.clone(),
                hidden_settings: segment.hidden_settings.clone(),
                ..Area::new(APPLICATION, block, is_written)
            });
        }
        if areas.is_empty() {
            return unsupported("no settings in memory".to_owned());
        }

        let [m1, m2] = image.manufacturer.to_be_bytes();
        let [n1, n2] = image.application_number.to_be_bytes();
        if family != Family::System705
            && let Some((name, _)) = image.load_steps.iter().find(|step| !family.knows(step))
        {
            return unsupported(format!("the load step {name}"));
        }
        Ok(Self {
            address,
            family,
            manufacturer: image.manufacturer,
            original_manufacturer: image.original_manufacturer,
            is_prepared: image.load_steps.iter().any(family::is_preparation),
            application: [m1, m2, n1, n2, image.application_version],
            pei_type: image.pei_type,
            checks,
            areas,
            links: None,
            system_b: None,
            interface: None,
            coupler: None,
        })
    }

    /// A job for the group objects and their links, and for the settings too if
    /// `with_settings` is set.
    ///
    /// The tables of the device have different lengths before and after. `other`
    /// is the other state, so that a job for each of them is about the same part
    /// of the memory.
    pub fn with_links(
        image: &DeviceImage,
        other: &DeviceImage,
        with_settings: bool,
    ) -> Result<Self, Error> {
        let unsupported = |what: &str| Error::Unsupported(what.to_owned());
        let tables = |image: &DeviceImage| image.tables.clone().map_err(Error::Unsupported);
        let mut job = Self::for_settings(image, other)?;
        if job.interface.is_some() {
            // It has no group objects.
            return Ok(job);
        }
        if job.coupler.is_some() {
            return coupler::with_table(job, image, other, with_settings);
        }
        let (own, other) = (tables(image)?, tables(other)?);
        let area = |machine: u8, address: u32, mut data: Vec<u8>, other: Vec<u8>| {
            let mut is_written = vec![true; data.len()];
            let length = data.len().max(other.len());
            data.resize(length, 0);
            is_written.resize(length, false);
            Area::new(machine, Block { address, data }, is_written)
        };
        let mut areas = vec![
            area(
                ADDRESSES,
                own.addresses_at,
                address_table(&own),
                address_table(&other),
            ),
            area(
                ASSOCIATIONS,
                own.associations_at,
                association_table(&own),
                association_table(&other),
            ),
            area(
                APPLICATION,
                own.objects_at,
                own.objects.clone(),
                other.objects.clone(),
            ),
        ];
        if job.system_b.is_some() {
            areas[2].machine = system_b::OBJECTS;
            for area in &mut areas {
                // Reading fills up with zeros too.
                area.used = area.is_written.iter().filter(|is| **is).count();
                area.is_written.fill(true);
            }
            if with_settings {
                areas.append(&mut job.areas);
            }
            job.areas = areas;
            job.links = Some(Links {
                tables: own,
                controls: Vec::new(),
            });
            return Ok(job);
        }
        // Partial downloads were only recorded with products that load like this.
        if let Some((name, _)) = image.load_steps.iter().find(|step| !job.family.knows(step)) {
            return Err(unsupported(&format!("links with the load step {name}")));
        }
        areas[0].is_written[1..3].fill(false);
        let controls = if let Some([addresses, associations]) = shared_tables(&own) {
            // The second table moves, so both parts of the memory can overlap. They
            // have to be the same in the job for the other state.
            let places = [own.associations_at, other.associations_at];
            let ends = [&own, &other]
                .map(|tables| tables.associations_at + association_table(tables).len() as u32);
            let part = |machine, start: u32, end: u32, address: u32, table: Vec<u8>| {
                let offset = (address - start) as usize;
                let mut data = vec![0; (end - start) as usize];
                let mut is_written = vec![false; data.len()];
                is_written[offset..offset + table.len()].fill(true);
                data[offset..offset + table.len()].copy_from_slice(&table);
                let block = Block {
                    address: start,
                    data,
                };
                Area::new(machine, block, is_written)
            };
            let start = own.addresses_at;
            let end = places[0].max(places[1]);
            areas[0] = part(ADDRESSES, start, end, start, address_table(&own));
            areas[0].is_written[1..3].fill(false);
            areas[1] = part(
                ASSOCIATIONS,
                places[0].min(places[1]),
                ends[0].max(ends[1]),
                own.associations_at,
                association_table(&own),
            );
            if let Form::Fixed {
                associations_pointer: Some(place),
                ..
            } = own.form
            {
                let low = own.associations_at as u8;
                areas.push(area(APPLICATION, place, vec![low], Vec::new()));
            }
            if job.is_bcu_1() {
                Vec::new()
            } else {
                vec![
                    job.shared_controls(image, ADDRESSES, addresses),
                    job.shared_controls(image, ASSOCIATIONS, associations),
                ]
            }
        } else {
            vec![
                job.controls(
                    image,
                    ADDRESSES,
                    own.addresses_at,
                    areas[0].block.data.len(),
                ),
                job.controls(
                    image,
                    ASSOCIATIONS,
                    own.associations_at,
                    areas[1].block.data.len(),
                ),
            ]
        };
        let controls: Option<_> = controls.into_iter().collect();
        let controls = controls.ok_or_else(|| unsupported("the memory for the links"))?;
        if with_settings {
            job.areas.retain(|area| area.machine != ADDRESSES);
            areas.append(&mut job.areas);
        }
        if job.family != Family::System705 {
            let place = |area: &Area| {
                let steps = &image.load_steps;
                let step = steps
                    .iter()
                    .position(|step| loads(step, area.block.address));
                (area.machine, step, area.block.address)
            };
            areas.sort_by_key(place);
        }
        job.areas = areas;
        job.links = Some(Links {
            tables: own,
            controls,
        });
        Ok(job)
    }

    /// The same for a table that is not at the place of the product: address and
    /// size.
    fn shared_controls(
        &self,
        image: &DeviceImage,
        machine: u8,
        (start, size): (u16, u16),
    ) -> Option<(u8, [u8; 10], [u8; 10])> {
        let place = |name: &str| {
            let is_own = |(step, attributes): &&(String, Vec<_>)| {
                step == name && number(attributes, "LsmIdx") == Some(machine.into())
            };
            let step = image.load_steps.iter().find(is_own)?;
            number(&step.1, "Address").map(u32::from)
        };
        let place = place("LdCtrlAbsSegment").filter(|at| place("LdCtrlTaskSegment") == Some(*at));
        let (machine, mut reserve, mut name) = self.controls(image, machine, place?, 0)?;
        reserve[2..4].copy_from_slice(&start.to_be_bytes());
        reserve[4..6].copy_from_slice(&size.to_be_bytes());
        name[2..4].copy_from_slice(&start.to_be_bytes());
        Some((machine, reserve, name))
    }

    /// What the head of a program for a bus coupling unit 2 has besides the data
    /// of the product: the application, the type of the hardware on it, and the
    /// place of the second table.
    fn program_head(&self, place: u32, associations: u8) -> Vec<(u32, u8)> {
        let application = (family::PROGRAM..).zip(self.application);
        let others = [
            (family::PROGRAM_PEI_TYPE, self.pei_type),
            (place, associations),
        ];
        application.chain(others).collect()
    }

    /// What the product says about the memory of a table.
    fn controls(
        &self,
        image: &DeviceImage,
        machine: u8,
        table: u32,
        length: usize,
    ) -> Option<(u8, [u8; 10], [u8; 10])> {
        let steps = |name: &'static str| {
            let steps = image.load_steps.iter().filter(move |(n, _)| n == name);
            let attributes = steps.map(|(_, attributes)| attributes);
            attributes.filter(move |a| number(a, "LsmIdx") == Some(machine.into()))
        };
        let mut segments = steps("LdCtrlAbsSegment");
        let mut tasks = steps("LdCtrlTaskSegment");
        let (segment, task_step) = (segments.next()?, tasks.next()?);
        if segments.next().is_some() || tasks.next().is_some() {
            return None;
        }
        let size = number(segment, "Size")?;
        if u32::from(number(segment, "Address")?) != table || usize::from(size) < length {
            return None;
        }
        Some((
            machine,
            reserve(segment)?,
            task(task_step, self.pei_type, self.application)?,
        ))
    }

    fn is_bcu_1(&self) -> bool {
        matches!(self.family, Family::Bcu1 { .. })
    }

    /// Whether this job is also about the group objects and their links.
    pub fn writes_links(&self) -> bool {
        self.links.is_some() || self.coupler.as_ref().is_some_and(Coupler::writes_table)
    }

    /// Writes hidden settings too if the product gives them a value, and keeps
    /// only those that are not in use. This is for a device that has other
    /// visible settings than expected: the hidden ones may depend on them.
    pub fn keep_only_unused(&mut self) {
        for area in &mut self.areas {
            for setting in area.hidden_settings.iter().filter(|s| s.is_in_use) {
                mask_of(setting).for_each(|(index, mask)| area.kept[index] &= !mask);
            }
        }
    }

    /// The hidden settings that differ in the device and that stay so.
    pub fn kept(&self, memory: &[Block]) -> Vec<Kept> {
        let mut found = Vec::new();
        for area in &self.areas {
            for (index, (project, kept)) in area.block.data.iter().zip(&area.kept).enumerate() {
                let address = area.block.address + index as u32;
                let Some(device) = byte_at(memory, address) else {
                    continue;
                };
                let different = (device ^ project) & kept;
                if different == 0 {
                    continue;
                }
                let is_here = |setting: &&HiddenSetting| {
                    mask_of(setting).any(|(i, mask)| i == index && mask & different != 0)
                };
                let settings = area.hidden_settings.iter().filter(is_here);
                found.push(Kept {
                    address,
                    device,
                    project: device ^ different,
                    settings: settings.map(|setting| setting.id.clone()).collect(),
                });
            }
        }
        found
    }

    /// The memory that this job writes, in the order of the telegrams. Kept
    /// settings have the value of the project here.
    pub fn writes(&self) -> Vec<Block> {
        self.areas.iter().flat_map(Area::writes).collect()
    }

    /// How many bytes the job writes if the device has this memory.
    pub fn bytes_written(&self, memory: &[Block]) -> usize {
        match &self.system_b {
            Some(system_b) => system_b.bytes_written(self, memory),
            None => self.writes().iter().map(|block| block.data.len()).sum(),
        }
    }

    /// What the memory from [`Job::read`] holds after the job, if it is `memory`
    /// now.
    pub fn result(&self, memory: &[Block]) -> Vec<Block> {
        self.result_with(memory, |area| &area.kept)
    }

    /// The same, but the bits of `mask` stay as they are.
    fn result_with(&self, memory: &[Block], mask: fn(&Area) -> &[u8]) -> Vec<Block> {
        let mut result = memory.to_vec();
        let areas = self.areas.iter();
        let areas = areas.map(|area| area.with_bits_of(memory, mask(area)));
        for write in areas.flat_map(|area| area.writes()) {
            for (address, byte) in (write.address..).zip(&write.data) {
                for block in &mut result {
                    let offset = address.checked_sub(block.address);
                    let target = offset.and_then(|offset| block.data.get_mut(offset as usize));
                    if let Some(target) = target {
                        *target = *byte;
                    }
                }
            }
        }
        result
    }

    /// The bytes that will differ after the job.
    pub fn changes(&self, memory: &[Block]) -> Vec<Change> {
        differences(memory, &self.result(memory))
    }

    /// The bytes that show that the device was not programmed with the state of
    /// this job. Other than in [`Job::changes`], forms of the tables that mean
    /// the same do not count, and neither do hidden settings.
    pub fn unexpected(&self, memory: &[Block]) -> Vec<Change> {
        let mut found = differences(memory, &self.result_with(memory, |area| &area.hidden));
        let Some(Links { tables, .. }) = &self.links else {
            return found;
        };
        if let Form::Fixed {
            product_objects, ..
        } = tables.form
        {
            // A full download leaves the number of objects of the product.
            found.retain(|change| {
                (change.address, change.before) != (tables.objects_at, product_objects)
            });
        }
        let table = (tables.associations_at..).map_while(|address| byte_at(memory, address));
        let table: Vec<u8> = table.collect();
        if means_same(&table, tables) {
            let ends = memory.iter().filter_map(|block| {
                let end = block.address + block.data.len() as u32;
                (block.address..end)
                    .contains(&tables.associations_at)
                    .then_some(end)
            });
            let range = tables.associations_at..ends.max().unwrap_or(tables.associations_at);
            found.retain(|change| !range.contains(&change.address));
        }
        found
    }

    /// Checks that it is the right device and reads the memory that the job is
    /// about. Nothing in the device can change.
    pub fn read(&self, tunnel: &mut Tunnel) -> Result<Vec<Block>, Error> {
        if let Some(interface) = &self.interface {
            return interface.read(self, tunnel);
        }
        if let Some(coupler) = &self.coupler {
            return match coupler.read(self, tunnel)? {
                (memory, LOADED) => Ok(memory),
                (_, state) => Err(Error::NotLoaded(state)),
            };
        }
        let mut device = Device::connect(tunnel, self.address, Access::ReadOnly)?;
        if let Some(system_b) = &self.system_b {
            return system_b.read(self, &mut device);
        }
        let state = self.identify(&mut device)?;
        if state != LOADED {
            return Err(Error::NotLoaded(state));
        }
        if let Some(state) = self.states_of_tables(&mut device)?.find(|s| *s != LOADED) {
            return Err(Error::NotLoaded(state));
        }
        self.read_memory(&mut device)
    }

    /// Load states of the tables that the job writes.
    fn states_of_tables(
        &self,
        device: &mut Device,
    ) -> Result<impl Iterator<Item = u8> + use<>, Error> {
        let mut found = Vec::new();
        for (machine, ..) in self.links.iter().flat_map(|links| &links.controls) {
            found.push(self.family.state(device, *machine)?);
        }
        Ok(found.into_iter())
    }

    fn read_memory(&self, device: &mut Device) -> Result<Vec<Block>, Error> {
        let read = |area: &Area| {
            Ok(Block {
                address: area.block.address,
                data: device.read_long_memory(area.block.address, area.block.data.len())?,
            })
        };
        self.areas.iter().map(read).collect()
    }

    /// Writes the memory, restarts the device and reads the memory again.
    ///
    /// `expected` is the result of [`Job::read`] that the changes were
    /// calculated from. If the device has other memory now, nothing is written.
    /// Settings that are kept do not count: they stay as they are now.
    ///
    /// `started` is false at first. This sets it as soon as the device may have
    /// changed. After [`Error::Incomplete`] and [`Error::NotChecked`], call it
    /// again with the same `expected` and `started`. Then each byte may have its
    /// old or its new content.
    pub fn program(
        &self,
        tunnel: &mut Tunnel,
        expected: &[Block],
        started: &mut bool,
    ) -> Result<Vec<Block>, Error> {
        self.program_with(tunnel, expected, started, &mut |_| ())
    }

    /// Like [`Job::program`], and tells `report` about every step.
    pub fn program_with(
        &self,
        tunnel: &mut Tunnel,
        expected: &[Block],
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<Vec<Block>, Error> {
        report(Step::Checking);
        let memory = self.check_memory(tunnel, expected, *started)?;
        let areas = self.areas.iter();
        let areas: Vec<_> = areas
            .map(|area| area.with_bits_of(&memory, &area.kept))
            .collect();
        let mut attempt = 1;
        loop {
            let result = match (&self.system_b, &self.interface) {
                (Some(system_b), _) => {
                    system_b.write(self, tunnel, &areas, &memory, started, report)
                }
                (_, Some(interface)) => interface.write(self, tunnel, &areas, started, report),
                _ if let Some(coupler) = &self.coupler => {
                    coupler.write(self, &areas, tunnel, coupler::Kind::Update, started, report)
                }
                _ => self.write(tunnel, &areas, started, report),
            };
            match result {
                Ok(()) => break,
                Err(Error::Bus(_)) if attempt < ATTEMPTS && tunnel.is_alive() => attempt += 1,
                // Repeating does not help.
                Err(Error::Moved) => return Err(Error::Moved),
                Err(error) if *started => {
                    return Err(Error::Incomplete(error.into()));
                }
                Err(error) => return Err(error),
            }
        }
        report(Step::Restarting);
        let end = Instant::now() + RESTART_TIMEOUT;
        loop {
            thread::sleep(Duration::from_secs(1));
            match self.read(tunnel) {
                // The device may still be starting.
                Err(Error::Bus(_) | Error::NotLoaded(_))
                    if Instant::now() < end && tunnel.is_alive() => {}
                Err(error) => return Err(Error::NotChecked(error.into())),
                Ok(memory) => {
                    if self.changes(&memory).is_empty() {
                        report(Step::Checked);
                    }
                    return Ok(memory);
                }
            }
        }
    }

    fn check_memory(
        &self,
        tunnel: &mut Tunnel,
        expected: &[Block],
        started: bool,
    ) -> Result<Vec<Block>, Error> {
        let (memory, is_interrupted) = if let Some(interface) = &self.interface {
            (interface.read(self, tunnel)?, started)
        } else if let Some(coupler) = &self.coupler {
            let (memory, state) = coupler.read(self, tunnel)?;
            if state != LOADED && state != LOADING {
                return Err(Error::NotLoaded(state));
            }
            (memory, started || state == LOADING)
        } else if let Some(system_b) = &self.system_b {
            let mut device = Device::connect(tunnel, self.address, Access::ReadOnly)?;
            system_b.read_again(self, &mut device, expected, started)?
        } else {
            let mut device = Device::connect(tunnel, self.address, Access::ReadOnly)?;
            let state = self.identify(&mut device)?;
            let is_interrupted = started
                || state == LOADING
                || self.states_of_tables(&mut device)?.any(|s| s != LOADED);
            let memory = self.read_memory(&mut device)?;
            if state != LOADED && state != LOADING {
                return Err(Error::NotLoaded(state));
            }
            (memory, is_interrupted)
        };
        // After an interrupted attempt, a part has the new content already.
        let target = self.result(expected);
        for (index, (block, area)) in memory.iter().zip(&self.areas).enumerate() {
            let (Some(old), Some(new)) = (expected.get(index), target.get(index)) else {
                return Err(Error::MemoryChanged(block.address));
            };
            for (offset, byte) in block.data.iter().enumerate() {
                let kept = area.kept.get(offset).copied().unwrap_or(0);
                let is = |other: &Block| {
                    let other = other.data.get(offset);
                    other.is_some_and(|other| (other ^ byte) & !kept == 0)
                };
                let address = block.address + offset as u32;
                let is_temporary = self.is_bcu_1() && bcu1::is_temporary(address, *byte)
                    || self.coupler.is_some() && coupler::is_temporary(address, *byte);
                let is_new = is_interrupted && (is(new) || is_temporary);
                if old.address != block.address || !is(old) && !is_new {
                    return Err(Error::MemoryChanged(block.address + offset as u32));
                }
            }
        }
        Ok(memory)
    }

    /// The part that changes the device, telegram by telegram like ETS.
    fn write(
        &self,
        tunnel: &mut Tunnel,
        areas: &[Area],
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        let total = self.writes().iter().map(|block| block.data.len()).sum();
        let mut done = 0;
        let mut written = |length| {
            done += length;
            report(Step::Writing { done, total });
        };
        written(0);
        let mut device = Device::connect(tunnel, self.address, Access::ReadWrite)?;
        let state = self.identify(&mut device)?;
        if state != LOADED && state != LOADING {
            return Err(Error::NotLoaded(state));
        }
        *started = true;
        let family = self.family;
        if self.is_bcu_1() {
            let blocks = areas.iter().flat_map(Area::writes).collect();
            return bcu1::write(device, blocks, report);
        }
        if self.is_prepared {
            family.prepare(&mut device)?;
        }
        if let Some(links) = &self.links {
            for (machine, ..) in &links.controls {
                family.event(&mut device, *machine, UNLOAD, UNLOADED)?;
            }
            for (index, (machine, reserve, name)) in links.controls.iter().enumerate() {
                family.event(&mut device, *machine, START_LOADING, LOADING)?;
                family.control(&mut device, *machine, reserve, LOADING)?;
                if index == 0 {
                    family.start_verifying(&mut device)?;
                }
                write_areas(family, &mut device, areas, *machine, &mut written)?;
                family.control(&mut device, *machine, name, LOADING)?;
                family.event(&mut device, *machine, LOAD_COMPLETED, LOADED)?;
            }
        }
        family.event(&mut device, APPLICATION, START_LOADING, LOADING)?;
        if self.links.is_none() {
            family.start_verifying(&mut device)?;
        }
        write_areas(family, &mut device, areas, APPLICATION, &mut written)?;
        family.event(&mut device, APPLICATION, LOAD_COMPLETED, LOADED)?;
        device.restart()?;
        Ok(())
    }

    /// Fails unless the device has the application of the project. Returns the
    /// load state of the application.
    fn identify(&self, device: &mut Device) -> Result<u8, Error> {
        self.family.begin(device)?;
        let state = self.family.state(device, APPLICATION)?;
        // A bus coupling unit 1 keeps the name while it is loaded.
        if state == LOADED || self.is_bcu_1() && state == LOADING {
            let found = self.family.application(device)?;
            same("the application", &self.application, &found)?;
        }
        if self.family == Family::System705 {
            // Like ETS, which also looks at the second application.
            self.family.state(device, SECOND_APPLICATION)?;
        }
        self.check_hardware(device)?;
        Ok(state)
    }

    /// Like [`Job::identify`], for a device that has no application.
    fn identify_hardware(&self, device: &mut Device) -> Result<(), Error> {
        self.family.begin(device)?;
        self.check_hardware(device)
    }

    fn check_hardware(&self, device: &mut Device) -> Result<(), Error> {
        self.family
            .check_hardware(device, self.manufacturer, self.original_manufacturer)?;
        for (object, property, value) in &self.checks {
            // ETS compares once for itself and once for the load procedure.
            for _ in 0..2 {
                let found = device.read_property(*object, *property, 1)?;
                same(
                    "the hardware",
                    without_padding(value, *object, *property, &found),
                    &found,
                )?;
            }
        }
        Ok(())
    }
}

fn write_areas(
    family: Family,
    device: &mut Device,
    areas: &[Area],
    machine: u8,
    written: &mut dyn FnMut(usize),
) -> Result<(), Error> {
    for area in areas.iter().filter(|area| area.machine == machine) {
        for block in area.writes() {
            family.write(device, &block)?;
            written(block.data.len());
        }
    }
    Ok(())
}

fn byte_at(memory: &[Block], address: u32) -> Option<u8> {
    memory.iter().find_map(|block| {
        let offset = address.checked_sub(block.address)?;
        block.data.get(offset as usize).copied()
    })
}

/// What every connection starts with.
fn begin(device: &mut Device, system_type: u16) -> Result<(), Error> {
    let descriptor = device.descriptor()?;
    same(
        "the system type",
        &system_type.to_be_bytes(),
        &descriptor.to_be_bytes(),
    )?;
    // A device without this property takes the usual 15 bytes.
    let length = family::optional(device.read_property(0, PID_MAX_APDU, 1))?;
    let length = length.map(|found| found.iter().fold(0, |n, b| n << 8 | usize::from(*b)));
    if length.is_some_and(|length| length < BLOCK + 3) {
        return Err(Error::Unsupported("short telegrams".to_owned()));
    }
    device.authorize(DEFAULT_KEY)?;
    device.read_property(0, PID_SERIAL_NUMBER, 1)?;
    Ok(())
}

fn same(what: &'static str, expected: &[u8], found: &[u8]) -> Result<(), Error> {
    if found == expected {
        return Ok(());
    }
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
    Err(Error::WrongDevice {
        what,
        expected: hex(expected),
        found: hex(found),
    })
}

/// The hardware type has 6 bytes. Products may fill the expected value up with
/// zeros, which the device does not send.
fn without_padding<'a>(expected: &'a [u8], object: u8, property: u8, found: &[u8]) -> &'a [u8] {
    match expected.split_at_checked(HARDWARE_TYPE_SIZE) {
        Some((value, padding))
            if (object, property) == (0, PID_HARDWARE_TYPE)
                && found.len() == HARDWARE_TYPE_SIZE
                && padding.iter().all(|b| *b == 0) =>
        {
            value
        }
        _ => expected,
    }
}

type Attributes = [(String, String)];

fn number(attributes: &Attributes, name: &str) -> Option<u16> {
    let found = attributes.iter().find(|(n, _)| n == name);
    found.and_then(|(_, v)| v.parse().ok())
}

/// The value that reserves memory, from a step `LdCtrlAbsSegment`.
fn reserve(step: &Attributes) -> Option<[u8; 10]> {
    let byte = |name| number(step, name).and_then(|v| u8::try_from(v).ok());
    let [a1, a2] = number(step, "Address")?.to_be_bytes();
    let [s1, s2] = number(step, "Size")?.to_be_bytes();
    Some([
        LOAD_CONTROL,
        byte("SegType")?,
        a1,
        a2,
        s1,
        s2,
        byte("Access")?,
        byte("MemType")?,
        byte("SegFlags")?,
        0,
    ])
}

/// The value that names the application, from a step `LdCtrlTaskSegment`.
fn task(step: &Attributes, pei_type: u8, application: [u8; 5]) -> Option<[u8; 10]> {
    let [a1, a2] = number(step, "Address")?.to_be_bytes();
    let [m1, m2, n1, n2, version] = application;
    Some([
        LOAD_CONTROL,
        TASK_SEGMENT,
        a1,
        a2,
        pei_type,
        m1,
        m2,
        n1,
        n2,
        version,
    ])
}

/// In the fixed form, the bytes 1 and 2 are the address of the device itself,
/// which is not written.
fn address_table(tables: &Tables) -> Vec<u8> {
    let count = tables.addresses.len();
    let raw = tables.addresses.iter().flat_map(|raw| raw.to_be_bytes());
    match tables.form {
        Form::Fixed { .. } => [count as u8 + 1, 0, 0].into_iter().chain(raw).collect(),
        Form::SystemB => (count as u16)
            .to_be_bytes()
            .into_iter()
            .chain(raw)
            .collect(),
    }
}

fn association_table(tables: &Tables) -> Vec<u8> {
    let count = tables.associations.len() as u16;
    let pairs = tables.associations.iter().flat_map(|(a, o)| [*a, *o]);
    let numbers = [count].into_iter().chain(pairs);
    match tables.form {
        Form::Fixed { .. } => numbers.map(|number| number as u8).collect(),
        Form::SystemB => numbers.flat_map(u16::to_be_bytes).collect(),
    }
}

/// Whether the step reserves the memory of the application at this address. ETS
/// writes each part of the memory in the order of these steps.
fn loads((name, attributes): &(String, Vec<(String, String)>), address: u32) -> bool {
    let place = || {
        let start = u32::from(number(attributes, "Address")?);
        Some(start..start + u32::from(number(attributes, "Size")?))
    };
    name == "LdCtrlAbsSegment"
        && number(attributes, "LsmIdx") == Some(APPLICATION.into())
        && place().is_some_and(|place| place.contains(&address))
}

/// Address and size of both tables if the second one comes right after the first.
fn shared_tables(tables: &Tables) -> Option<[(u16, u16); 2]> {
    let Form::Fixed {
        shared_end: Some(end),
        ..
    } = tables.form
    else {
        return None;
    };
    let place = |start: u32, end: u32| {
        Some((
            u16::try_from(start).ok()?,
            u16::try_from(end.checked_sub(start)?).ok()?,
        ))
    };
    Some([
        place(tables.addresses_at, tables.associations_at)?,
        place(tables.associations_at, end)?,
    ])
}

/// The value of a step `LdCtrlTaskPtr`: pointers into the program.
fn task_pointers(step: &Attributes) -> Option<[u8; 10]> {
    let [i1, i2] = number(step, "InitPtr")?.to_be_bytes();
    let [s1, s2] = number(step, "SavePtr")?.to_be_bytes();
    let [p1, p2] = number(step, "SerialPtr")?.to_be_bytes();
    Some([LOAD_CONTROL, TASK_POINTERS, i1, i2, s1, s2, p1, p2, 0, 0])
}

/// The value of a step `LdCtrlTaskCtrl2`, which is about the objects too.
fn task_control_2(step: &Attributes) -> Option<[u8; 10]> {
    let [c1, c2] = number(step, "Callback")?.to_be_bytes();
    let [a1, a2] = number(step, "Address")?.to_be_bytes();
    let [s1, s2] = number(step, "Seg0")?.to_be_bytes();
    let [t1, t2] = number(step, "Seg1")?.to_be_bytes();
    Some([LOAD_CONTROL, TASK_CONTROL_2, c1, c2, a1, a2, s1, s2, t1, t2])
}

/// The value of a step `LdCtrlTaskCtrl1`, which is about the objects of the
/// application.
fn task_control_1(step: &Attributes) -> Option<[u8; 10]> {
    let [a1, a2] = number(step, "Address")?.to_be_bytes();
    let count = u8::try_from(number(step, "Count")?).ok()?;
    Some([LOAD_CONTROL, TASK_CONTROL_1, a1, a2, count, 0, 0, 0, 0, 0])
}

/// The device has the type of its hardware on its own, and ETS compares it with
/// a setting of the product. Other settings outside the memory are refused.
fn hardware_checks(image: &DeviceImage) -> Result<Vec<(u8, u8, Vec<u8>)>, Error> {
    let checks = image.properties.iter().map(|setting| {
        let value = setting.value.clone();
        let is_hardware = setting.place == Some((0, PID_HARDWARE_TYPE));
        value
            .filter(|_| is_hardware)
            .map(|value| (0, PID_HARDWARE_TYPE, value))
            .ok_or_else(|| Error::Unsupported("a setting that is not in the memory".to_owned()))
    });
    checks.collect()
}

fn load_event(device: &mut Device, machine: u8, event: u8, expected: u8) -> Result<(), Error> {
    let mut value = [0; 10];
    value[0] = event;
    load_control(device, machine, &value, expected)
}

fn load_control(
    device: &mut Device,
    machine: u8,
    value: &[u8; 10],
    expected: u8,
) -> Result<(), Error> {
    let state = device.write_property(machine, PID_LOAD_CONTROL, 1, value)?;
    if state != [expected] {
        return Err(Error::NotLoaded(state.first().copied().unwrap_or(0)));
    }
    Ok(())
}

fn set_verify_mode(device: &mut Device) -> Result<(), Error> {
    let control = device.read_property(0, PID_DEVICE_CONTROL, 1)?;
    let control = control.first().copied().unwrap_or(0);
    if control & VERIFY_MODE == 0 {
        device.write_property(0, PID_DEVICE_CONTROL, 1, &[control | VERIFY_MODE])?;
    }
    Ok(())
}

/// Whether a table in memory has the same associations, and the same first one
/// for each object. The order of the others does not matter to the device.
fn means_same(table: &[u8], tables: &Tables) -> bool {
    let associations = &tables.associations;
    let numbers: Vec<u16> = match tables.form {
        Form::Fixed { .. } => table.iter().map(|byte| (*byte).into()).collect(),
        Form::SystemB => table
            .as_chunks()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b))
            .collect(),
    };
    let Some((count, pairs)) = numbers.split_first() else {
        return false;
    };
    let Some(pairs) = pairs.get(..2 * usize::from(*count)) else {
        return false;
    };
    let found: Vec<(u16, u16)> = pairs.as_chunks().0.iter().map(|[a, o]| (*a, *o)).collect();
    // For 0x0021, only the position says what an object sends to.
    let has_positions = matches!(
        tables.form,
        Form::Fixed {
            associations_pointer: Some(_),
            ..
        }
    );
    let is_link = |(address, _): &(u16, u16)| !has_positions || *address != NO_ADDRESS;
    let sorted = |list: &[(u16, u16)]| {
        let mut list: Vec<_> = list.iter().copied().filter(is_link).collect();
        list.sort_unstable();
        list
    };
    let sends_to = |list: &[(u16, u16)], object: u16| {
        let entry = if has_positions {
            list.get(usize::from(object))
        } else {
            list.iter().find(|(_, o)| *o == object)
        };
        entry
            .filter(|entry| entry.1 == object && is_link(entry))
            .copied()
    };
    sorted(&found) == sorted(associations)
        && found
            .iter()
            .all(|(_, object)| sends_to(&found, *object) == sends_to(associations, *object))
}

/// The bytes that differ between two states of the same memory.
pub fn differences(before: &[Block], after: &[Block]) -> Vec<Change> {
    let pairs = before.iter().zip(after);
    pairs
        .flat_map(|(old, new)| {
            let bytes = old.data.iter().zip(&new.data).enumerate();
            bytes
                .filter(|(_, (before, after))| before != after)
                .map(|(offset, (before, after))| Change {
                    address: old.address + offset as u32,
                    before: *before,
                    after: *after,
                })
        })
        .collect()
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_zeros_after_the_hardware_type_are_padding() {
        let padded = [0, 0, 0, 0, 0x0A, 1, 0, 0];
        let found = &padded[..6];
        assert_eq!(without_padding(&padded, 0, 78, found), found);
        // Other content, another property or a short answer still differ.
        let longer = [0, 0, 0, 0, 0x0A, 1, 0, 2];
        assert_eq!(without_padding(&longer, 0, 78, found), longer);
        assert_eq!(without_padding(&padded, 0, 12, found), padded);
        assert_eq!(without_padding(&padded, 0, 78, &found[..5]), padded);
    }
}
