//! What differs between the system types whose products have fixed places for
//! their content.

use knx_ip::Device;

use crate::{
    APPLICATION, Block, DEFAULT_KEY, Error, LOAD_CONTROL, PID_LOAD_CONTROL, PID_MANUFACTURER,
    PID_MAX_APDU, PID_PROGRAM_VERSION, PID_SERIAL_NUMBER, bcu1, begin, load_control, parse_hex,
    same, set_verify_mode,
};

/// Load states of the objects 1 to 4 in the memory of 0x0701 and 0x0705.
const LOAD_STATES: u16 = 0xB6EA;
/// Where 0x0701 takes what the others get as a property of the object.
const MEMORY_CONTROL: u16 = 0x0104;
/// Where a program for 0x0021 names itself, and the hardware that it needs.
pub const PROGRAM: u32 = 0x0103;
pub const PROGRAM_PEI_TYPE: u32 = 0x0109;
/// ETS clears this property of 0x0021 before each download.
const PID_SERVICE_CONTROL: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// 0x0010 to 0x0013, bus coupling units 1.
    Bcu1 {
        system_type: u16,
        hardware: u8,
    },
    /// 0x0020, 0x0021 and 0x0025, bus coupling units 2.
    Bcu2(u16),
    System701,
    System705,
}

/// Whether a step is what [`Family::prepare`] does.
pub fn is_preparation((name, attributes): &(String, Vec<(String, String)>)) -> bool {
    let get = |name: &str| {
        let mut found = attributes.iter().filter(|(n, _)| n == name);
        found.next().map(|(_, value)| value.as_str())
    };
    let is_zero = |data: Vec<u8>| data.iter().all(|byte| *byte == 0);
    name == "LdCtrlWriteProp"
        && get("ObjIdx") == Some("0")
        && get("PropId") == Some("8")
        && get("InlineData").and_then(parse_hex).is_some_and(is_zero)
}

impl Family {
    pub fn of(system_type: u16) -> Option<Self> {
        match system_type {
            0x0020 | 0x0021 | 0x0025 => Some(Self::Bcu2(system_type)),
            0x0701 => Some(Self::System701),
            0x0705 => Some(Self::System705),
            _ => None,
        }
    }

    /// Downloads were only recorded with products that load with these steps.
    pub fn knows(self, step: &(String, Vec<(String, String)>)) -> bool {
        match step.0.as_str() {
            "LdCtrlConnect"
            | "LdCtrlCompareProp"
            | "LdCtrlUnload"
            | "LdCtrlLoad"
            | "LdCtrlAbsSegment"
            | "LdCtrlTaskSegment"
            | "LdCtrlTaskCtrl1"
            | "LdCtrlLoadCompleted"
            | "LdCtrlRestart"
            | "LdCtrlDisconnect" => true,
            "LdCtrlTaskPtr" | "LdCtrlTaskCtrl2" => self.is_bcu_2(),
            _ => self.is_bcu_2() && is_preparation(step),
        }
    }

    pub fn is_bcu_2(self) -> bool {
        matches!(self, Self::Bcu2(_))
    }

    /// What every connection starts with.
    pub fn begin(self, device: &mut Device) -> Result<(), Error> {
        match self {
            Self::Bcu1 { system_type, .. } => bcu1::check_type(device, system_type),
            Self::System705 => begin(device, 0x0705),
            Self::System701 => begin(device, 0x0701),
            Self::Bcu2(system_type) => {
                let descriptor = device.descriptor()?;
                // The newer version also runs what is made for the first one.
                if (system_type, descriptor) != (0x0020, 0x0021) {
                    same(
                        "the system type",
                        &system_type.to_be_bytes(),
                        &descriptor.to_be_bytes(),
                    )?;
                }
                // These devices take the usual 15 bytes, and may not have this.
                optional(device.read_property(0, PID_MAX_APDU, 1))?;
                device.authorize(DEFAULT_KEY)?;
                device.read_property(0, PID_SERIAL_NUMBER, 1)?;
                Ok(())
            }
        }
    }

    /// The old system types were only recorded with a simulated device, and ETS
    /// did not ask 0x0701 for its manufacturer. So it may be missing there, or
    /// name the developer of the application.
    pub fn check_hardware(
        self,
        device: &mut Device,
        manufacturer: u16,
        original: Option<u16>,
    ) -> Result<(), Error> {
        if let Self::Bcu1 { hardware, .. } = self {
            return bcu1::check_hardware(device, manufacturer, original, hardware);
        }
        let found = device.read_property(0, PID_MANUFACTURER, 1);
        let found = match self {
            Self::System701 => match optional(found)? {
                Some(found) => found,
                None => return Ok(()),
            },
            _ => found?,
        };
        if self != Self::System705 && original.is_some_and(|o| found == o.to_be_bytes()) {
            return Ok(());
        }
        same("the manufacturer", &manufacturer.to_be_bytes(), &found)
    }

    pub fn state(self, device: &mut Device, machine: u8) -> Result<u8, Error> {
        let is_in_memory = match self {
            Self::Bcu1 { .. } => return bcu1::state(device),
            Self::System701 => true,
            Self::System705 => machine >= APPLICATION,
            Self::Bcu2(_) => false,
        };
        let state = if is_in_memory {
            device.read_memory(LOAD_STATES + u16::from(machine) - 1, 1)?
        } else {
            device.read_property(machine, PID_LOAD_CONTROL, 1)?
        };
        Ok(state.first().copied().unwrap_or(0))
    }

    /// Manufacturer, number and version of the application in the device.
    pub fn application(self, device: &mut Device) -> Result<Vec<u8>, Error> {
        match self {
            Self::Bcu1 { .. } => bcu1::application(device),
            _ => Ok(device.read_property(APPLICATION, PID_PROGRAM_VERSION, 1)?),
        }
    }

    /// Comes before everything else that changes the device.
    pub fn prepare(self, device: &mut Device) -> Result<(), Error> {
        device.write_property(0, PID_SERVICE_CONTROL, 1, &[0, 0])?;
        Ok(())
    }

    pub fn event(
        self,
        device: &mut Device,
        machine: u8,
        event: u8,
        expected: u8,
    ) -> Result<(), Error> {
        let mut value = [0; 10];
        value[0] = event;
        self.control(device, machine, &value, expected)
    }

    pub fn control(
        self,
        device: &mut Device,
        machine: u8,
        value: &[u8; 10],
        expected: u8,
    ) -> Result<(), Error> {
        if self != Self::System701 {
            return load_control(device, machine, value, expected);
        }
        let [event, kind, rest @ ..] = value;
        debug_assert!(*event <= LOAD_CONTROL + 1);
        let head = [machine << 4 | event, *kind, 0];
        device.write_memory_unverified(MEMORY_CONTROL, &[&head[..], rest].concat())?;
        let state = self.state(device, machine)?;
        if state != expected {
            return Err(Error::NotLoaded(state));
        }
        Ok(())
    }

    /// Comes before the first [`Self::write`].
    pub fn start_verifying(self, device: &mut Device) -> Result<(), Error> {
        match self {
            // It reads everything back instead.
            Self::System701 => Ok(()),
            _ => set_verify_mode(device),
        }
    }

    pub fn write(self, device: &mut Device, block: &Block) -> Result<(), Error> {
        let short = u16::try_from(block.address);
        match (self, short) {
            (Self::System701, Ok(address)) => device.write_memory(address, &block.data)?,
            _ => device.write_long_memory_verified(block.address, &block.data)?,
        }
        Ok(())
    }
}

/// `None` if the device does not have the property.
pub fn optional(result: Result<Vec<u8>, knx_ip::Error>) -> Result<Option<Vec<u8>>, Error> {
    match result {
        Ok(found) => Ok(Some(found)),
        Err(knx_ip::Error::DeviceRefused(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
