//! Loads everything into a device that has no application yet, as ETS does with
//! "Program (all)".

use std::thread;
use std::time::{Duration, Instant};

use knx_ip::{Access, Device, Tunnel};
use knx_project::{DeviceImage, Form, Segment, SegmentKind, Tables};

use crate::{
    ADDRESSES, APPLICATION, ASSOCIATIONS, ATTEMPTS, Area, Block, Error, Family, Job,
    LOAD_COMPLETED, LOADED, LOADING, RESTART_TIMEOUT, START_LOADING, Step, UNLOAD, UNLOADED,
    address_table, association_table, bcu1, coupler, family, interface, number, reserve,
    shared_tables, system_b, task, task_control_1, task_control_2, task_pointers,
};

/// Kind of memory that keeps its content without power.
const PERMANENT: u16 = 3;
/// The machine for a second application, which these devices do not have.
const OTHER_PROGRAM: u8 = 5;

/// The complete content of one device.
#[derive(Debug, Clone)]
pub struct FullDownload {
    /// For the checks of the device. Its areas are not used.
    job: Job,
    steps: Vec<Action>,
    /// All memory instead of the steps, for System B.
    system_b: Option<Vec<Area>>,
}

#[derive(Debug, Clone)]
enum Action {
    Event {
        machine: u8,
        event: u8,
        expected: u8,
    },
    Control {
        machine: u8,
        value: [u8; 10],
    },
    Memory(Area),
}

/// What the product has after the most entries of its two tables for the links.
/// ETS loads that with the second table, which ends at `end` in the device.
fn after_tables(image: &DeviceImage, tables: &Tables, end: u32) -> Vec<Area> {
    let Form::Fixed {
        addresses_size,
        associations_size,
        shared_end: Some(tables_end),
        ..
    } = tables.form
    else {
        return Vec::new();
    };
    let areas = image.segments.iter().filter_map(|segment| {
        let start = segment.kind.start();
        let size = match start {
            _ if start == tables.addresses_at => addresses_size,
            _ if (tables.addresses_at..tables_end).contains(&start) => associations_size,
            _ => return None,
        };
        let size = size.max(end.saturating_sub(start) as usize);
        let is_written: Vec<_> = segment
            .defined
            .get(size..)?
            .iter()
            .map(|m| *m != 0)
            .collect();
        let block = Block {
            address: start + size as u32,
            data: segment.data.get(size..)?.to_vec(),
        };
        let has_data = is_written.contains(&true);
        has_data.then(|| Area::new(ASSOCIATIONS, block, is_written))
    });
    areas.collect()
}

impl FullDownload {
    pub fn new(image: &DeviceImage) -> Result<Self, Error> {
        let unsupported = |what: &str| Error::Unsupported(what.to_owned());
        if image.mask_version == system_b::SYSTEM_TYPE {
            let (job, areas) = system_b::for_new_device(image)?;
            return Ok(Self {
                job,
                steps: Vec::new(),
                system_b: Some(areas),
            });
        }
        if interface::is_interface(image) {
            return Err(unsupported(
                "loading a new interface, because that also writes its settings for the network",
            ));
        }
        let job = Job::new(image)?;
        if job.coupler.is_some() {
            let job = Job::with_links(image, image, true)?;
            let steps = job.areas.iter().cloned().map(Action::Memory);
            return Ok(Self {
                steps: steps.collect(),
                job,
                system_b: None,
            });
        }
        if job.is_bcu_1() {
            let area = bcu1::for_new_device(image, &job)?;
            return Ok(Self {
                job,
                steps: vec![Action::Memory(area)],
                system_b: None,
            });
        }
        let tables = image.tables.clone().map_err(Error::Unsupported)?;
        let Form::Fixed {
            addresses_size,
            associations_size,
            associations_pointer,
            ..
        } = tables.form
        else {
            return Err(unsupported("loading a new device of this system type"));
        };
        let shared = shared_tables(&tables);
        let mut steps = Vec::new();
        let mut is_complete = false;
        for step in &image.load_steps {
            let (name, attributes) = step;
            let invalid = || unsupported(&format!("the load step {name}"));
            if matches!(
                name.as_str(),
                "LdCtrlConnect" | "LdCtrlCompareProp" | "LdCtrlRestart" | "LdCtrlDisconnect"
            ) || family::is_preparation(step)
            {
                continue;
            }
            let machine = number(attributes, "LsmIdx").and_then(|n| u8::try_from(n).ok());
            // ETS ignores what comes for another machine after the application.
            if is_complete && job.family != Family::System705 && machine == Some(OTHER_PROGRAM) {
                continue;
            }
            let machine = machine
                .filter(|n| (ADDRESSES..=APPLICATION).contains(n))
                .ok_or_else(invalid)?;
            // Value to reserve the memory of a table, and the one of its task.
            let shared = match (shared, machine) {
                (Some([place, _]), ADDRESSES) | (Some([_, place]), ASSOCIATIONS) => {
                    let controls = job.shared_controls(image, machine, place);
                    let (_, reserve, task) = controls.ok_or_else(invalid)?;
                    Some((reserve, task))
                }
                _ => None,
            };
            let event = |event, expected| Action::Event {
                machine,
                event,
                expected,
            };
            match name.as_str() {
                "LdCtrlUnload" => steps.push(event(UNLOAD, UNLOADED)),
                "LdCtrlLoad" => steps.push(event(START_LOADING, LOADING)),
                "LdCtrlLoadCompleted" => {
                    is_complete |= machine == APPLICATION;
                    steps.push(event(LOAD_COMPLETED, LOADED));
                }
                "LdCtrlTaskSegment" if let Some((_, value)) = shared => {
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlTaskPtr" if job.family.is_bcu_2() => {
                    let value = task_pointers(attributes).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlTaskCtrl2" if job.family.is_bcu_2() => {
                    let value = task_control_2(attributes).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlTaskSegment" => {
                    let value =
                        task(attributes, job.pei_type, job.application).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlTaskCtrl1" => {
                    let value = task_control_1(attributes).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlAbsSegment" if let Some((value, _)) = shared => {
                    steps.push(Action::Control { machine, value });
                    let (address, data) = match machine {
                        ADDRESSES => (tables.addresses_at, address_table(&tables)),
                        _ => (tables.associations_at, association_table(&tables)),
                    };
                    let mut is_written = vec![true; data.len()];
                    if machine == ADDRESSES {
                        // The address of the device itself.
                        is_written[1..3].fill(false);
                    }
                    let end = address + data.len() as u32;
                    let block = Block { address, data };
                    steps.push(Action::Memory(Area::new(machine, block, is_written)));
                    if machine == ASSOCIATIONS {
                        let rest = after_tables(image, &tables, end);
                        steps.extend(rest.into_iter().map(Action::Memory));
                    }
                }
                "LdCtrlAbsSegment" => {
                    let value = reserve(attributes).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                    if number(attributes, "MemType") != Some(PERMANENT) {
                        continue;
                    }
                    let start = number(attributes, "Address").ok_or_else(invalid)?;
                    let start = u32::from(start);
                    let size = number(attributes, "Size").ok_or_else(invalid)?;
                    let segment = image.segments.iter().find(|segment| {
                        segment.kind == SegmentKind::Absolute(start)
                            && segment.data.len() == usize::from(size)
                    });
                    let mut rest = usize::from(size);
                    let mut data = match (machine, start) {
                        (ADDRESSES, start) if start == tables.addresses_at => {
                            rest = addresses_size;
                            address_table(&tables)
                        }
                        (ASSOCIATIONS, start) if start == tables.associations_at => {
                            rest = associations_size;
                            association_table(&tables)
                        }
                        (APPLICATION, _) => segment.ok_or_else(invalid)?.data.clone(),
                        _ => return Err(invalid()),
                    };
                    if data.len() > size.into() {
                        return Err(invalid());
                    }
                    let end = start + u32::from(size);
                    if (start..end).contains(&tables.objects_at) {
                        // Here ETS keeps the number of objects of the product.
                        let offset = (tables.objects_at - start) as usize;
                        let target = data.get_mut(offset + 1..offset + tables.objects.len());
                        let target = target.filter(|_| machine == APPLICATION);
                        target
                            .ok_or_else(invalid)?
                            .copy_from_slice(&tables.objects[1..]);
                    }
                    let mut is_written = vec![true; data.len()];
                    if let (APPLICATION, Some(segment)) = (machine, segment) {
                        // Without data of the product, only the settings count.
                        let masks = segment.defined.iter().zip(&segment.settings);
                        is_written = masks.map(|(a, b)| a | b != 0).collect();
                    }
                    if let Some(place) = associations_pointer
                        && machine == APPLICATION
                    {
                        let head = job.program_head(place, tables.associations_at as u8);
                        for (address, byte) in head {
                            if (start..end).contains(&address) {
                                data[(address - start) as usize] = byte;
                                is_written[(address - start) as usize] = true;
                            }
                        }
                    }
                    if machine == ADDRESSES {
                        // The address of the device itself.
                        is_written[1..3].fill(false);
                    }
                    let has_data = |segment: &&Segment| segment.defined.iter().any(|m| *m != 0);
                    let rest = segment
                        .filter(has_data)
                        .and_then(|segment| segment.data.get(rest..));
                    if let Some(rest) = rest.filter(|rest| !rest.is_empty()) {
                        // ETS leaves out the unused part of a table, but it
                        // loads what the product has after the table.
                        data.resize(usize::from(size), 0);
                        is_written.resize(usize::from(size), false);
                        let start = data.len() - rest.len();
                        data[start..].copy_from_slice(rest);
                        is_written[start..].fill(true);
                    }
                    let block = Block {
                        address: start,
                        data,
                    };
                    steps.push(Action::Memory(Area::new(machine, block, is_written)));
                }
                _ => return Err(invalid()),
            }
        }
        // Each table and the settings have to be there.
        let is_loaded = |start: u32| {
            steps.iter().any(|step| match step {
                Action::Memory(Area { block, .. }) => {
                    let end = block.address + block.data.len() as u32;
                    (block.address..end).contains(&start)
                }
                _ => false,
            })
        };
        let tables = [
            tables.addresses_at,
            tables.associations_at,
            tables.objects_at,
        ];
        let settings = job.areas.iter().map(|area| area.block.address);
        if !tables.into_iter().chain(settings).all(is_loaded) {
            return Err(unsupported("a part that the product does not load"));
        }
        Ok(Self {
            job,
            steps,
            system_b: None,
        })
    }

    /// All memory that is written, in the order of the telegrams.
    pub fn writes(&self) -> Vec<Block> {
        let areas = self.steps.iter().filter_map(|step| match step {
            Action::Memory(area) => Some(area),
            _ => None,
        });
        let areas = areas.chain(self.system_b.iter().flatten());
        areas.flat_map(Area::writes).collect()
    }

    /// Checks that the device is the right one, and that it has no application
    /// or exactly this content. Nothing in the device can change.
    pub fn check(&self, tunnel: &mut Tunnel) -> Result<(), Error> {
        let state = if let Some(coupler) = &self.job.coupler {
            coupler.state(&self.job, tunnel)?
        } else {
            let mut device = Device::connect(tunnel, self.job.address, Access::ReadOnly)?;
            match &self.job.system_b {
                Some(system_b) => system_b.application_state(&self.job, &mut device)?,
                None => {
                    self.job.identify_hardware(&mut device)?;
                    self.job.family.state(&mut device, APPLICATION)?
                }
            }
        };
        if state != LOADED {
            return Ok(());
        }
        // A download that was interrupted before the restart is complete.
        self.verify(tunnel).map_err(|error| match error {
            Error::NotStored(_) | Error::WrongDevice { .. } => Error::AlreadyLoaded,
            error => error,
        })
    }

    /// Loads the device, restarts it and reads everything again.
    ///
    /// After [`Error::Incomplete`] and [`Error::NotChecked`], call it again.
    pub fn program(&self, tunnel: &mut Tunnel) -> Result<(), Error> {
        self.program_with(tunnel, &mut false, &mut |_| ())
    }

    /// Like [`Self::program`], and tells `report` about every step. Sets
    /// `started` as soon as the device may have changed.
    pub fn program_with(
        &self,
        tunnel: &mut Tunnel,
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        report(Step::Checking);
        self.check(tunnel)?;
        let mut attempt = 1;
        loop {
            match self.write(tunnel, started, report) {
                Ok(()) => break,
                Err(Error::Bus(_)) if attempt < ATTEMPTS && tunnel.is_alive() => attempt += 1,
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
            match self.verify(tunnel) {
                // The device may still be starting.
                Err(Error::Bus(_) | Error::NotLoaded(_))
                    if Instant::now() < end && tunnel.is_alive() => {}
                Ok(()) => {
                    report(Step::Checked);
                    return Ok(());
                }
                Err(error) => return Err(Error::NotChecked(error.into())),
            }
        }
    }

    fn write(
        &self,
        tunnel: &mut Tunnel,
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        if let (Some(system_b), Some(areas)) = (&self.job.system_b, &self.system_b) {
            return system_b.write_new(&self.job, tunnel, areas, started, report);
        }
        if let Some(coupler) = &self.job.coupler {
            let (job, kind) = (&self.job, coupler::Kind::New);
            return coupler.write(job, &job.areas, tunnel, kind, started, report);
        }
        let total = self.writes().iter().map(|block| block.data.len()).sum();
        let mut done = 0;
        report(Step::Writing { done, total });
        let mut device = Device::connect(tunnel, self.job.address, Access::ReadWrite)?;
        self.job.identify_hardware(&mut device)?;
        *started = true;
        let family = self.job.family;
        if self.job.is_bcu_1() {
            return bcu1::write(device, self.writes(), report);
        }
        if self.job.is_prepared {
            family.prepare(&mut device)?;
        }
        let mut is_verifying = false;
        for step in &self.steps {
            match step {
                Action::Event {
                    machine,
                    event,
                    expected,
                } => family.event(&mut device, *machine, *event, *expected)?,
                Action::Control { machine, value } => {
                    family.control(&mut device, *machine, value, LOADING)?;
                }
                Action::Memory(area) => {
                    if !is_verifying {
                        family.start_verifying(&mut device)?;
                        is_verifying = true;
                    }
                    for block in area.writes() {
                        family.write(&mut device, &block)?;
                        done += block.data.len();
                        report(Step::Writing { done, total });
                    }
                }
            }
        }
        device.restart()?;
        Ok(())
    }

    fn verify(&self, tunnel: &mut Tunnel) -> Result<(), Error> {
        if let Some(coupler) = &self.job.coupler {
            return coupler.verify(&self.job, tunnel);
        }
        let mut device = Device::connect(tunnel, self.job.address, Access::ReadOnly)?;
        if let Some(system_b) = &self.job.system_b {
            // The device has answered each write with what it has stored. So only
            // the settings and links are read again after the restart.
            let memory = system_b.read_new(&self.job, &mut device)?;
            return match self.job.changes(&memory).first() {
                Some(change) => Err(Error::NotStored(change.address)),
                None => Ok(()),
            };
        }
        let state = self.job.identify(&mut device)?;
        if state != LOADED {
            return Err(Error::NotLoaded(state));
        }
        for block in self.writes() {
            let found = device.read_long_memory(block.address, block.data.len())?;
            let differs = found.iter().zip(&block.data).position(|(a, b)| a != b);
            if let Some(offset) = differs {
                return Err(Error::NotStored(block.address + offset as u32));
            }
        }
        Ok(())
    }
}
