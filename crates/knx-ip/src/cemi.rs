//! Telegrams between the interface and the bus.

use std::time::Duration;

use crate::{format_address, hex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Sent,
    Received,
}

/// A recorded telegram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Telegram {
    /// Since the tunnel was opened.
    pub time: Duration,
    pub direction: Direction,
    /// The telegram in the cEMI format.
    pub cemi: Vec<u8>,
}

pub(crate) const REQUEST: u8 = 0x11;
pub(crate) const CONFIRMATION: u8 = 0x2E;
pub(crate) const INDICATION: u8 = 0x29;

/// The parts of a telegram that matter for a connection to a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Data {
    pub message: u8,
    pub source: u16,
    pub destination: u16,
    pub to_group: bool,
    /// The bus did not take the telegram. Only for confirmations.
    pub failed: bool,
    /// Transport and application layer, without the length.
    pub tpdu: Vec<u8>,
}

impl Data {
    pub fn parse(cemi: &[u8]) -> Option<Self> {
        let message = *cemi.first()?;
        if !matches!(message, REQUEST | CONFIRMATION | INDICATION) {
            return None;
        }
        let rest = cemi.get(2 + usize::from(*cemi.get(1)?)..)?;
        let [c1, c2, s1, s2, d1, d2, length, tpdu @ ..] = rest else {
            return None;
        };
        if tpdu.len() != usize::from(*length) + 1 {
            return None;
        }
        Some(Self {
            message,
            source: u16::from_be_bytes([*s1, *s2]),
            destination: u16::from_be_bytes([*d1, *d2]),
            to_group: c2 & 0x80 != 0,
            failed: message == CONFIRMATION && c1 & 1 != 0,
            tpdu: tpdu.to_vec(),
        })
    }
}

/// A telegram that somebody else has sent on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusTelegram {
    pub source: u16,
    /// A group address if `to_group`, where 0 means all devices, or else an
    /// individual address.
    pub destination: u16,
    pub to_group: bool,
    /// Transport and application layer, without the length.
    pub tpdu: Vec<u8>,
}

impl BusTelegram {
    /// `None` for confirmations of own telegrams, and for anything else that did
    /// not come from the bus.
    pub fn parse(cemi: &[u8]) -> Option<Self> {
        let data = Data::parse(cemi)?;
        (data.message == INDICATION).then_some(Self {
            source: data.source,
            destination: data.destination,
            to_group: data.to_group,
            tpdu: data.tpdu,
        })
    }
}

/// A telegram with system priority to one device. The interface fills in the
/// source address.
pub(crate) fn to_device(device: u16, tpdu: &[u8]) -> Vec<u8> {
    let length = tpdu.len() - 1;
    let control = if length > 15 { 0x30 } else { 0xB0 };
    let mut cemi = vec![REQUEST, 0, control, 0x60, 0, 0];
    cemi.extend(device.to_be_bytes());
    cemi.push(length as u8);
    cemi.extend(tpdu);
    cemi
}

/// A telegram with system priority to all devices.
pub(crate) fn to_all(tpdu: &[u8]) -> Vec<u8> {
    let mut cemi = vec![REQUEST, 0, 0xB0, 0xE0, 0, 0, 0, 0, tpdu.len() as u8 - 1];
    cemi.extend(tpdu);
    cemi
}

/// A telegram in words, for example `MemoryWrite 0x5000: 00 01`.
pub fn describe(cemi: &[u8]) -> String {
    let Some(data) = Data::parse(cemi) else {
        return hex(cemi);
    };
    let target = if data.to_group && data.destination == 0 {
        "all".to_owned()
    } else if data.to_group {
        format!(
            "{}/{}/{}",
            data.destination >> 11,
            data.destination >> 8 & 7,
            data.destination & 0xFF
        )
    } else {
        format_address(data.destination)
    };
    format!("{target} {}", describe_tpdu(&data.tpdu))
}

/// The service in words, with its data after a space.
pub fn describe_tpdu(tpdu: &[u8]) -> String {
    match tpdu {
        [0x80] => return "Connect".into(),
        [0x81] => return "Disconnect".into(),
        [control] if control & 0xC3 == 0xC2 => return format!("Ack {}", control >> 2 & 15),
        [control] if control & 0xC3 == 0xC3 => return format!("Nak {}", control >> 2 & 15),
        _ => {}
    }
    let [first, second, data @ ..] = tpdu else {
        return hex(tpdu);
    };
    let service = u16::from(first & 3) << 8 | u16::from(*second);
    let memory = |name: &str| match data {
        [high, low, bytes @ ..] => {
            let count = service & 0x3F;
            format!("{name} 0x{high:02X}{low:02X} ({count}) {}", hex(bytes))
        }
        _ => format!("{name} {}", hex(data)),
    };
    let user_memory = |name: &str| match data {
        [head, high, low, bytes @ ..] => format!(
            "{name} 0x{:X}{high:02X}{low:02X} ({}) {}",
            head >> 4,
            head & 15,
            hex(bytes)
        ),
        _ => format!("{name} {}", hex(data)),
    };
    // Two of these start with a return code instead of a number of bytes.
    let extended_memory = |name: &str| match data {
        [head, a, b, c, bytes @ ..] => {
            format!("{name} 0x{a:02X}{b:02X}{c:02X} ({head}) {}", hex(bytes))
        }
        _ => format!("{name} {}", hex(data)),
    };
    let property = |name: &str| match data {
        [object, id, count, start, bytes @ ..] => format!(
            "{name} object {object} property {id} start {} count {} {}",
            u16::from(count & 15) << 8 | u16::from(*start),
            count >> 4,
            hex(bytes)
        ),
        _ => format!("{name} {}", hex(data)),
    };
    let address = |data: &[u8]| match data {
        [high, low] => format_address(u16::from_be_bytes([*high, *low])),
        _ => hex(data),
    };
    let text = match service {
        0x000..=0x03F => "GroupRead".into(),
        0x040..=0x07F => format!("GroupResponse {}", hex(&tpdu[1..])),
        0x080..=0x0BF => format!("GroupWrite {}", hex(&tpdu[1..])),
        0x0C0 => format!("AddressWrite {}", address(data)),
        0x100 => "AddressRead".into(),
        0x140 => "AddressResponse".into(),
        0x1FB => extended_memory("ExtendedMemoryWrite"),
        0x1FC => extended_memory("ExtendedMemoryWriteResponse"),
        0x1FD => extended_memory("ExtendedMemoryRead"),
        0x1FE => extended_memory("ExtendedMemoryResponse"),
        0x200..=0x23F => memory("MemoryRead"),
        0x240..=0x27F => memory("MemoryResponse"),
        0x280..=0x2BF => memory("MemoryWrite"),
        0x2C0 => user_memory("UserMemoryRead"),
        0x2C1 => user_memory("UserMemoryResponse"),
        0x2C2 => user_memory("UserMemoryWrite"),
        0x300..=0x33F => "DescriptorRead".into(),
        0x340..=0x37F => format!("DescriptorResponse {}", hex(data)),
        0x380 => "Restart".into(),
        0x3D1 => "Authorize".into(),
        0x3D2 => format!("AuthorizeResponse {}", hex(data)),
        0x3D5 => property("PropertyRead"),
        0x3D6 => property("PropertyResponse"),
        0x3D7 => property("PropertyWrite"),
        0x3D8 => format!("PropertyDescriptionRead {}", hex(data)),
        0x3D9 => format!("PropertyDescriptionResponse {}", hex(data)),
        _ => format!("0x{service:03X} {}", hex(data)),
    };
    text.trim_end().to_owned()
}
