//! KNXnet/IP interfaces of system type 0x0012, like the MDT SCN-IP000.03. Their
//! settings are in the memory at fixed places, and they have no group objects.
//!
//! The order of the telegrams comes from a recording of ETS 6.4.1 where one
//! setting has changed. A download of the whole application also writes the
//! addresses and the name for the network, which is not supported.

use knx_ip::{Access, Device, Tunnel, format_address, parse_address};
use knx_project::{DeviceImage, SegmentKind};

use crate::system_b::areas;
use crate::{Area, Block, Error, Family, Job, PID_SERIAL_NUMBER, Step, same};

pub const SYSTEM_TYPE: u16 = 0x0012;
/// The memory that the application is loaded to.
pub const START: u32 = 0x0100;
pub const SIZE: usize = 0x0100;
/// Manufacturer, number and version of the application.
const APPLICATION: u32 = 0x0104;
pub const HARDWARE: u32 = 0x010C;
/// Errors of the application as cleared bits. With 0, it does not run.
pub const RUN_ERROR: u32 = 0x010D;
/// Number of the group addresses, with that of the device itself. With 1, the
/// device does not listen to any group.
pub const ADDRESS_COUNT: u32 = 0x0116;
/// ETS clears these places at the end of each download.
pub const CLEARED: [u32; 2] = [0x00CE, 0x00D7];

#[derive(Debug, Clone)]
pub struct Interface {
    application: [u8; 4],
    hardware: u8,
}

/// Other devices of this system type are bus coupling units.
pub fn is_interface(image: &DeviceImage) -> bool {
    image.mask_version == SYSTEM_TYPE
        && image.has_extended_memory
        && image.max_group_addresses == Some(0)
}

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
    let same_segment = other.segments.first().filter(|s| s.id == segment.id);
    let same_segment = same_segment.unwrap_or(segment);
    let masks = segment.settings.iter().zip(&same_segment.settings);
    let is_covered = masks.map(|(a, b)| a | b != 0).collect();
    let areas = areas(segment, is_covered, &segment.settings);
    if areas.is_empty() {
        return unsupported("no settings in memory");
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
        checks: Vec::new(),
        areas,
        links: None,
        system_b: None,
        interface: Some(Interface {
            application: [m2, n1, n2, image.application_version],
            hardware: segment.data[(HARDWARE - START) as usize],
        }),
        coupler: None,
    })
}

impl Interface {
    /// Connects to the right device. It must not be the interface that KnxCraft
    /// uses: nobody knows whether that keeps its tunnels while it is loaded, and
    /// half of a download could cut off the access to the bus.
    fn connect<'t>(
        &self,
        job: &Job,
        tunnel: &'t mut Tunnel,
        access: Access,
    ) -> Result<Device<'t>, Error> {
        if tunnel.interface_address()? == job.address {
            return Err(Error::Unsupported(format!(
                "{} is the interface that KnxCraft uses, so another one is needed",
                format_address(job.address)
            )));
        }
        let mut device = Device::connect(tunnel, job.address, access)?;
        let descriptor = device.descriptor()?.to_be_bytes();
        same("the system type", &SYSTEM_TYPE.to_be_bytes(), &descriptor)?;
        device.read_property(0, PID_SERIAL_NUMBER, 1)?;
        let application = device.read_long_memory(APPLICATION, 4)?;
        if application[1..] == [0; 3] {
            return Err(Error::NotLoaded(0));
        }
        same("the application", &self.application, &application)?;
        let hardware = device.read_long_memory(HARDWARE, 1)?;
        same("the hardware", &[self.hardware], &hardware)?;
        Ok(device)
    }

    pub fn read(&self, job: &Job, tunnel: &mut Tunnel) -> Result<Vec<Block>, Error> {
        let mut device = self.connect(job, tunnel, Access::ReadOnly)?;
        job.read_memory(&mut device)
    }

    /// The part that changes the device.
    pub fn write(
        &self,
        job: &Job,
        tunnel: &mut Tunnel,
        areas: &[Area],
        started: &mut bool,
        report: &mut dyn FnMut(Step),
    ) -> Result<(), Error> {
        let blocks: Vec<_> = areas.iter().flat_map(Area::writes).collect();
        let total = blocks.iter().map(|block| block.data.len()).sum();
        let mut done = 0;
        report(Step::Writing { done, total });
        let mut device = self.connect(job, tunnel, Access::ReadWrite)?;
        let count = device.read_long_memory(ADDRESS_COUNT, 1)?;
        // These services always say whether they have worked.
        device.use_extended_memory();
        *started = true;
        device.write_long_memory_verified(RUN_ERROR, &[0])?;
        device.write_long_memory_verified(ADDRESS_COUNT, &[1])?;
        for block in blocks {
            device.write_long_memory_verified(block.address, &block.data)?;
            done += block.data.len();
            report(Step::Writing { done, total });
        }
        for place in CLEARED {
            device.write_long_memory_verified(place, &[0; 9])?;
        }
        device.write_long_memory_verified(ADDRESS_COUNT, &count)?;
        device.write_long_memory_verified(RUN_ERROR, &[0xFF])?;
        device.restart()?;
        Ok(())
    }
}
