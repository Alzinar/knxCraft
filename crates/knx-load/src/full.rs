//! Loads everything into a device that has no application yet, as ETS does with
//! "Program (all)".

use std::thread;
use std::time::{Duration, Instant};

use knx_ip::{Access, Device, Tunnel};
use knx_project::{DeviceImage, Form, Segment, SegmentKind};

use crate::{
    ADDRESSES, APPLICATION, ASSOCIATIONS, ATTEMPTS, Area, Block, Error, Job, LOAD_COMPLETED,
    LOAD_STATES, LOADED, LOADING, RESTART_TIMEOUT, START_LOADING, Step, UNLOAD, UNLOADED,
    address_table, association_table, interface, load_control, load_event, number, reserve,
    set_verify_mode, system_b, task, task_control_1,
};

/// Kind of memory that keeps its content without power.
const PERMANENT: u16 = 3;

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
        if image.mask_version == interface::SYSTEM_TYPE {
            return Err(unsupported(
                "loading a new interface, because that also writes its settings for the network",
            ));
        }
        let job = Job::new(image)?;
        let tables = image.tables.clone().map_err(Error::Unsupported)?;
        let Form::Fixed {
            addresses_size,
            associations_size,
            ..
        } = tables.form
        else {
            return Err(unsupported("loading a new device of this system type"));
        };
        let mut steps = Vec::new();
        for (name, attributes) in &image.load_steps {
            let invalid = || unsupported(&format!("the load step {name}"));
            if matches!(
                name.as_str(),
                "LdCtrlConnect" | "LdCtrlCompareProp" | "LdCtrlRestart" | "LdCtrlDisconnect"
            ) {
                continue;
            }
            let machine = number(attributes, "LsmIdx").and_then(|n| u8::try_from(n).ok());
            let machine = machine
                .filter(|n| (ADDRESSES..=APPLICATION).contains(n))
                .ok_or_else(invalid)?;
            let event = |event, expected| Action::Event {
                machine,
                event,
                expected,
            };
            match name.as_str() {
                "LdCtrlUnload" => steps.push(event(UNLOAD, UNLOADED)),
                "LdCtrlLoad" => steps.push(event(START_LOADING, LOADING)),
                "LdCtrlLoadCompleted" => steps.push(event(LOAD_COMPLETED, LOADED)),
                "LdCtrlTaskSegment" => {
                    let value =
                        task(attributes, job.pei_type, job.application).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
                }
                "LdCtrlTaskCtrl1" => {
                    let value = task_control_1(attributes).ok_or_else(invalid)?;
                    steps.push(Action::Control { machine, value });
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
                    if start == tables.objects_at {
                        // Here ETS keeps the number of objects of the product.
                        let target = data.get_mut(1..tables.objects.len());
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
            let mut areas = steps.iter().filter_map(|step| match step {
                Action::Memory(area) => Some(area.block.address),
                _ => None,
            });
            areas.any(|address| address == start)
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
        let state = {
            let mut device = Device::connect(tunnel, self.job.address, Access::ReadOnly)?;
            match &self.job.system_b {
                Some(system_b) => system_b.application_state(&self.job, &mut device)?,
                None => {
                    self.job.identify_hardware(&mut device)?;
                    device.read_memory(LOAD_STATES[0], 1)?[0]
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
        let total = self.writes().iter().map(|block| block.data.len()).sum();
        let mut done = 0;
        report(Step::Writing { done, total });
        let mut device = Device::connect(tunnel, self.job.address, Access::ReadWrite)?;
        self.job.identify_hardware(&mut device)?;
        *started = true;
        let mut is_verifying = false;
        for step in &self.steps {
            match step {
                Action::Event {
                    machine,
                    event,
                    expected,
                } => load_event(&mut device, *machine, *event, *expected)?,
                Action::Control { machine, value } => {
                    load_control(&mut device, *machine, value, LOADING)?;
                }
                Action::Memory(area) => {
                    if !is_verifying {
                        set_verify_mode(&mut device)?;
                        is_verifying = true;
                    }
                    for block in area.writes() {
                        device.write_long_memory_verified(block.address, &block.data)?;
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
