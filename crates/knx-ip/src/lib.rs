//! Talks to KNX devices through a KNXnet/IP interface.
//!
//! [`Tunnel`] is the connection to the interface, over UDP or over TCP with KNX
//! IP Secure. [`Device`] is a connection to one device on the bus through it.
//! Every telegram is recorded, so that it can be compared with those of ETS.

mod cemi;
mod device;
mod discovery;
mod interface;
mod network;
mod secure;
mod tunnel;
mod wait;

use std::fmt;

pub use cemi::{BusTelegram, Direction, Telegram, describe, describe_tpdu};
pub use device::{Access, Device, USER_BLOCK};
pub use discovery::{FoundInterface, search, search_at};
pub use interface::{Interface, PORT};
pub use network::{NO_ADDRESS, assign_address, check_new_device, in_programming_mode, is_used};
pub use secure::{Identity, SecureUser, crypto};
pub use tunnel::Tunnel;
pub use wait::read_until;

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Io(std::io::Error),
    /// No answer in time to what the text names.
    Timeout(&'static str),
    /// The interface refused the connection with this status code.
    Refused(u8),
    /// The interface does not know the device authentication code.
    NotAuthentic,
    /// User ID or password is wrong.
    WrongCredentials,
    /// The interface closed the connection.
    Closed,
    /// An answer that breaks the protocol.
    Protocol(String),
    /// The device ended the connection.
    DeviceDisconnected,
    /// The device refused the access or does not have the resource.
    DeviceRefused(String),
    /// A write was asked for on a connection that may only read.
    ReadOnly,
    /// Another device has this individual address already.
    AddressInUse(u16),
    /// More than one device is in programming mode.
    SeveralDevices(usize),
    /// The device in programming mode has this address already.
    NotNew(u16),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "network error: {error}"),
            Self::Timeout(what) => write!(f, "no answer in time: {what}"),
            Self::Refused(status) => {
                write!(f, "the interface refused the connection (0x{status:02X})")
            }
            Self::NotAuthentic => write!(f, "the interface did not prove its identity"),
            Self::WrongCredentials => write!(f, "the interface refused user or password"),
            Self::Closed => write!(f, "the interface closed the connection"),
            Self::Protocol(message) => write!(f, "unexpected answer: {message}"),
            Self::DeviceDisconnected => write!(f, "the device ended the connection"),
            Self::DeviceRefused(what) => write!(f, "the device refused: {what}"),
            Self::ReadOnly => write!(f, "this connection may only read"),
            Self::AddressInUse(address) => write!(
                f,
                "another device has the address {} already",
                format_address(*address)
            ),
            Self::SeveralDevices(count) => write!(
                f,
                "{count} devices are in programming mode, but only one may be"
            ),
            Self::NotNew(address) => write!(
                f,
                "the device in programming mode has the address {} already, so it is not a new one",
                format_address(*address)
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Parses an individual address such as `1.1.5`.
pub fn parse_address(text: &str) -> Option<u16> {
    let parts: Vec<u16> = text
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [area @ 0..=15, line @ 0..=15, device @ 0..=255] => Some(area << 12 | line << 8 | device),
        _ => None,
    }
}

pub fn format_address(address: u16) -> String {
    format!("{}.{}.{}", address >> 12, address >> 8 & 15, address & 0xFF)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let parts: Vec<_> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    parts.join(" ")
}
