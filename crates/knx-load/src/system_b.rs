//! Devices of system type 0x07B0 (System B). They decide where their content is
//! stored, so all addresses here count from the start of an object, see
//! [`knx_project::SegmentKind::start`].
//!
//! The order of the telegrams comes from a recording of ETS 6.4.1. It differs
//! from the other devices in what is loaded: ETS leaves out each table that stays
//! the same, and if it knows the content, also each byte. A new device gets
//! everything that the product defines. Between settings that change, ETS also
//! writes others again. That has no effect, so KnxCraft leaves it out.

use knx_ip::{Access, Device, Tunnel, USER_BLOCK, parse_address};
use knx_project::{DeviceImage, HiddenSetting, Segment, SegmentKind};

use crate::{
    ADDRESSES, ASSOCIATIONS, Area, Block, Error, Family, Job, LOAD_COMPLETED, LOAD_CONTROL, LOADED,
    LOADING, PID_LOAD_CONTROL, PID_MANUFACTURER, PID_PROGRAM_VERSION, START_LOADING, Step, UNLOAD,
    UNLOADED, begin, hardware_checks, load_control, load_event, parse_hex, same, set_verify_mode,
    without_padding,
};

pub const SYSTEM_TYPE: u16 = 0x07B0;
/// Objects of the device, which are also load state machines.
pub const OBJECTS: u8 = 3;
const APPLICATION: u8 = 4;
const SECOND_APPLICATION: u8 = 5;
/// In this order, ETS unloads, writes and completes them.
const MACHINES: [u8; 4] = [APPLICATION, OBJECTS, ASSOCIATIONS, ADDRESSES];
/// In this order, it reserves memory for them.
const RESERVING: [u8; 4] = [APPLICATION, OBJECTS, ADDRESSES, ASSOCIATIONS];

const PID_TABLE_REFERENCE: u8 = 7;
const PID_TABLE: u8 = 23;
const PID_MEMORY_CONTROL: u8 = 27;
/// Data type of associations with 2 bytes for each number.
const FOUR_BYTES: u8 = 0x14;
/// Kind of `LOAD_CONTROL` that reserves memory at a place of the device's choice.
const RELATIVE_SEGMENT: u8 = 0x0B;

type Attributes = [(String, String)];

#[derive(Debug, Clone)]
pub struct SystemB {
    /// Manufacturers that the device may name.
    manufacturers: Vec<u16>,
    /// What reserves the memory for the settings, and what does it for a new
    /// device, if that is known.
    reserve: [u8; 10],
    reserve_new: Option<[u8; 10]>,
    has_extended_memory: bool,
    /// Load everything, whatever the device has now.
    is_new: bool,
    /// What the product writes to the list of the parts of this memory.
    parts: Vec<(u8, Vec<u8>)>,
    /// Write all settings and tables, not only what the device has with another
    /// content.
    pub writes_all: bool,
}

/// What the device has now.
struct Found {
    /// Load states in the order of [`MACHINES`].
    states: [u8; 4],
}

impl Found {
    fn state(&self, machine: u8) -> u8 {
        let index = MACHINES.iter().position(|m| *m == machine);
        index.map_or(UNLOADED, |index| self.states[index])
    }
}

pub fn for_settings(image: &DeviceImage, other: &DeviceImage) -> Result<Job, Error> {
    let unsupported = |what: &str| Error::Unsupported(what.to_owned());
    if image.load_procedure_style != "MergedProcedure" {
        return Err(Error::Unsupported(format!(
            "load procedure {}",
            image.load_procedure_style
        )));
    }
    if let Some(problem) = image.problems.first() {
        return Err(Error::Unsupported(problem.clone()));
    }
    let address = parse_address(&image.address)
        .ok_or_else(|| Error::Unsupported(format!("address {}", image.address)))?;
    let mut checks = hardware_checks(image)?;
    let [segment] = &image.segments[..] else {
        return Err(unsupported("more than one part of memory"));
    };
    if segment.kind != SegmentKind::Relative(APPLICATION) {
        return Err(unsupported(&segment.id));
    }
    let same_segment = other.segments.first().filter(|s| s.id == segment.id);
    let same_segment = same_segment.unwrap_or(segment);
    let masks = segment.settings.iter().zip(&same_segment.settings);
    let is_covered = masks.map(|(a, b)| a | b != 0).collect();
    let areas = areas(segment, is_covered, &segment.settings);
    if areas.is_empty() {
        return Err(unsupported("no settings in memory"));
    }
    let steps = steps(image, segment.data.len())?;
    checks.extend(steps.checks);

    let [m1, m2] = image.manufacturer.to_be_bytes();
    let [n1, n2] = image.application_number.to_be_bytes();
    let manufacturers = [Some(image.manufacturer), image.original_manufacturer];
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
        system_b: Some(SystemB {
            manufacturers: manufacturers.into_iter().flatten().collect(),
            reserve: steps.reserve,
            reserve_new: steps.reserve_new,
            has_extended_memory: image.has_extended_memory,
            is_new: false,
            parts: steps.parts,
            writes_all: true,
        }),
        interface: None,
        coupler: None,
    })
}

/// Everything for a new device. The areas of the job are only what is worth
/// reading again afterwards.
pub fn for_new_device(image: &DeviceImage) -> Result<(Job, Vec<Area>), Error> {
    let mut job = Job::with_links(image, image, true)?;
    let system_b = job.system_b.as_mut();
    let reserve = system_b.and_then(|system_b| {
        system_b.is_new = true;
        system_b.reserve = system_b.reserve_new?;
        Some(())
    });
    let (Some(()), [segment]) = (reserve, &image.segments[..]) else {
        return Err(Error::Unsupported(
            "loading a new device with these load steps".to_owned(),
        ));
    };
    let masks = segment.defined.iter().zip(&segment.settings);
    let mut all: Vec<u8> = masks.map(|(a, b)| a | b).collect();
    // The device fills the memory. At both ends, ETS relies on that.
    if let Some([.., 1, fill, _, _]) = job.system_b.as_ref().map(|system_b| system_b.reserve) {
        let is_other = |(data, mask): (&u8, &u8)| *mask != 0 && *data != fill;
        let mut bytes = segment.data.iter().zip(&all);
        let start = bytes.clone().position(is_other).unwrap_or(all.len());
        let end = bytes.rposition(is_other).map_or(start, |last| last + 1);
        all[..start].fill(0);
        all[end..].fill(0);
    }
    let is_covered = all.iter().map(|mask| *mask != 0).collect();
    let tables = job.areas.iter().filter(|area| area.machine != APPLICATION);
    let tables = tables.cloned();
    let areas = tables.chain(areas(segment, is_covered, &all)).collect();
    Ok((job, areas))
}

/// Each run of covered bytes, with those of `mask` to be written. The memory
/// between them can be large.
pub fn areas(segment: &Segment, mut is_covered: Vec<bool>, mask: &[u8]) -> Vec<Area> {
    is_covered.resize(segment.data.len(), false);
    let mut found = Vec::new();
    let mut start = 0;
    while start < is_covered.len() {
        let length = is_covered[start..].iter().take_while(|is| **is).count();
        let end = start + length;
        if length > 0 {
            let block = Block {
                address: segment.kind.start() + start as u32,
                data: segment.data[start..end].to_vec(),
            };
            let is_written = mask[start..end].iter().map(|mask| *mask != 0);
            let inside = |setting: &&HiddenSetting| {
                (start..end).contains(&(setting.bit_offset / 8)) && setting.bits > 0
            };
            let hidden = segment.hidden_settings.iter().filter(inside);
            found.push(Area {
                hidden: segment.hidden[start..end].to_vec(),
                hidden_settings: hidden
                    .map(|setting| HiddenSetting {
                        bit_offset: setting.bit_offset - start * 8,
                        ..setting.clone()
                    })
                    .collect(),
                ..Area::new(APPLICATION, block, is_written.collect())
            });
        }
        start = end + 1;
    }
    found
}

/// What the product adds to the steps of the system type.
struct Steps {
    /// When only settings and links change, and for a new device.
    reserve: [u8; 10],
    reserve_new: Option<[u8; 10]>,
    parts: Vec<(u8, Vec<u8>)>,
    checks: Vec<(u8, u8, Vec<u8>)>,
}

/// `size` is that of the memory for the settings.
fn steps(image: &DeviceImage, size: usize) -> Result<Steps, Error> {
    let mut place = "";
    let mut reserve = None;
    let mut reserve_new = None;
    let mut parts = Vec::new();
    let mut checks = Vec::new();
    let mut is_written = false;
    for (name, attributes) in &image.load_steps {
        let get = |name: &str| text(attributes, name);
        let number = |name: &str| get(name).and_then(|v| v.parse::<u32>().ok());
        let byte = |name: &str| number(name).and_then(|n| u8::try_from(n).ok());
        // Without `AppliesTo`, it is for every kind of download.
        let applies = |kind: &str| {
            get("AppliesTo").is_none_or(|kinds| kinds.split(',').any(|k| k.trim() == kind))
        };
        let is_for_both = applies("full") && applies("par");
        let is_known = match (place, name.as_str()) {
            (_, "LoadProcedure") => {
                place = get("MergeId").unwrap_or("");
                true
            }
            ("1", "LdCtrlCompareProp") if is_for_both => {
                let check = || {
                    let value = parse_hex(get("InlineData")?)?;
                    Some((byte("ObjIdx")?, byte("PropId")?, value))
                };
                checks.extend(check());
                check().is_some()
            }
            ("2", "LdCtrlRelSegment") => {
                let mode = byte("Mode").filter(|mode| {
                    // Anything else would erase the application.
                    matches!((applies("par"), mode), (true, 0) | (false, 0 | 1))
                });
                let value = mode.zip(byte("Fill"));
                let value = value.map(|(mode, fill)| reserving(size, mode, fill));
                let is_right = byte("LsmIdx") == Some(APPLICATION)
                    && number("Size") == Some(size as u32)
                    && value.is_some();
                for (applies, reserve) in [
                    (applies("par"), &mut reserve),
                    (applies("full"), &mut reserve_new),
                ] {
                    if applies {
                        *reserve = value;
                    }
                }
                is_right
            }
            ("2", "LdCtrlWriteProp") => {
                let is_right = is_for_both
                    && byte("ObjIdx") == Some(APPLICATION)
                    && byte("PropId") == Some(PID_MEMORY_CONTROL)
                    && matches!(number("Count"), None | Some(1));
                let start = get("StartElement").map_or(Some(1), |_| byte("StartElement"));
                let part = start.zip(get("InlineData").and_then(parse_hex));
                // The property has 8 bytes, the product data may have more.
                let part = part.and_then(|(start, value)| {
                    let (value, rest) = value.split_at_checked(8)?;
                    rest.iter()
                        .all(|b| *b == 0)
                        .then(|| (start, value.to_vec()))
                });
                parts.extend(part.clone());
                is_right && part.is_some()
            }
            ("4", "LdCtrlWriteRelMem") => {
                is_written = is_for_both
                    && byte("ObjIdx") == Some(APPLICATION)
                    && number("Offset") == Some(0)
                    && number("Size") == Some(size as u32);
                is_written
            }
            // ETS keeps these values for itself.
            ("7", "LdCtrlLoadImageProp") => true,
            _ => false,
        };
        if !is_known {
            return Err(Error::Unsupported(format!("the load step {name}")));
        }
    }
    let reserve = reserve
        .filter(|_| is_written)
        .ok_or_else(|| Error::Unsupported("the memory for the settings".to_owned()))?;
    Ok(Steps {
        reserve,
        reserve_new,
        parts,
        checks,
    })
}

fn text<'a>(attributes: &'a Attributes, name: &str) -> Option<&'a str> {
    let found = attributes.iter().find(|(n, _)| n == name);
    found.map(|(_, value)| value.as_str())
}

/// The value that reserves so many bytes. The mode 0 keeps what is in them, and 1
/// fills them.
fn reserving(size: usize, mode: u8, fill: u8) -> [u8; 10] {
    let [a, b, c, d] = (size as u32).to_be_bytes();
    [LOAD_CONTROL, RELATIVE_SEGMENT, a, b, c, d, mode, fill, 0, 0]
}

fn uses(job: &Job, machine: u8) -> bool {
    job.areas.iter().any(|area| area.machine == machine)
}

/// Where the memory of an object is now.
fn pointer(device: &mut Device, machine: u8) -> Result<u32, Error> {
    let found = device.read_property(machine, PID_TABLE_REFERENCE, 1)?;
    let found = found.try_into().map(u32::from_be_bytes).ok();
    let found = found.filter(|pointer| *pointer != 0);
    found.ok_or_else(|| Error::Unsupported("the place of the content".to_owned()))
}

impl SystemB {
    /// Fails unless it is the right device with the application of the project.
    fn identify(&self, job: &Job, device: &mut Device) -> Result<Found, Error> {
        begin(device, SYSTEM_TYPE)?;
        if self.has_extended_memory {
            device.use_extended_memory();
        }
        if job.links.is_some() && device.property_type(ASSOCIATIONS, PID_TABLE)? != Some(FOUR_BYTES)
        {
            return Err(Error::Unsupported(
                "the form of the associations".to_owned(),
            ));
        }
        let mut states = [UNLOADED; 4];
        for (machine, state) in MACHINES.into_iter().zip(&mut states) {
            let found = device.read_property(machine, PID_LOAD_CONTROL, 1)?;
            *state = found.first().copied().unwrap_or(UNLOADED);
        }
        let found = Found { states };
        if found.state(APPLICATION) == LOADED && !self.is_new {
            let version = device.read_property(APPLICATION, PID_PROGRAM_VERSION, 1)?;
            same("the application", &job.application, &version)?;
        }
        if uses(job, APPLICATION) && !self.is_new {
            // ETS would load it again too, which was not recorded.
            let state = device.read_property(SECOND_APPLICATION, PID_LOAD_CONTROL, 1);
            if state.is_ok_and(|state| state == [LOADED]) {
                return Err(Error::Unsupported("a second application".to_owned()));
            }
        }
        let manufacturer = device.read_property(0, PID_MANUFACTURER, 1)?;
        let is_known = |known: &u16| manufacturer == known.to_be_bytes();
        if !self.manufacturers.iter().any(is_known) {
            let expected = job.manufacturer.to_be_bytes();
            same("the manufacturer", &expected, &manufacturer)?;
        }
        for (object, property, value) in &job.checks {
            let found = device.read_property(*object, *property, 1)?;
            let value = without_padding(value, *object, *property, &found);
            same("the hardware", value, &found)?;
        }
        Ok(found)
    }

    /// The load state of the application in a device with the right hardware.
    pub fn application_state(&self, job: &Job, device: &mut Device) -> Result<u8, Error> {
        Ok(self.identify(job, device)?.state(APPLICATION))
    }

    /// Everything in a new device, whatever it has now.
    pub fn write_new(
        &self,
        job: &Job,
        tunnel: &mut Tunnel,
        areas: &[Area],
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        let memory: Vec<_> = areas.iter().map(|area| area.block.clone()).collect();
        self.write(job, tunnel, areas, &memory, started, report)
    }

    /// Like for any other job, the device has to have its application now.
    pub fn read_new(&self, job: &Job, device: &mut Device) -> Result<Vec<Block>, Error> {
        let loaded = Self {
            is_new: false,
            ..self.clone()
        };
        loaded.read(job, device)
    }

    pub fn read(&self, job: &Job, device: &mut Device) -> Result<Vec<Block>, Error> {
        let found = self.identify(job, device)?;
        let mut states = found.states.into_iter();
        if let Some(state) = states.find(|state| *state != LOADED) {
            return Err(Error::NotLoaded(state));
        }
        read_areas(job, device, &found, &[])
    }

    /// Reads before writing. What is not loaded has no content now, so it counts
    /// as `expected`. Also returns whether a download was interrupted.
    pub fn read_again(
        &self,
        job: &Job,
        device: &mut Device,
        expected: &[Block],
        started: bool,
    ) -> Result<(Vec<Block>, bool), Error> {
        let found = self.identify(job, device)?;
        let state = found.state(APPLICATION);
        // Without its application, the device needs more than this job has.
        if state != LOADED && !(uses(job, APPLICATION) && (started || state == LOADING)) {
            return Err(Error::NotLoaded(state));
        }
        let is_interrupted = started || found.states.iter().any(|state| *state != LOADED);
        let memory = read_areas(job, device, &found, expected)?;
        Ok((memory, is_interrupted))
    }

    /// The machines that have to be loaded, with what is written to each.
    fn contents(&self, areas: &[Area], memory: &[Block], found: &Found) -> Vec<(u8, Vec<Block>)> {
        let own = |machine: u8| {
            let pairs = areas.iter().zip(memory);
            pairs.filter(move |(area, _)| area.machine == machine)
        };
        let is_known = |machine: u8| !self.writes_all && found.state(machine) == LOADED;
        let changes = |machine: u8| {
            !is_known(machine)
                || own(machine).any(|(area, now)| {
                    let mut bytes = area.block.data.iter().zip(&now.data).zip(&area.is_written);
                    bytes.any(|((new, now), is_written)| *is_written && new != now)
                })
        };
        let change_links = [OBJECTS, ASSOCIATIONS, ADDRESSES].into_iter().any(changes);
        let mut contents = Vec::new();
        for machine in MACHINES {
            let is_loaded = match machine {
                // With any change of the links, ETS loads both.
                ADDRESSES | ASSOCIATIONS => change_links,
                _ => changes(machine),
            };
            if own(machine).next().is_none() || !is_loaded {
                continue;
            }
            let mut blocks = Vec::new();
            for (area, now) in own(machine) {
                let mut area = area.clone();
                area.block.data.truncate(area.used);
                area.is_written.truncate(area.used);
                let bytes = area.block.data.iter().zip(&now.data);
                let mut differs = bytes.map(|(new, now)| new != now);
                if is_known(machine) && machine == APPLICATION {
                    for (is_written, differs) in area.is_written.iter_mut().zip(differs) {
                        *is_written &= differs;
                    }
                } else if is_known(machine) && machine == OBJECTS {
                    // This table always has the same size, so the rest stays.
                    let first = differs.clone().position(|differs| differs);
                    let last = differs.rposition(|differs| differs);
                    let range = first.unwrap_or(0)..last.map_or(0, |last| last + 1);
                    for (index, is_written) in area.is_written.iter_mut().enumerate() {
                        *is_written = range.contains(&index);
                    }
                }
                blocks.append(&mut match machine {
                    APPLICATION => area.writes_of(USER_BLOCK),
                    _ => area.writes(),
                });
            }
            contents.push((machine, blocks));
        }
        contents
    }

    /// The same for a device where everything is loaded.
    pub fn bytes_written(&self, job: &Job, memory: &[Block]) -> usize {
        let states = [LOADED; 4];
        let areas = job.areas.iter();
        let areas: Vec<_> = areas
            .map(|area| area.with_bits_of(memory, &area.kept))
            .collect();
        let contents = self.contents(&areas, memory, &Found { states });
        let blocks = contents.iter().flat_map(|(_, blocks)| blocks);
        blocks.map(|block| block.data.len()).sum()
    }

    /// The part that changes the device.
    pub fn write(
        &self,
        job: &Job,
        tunnel: &mut Tunnel,
        areas: &[Area],
        memory: &[Block],
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        let mut connection = Device::connect(tunnel, job.address, Access::ReadWrite)?;
        let device = &mut connection;
        let found = self.identify(job, device)?;
        let machines = self.contents(areas, memory, &found);
        let blocks = machines.iter().flat_map(|(_, blocks)| blocks);
        let total = blocks.map(|block| block.data.len()).sum();
        let mut done = 0;
        report(Step::Writing { done, total });

        let has = |machine: u8| machines.iter().any(|(m, _)| *m == machine);
        let before = match found.state(APPLICATION) {
            LOADED if has(APPLICATION) && !self.is_new => Some(pointer(device, APPLICATION)?),
            _ => None,
        };
        *started = true;
        if self.is_new {
            // Most devices do not use it, and some may refuse this.
            match load_event(device, SECOND_APPLICATION, UNLOAD, UNLOADED) {
                Ok(()) | Err(Error::Bus(knx_ip::Error::DeviceRefused(_))) => {}
                Err(error) => return Err(error),
            }
        }
        for (machine, _) in &machines {
            load_event(device, *machine, UNLOAD, UNLOADED)?;
        }
        for machine in RESERVING.into_iter().filter(|machine| has(*machine)) {
            load_event(device, machine, START_LOADING, LOADING)?;
            if machine == APPLICATION {
                load_control(device, machine, &self.reserve, LOADING)?;
                for (start, value) in &self.parts {
                    device.write_property_element(machine, PID_MEMORY_CONTROL, *start, value)?;
                }
                continue;
            }
            let own = areas.iter().filter(|area| area.machine == machine);
            let size = own.map(|area| area.used).sum();
            load_control(device, machine, &reserving(size, 0, 0), LOADING)?;
        }
        // The extended memory services always say whether they have worked.
        let mut is_verifying = self.has_extended_memory;
        for (machine, blocks) in &machines {
            let place = pointer(device, *machine)?;
            if *machine == APPLICATION && before.is_some_and(|before| before != place) {
                return Err(Error::Moved);
            }
            if !is_verifying {
                set_verify_mode(device)?;
                is_verifying = true;
            }
            for block in blocks {
                let start = place + (block.address & 0xFF_FFFF);
                device.write_long_memory_verified(start, &block.data)?;
                done += block.data.len();
                report(Step::Writing { done, total });
            }
        }
        if has(APPLICATION) {
            device.write_property(APPLICATION, PID_PROGRAM_VERSION, 1, &job.application)?;
        }
        for (machine, _) in &machines {
            load_event(device, *machine, LOAD_COMPLETED, LOADED)?;
        }
        connection.restart()?;
        Ok(())
    }
}

fn read_areas(
    job: &Job,
    device: &mut Device,
    found: &Found,
    expected: &[Block],
) -> Result<Vec<Block>, Error> {
    let mut places: Vec<(u8, u32)> = Vec::new();
    let mut memory = Vec::new();
    for area in &job.areas {
        let Block { address, data } = &area.block;
        if found.state(area.machine) != LOADED {
            let block = expected.iter().find(|block| block.address == *address);
            memory.push(block.ok_or(Error::MemoryChanged(*address))?.clone());
            continue;
        }
        let known = places.iter().find(|(machine, _)| *machine == area.machine);
        let place = match known {
            Some((_, place)) => *place,
            None => {
                let place = pointer(device, area.machine)?;
                places.push((area.machine, place));
                place
            }
        };
        let start = place + (address & 0xFF_FFFF);
        let data = if area.machine == APPLICATION {
            device.read_long_memory(start, data.len())?
        } else {
            read_table(device, area.machine, start, data.len())?
        };
        memory.push(Block {
            address: *address,
            data,
        });
    }
    Ok(memory)
}

/// The content of a table. After it is memory of something else, which counts as
/// zeros here.
fn read_table(
    device: &mut Device,
    machine: u8,
    start: u32,
    length: usize,
) -> Result<Vec<u8>, Error> {
    let mut data = device.read_long_memory(start, 2)?;
    let count = data.iter().fold(0, |n, byte| n << 8 | usize::from(*byte));
    let size = if machine == ASSOCIATIONS { 4 } else { 2 };
    let rest = (count * size).min(length - 2);
    data.extend(device.read_long_memory(start + 2, rest)?);
    data.resize(length, 0);
    Ok(data)
}
