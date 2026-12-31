use std::time::SystemTime;

use chrono::{DateTime, Local};
use knx_ip::{BusTelegram, describe_tpdu};

/// What a telegram is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Service {
    /// Asks for the value of a group address.
    Read,
    /// Answers that.
    Response,
    Write,
    /// The content is encrypted with KNX Data Secure.
    Secure,
    /// Anything that is not for a group address.
    Other,
}

/// A telegram from the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Telegram {
    /// Counts from 1 for each recorder.
    pub number: u64,
    /// When this computer received it.
    pub time: SystemTime,
    pub content: BusTelegram,
}

impl Telegram {
    pub fn service(&self) -> Service {
        let [first, second, ..] = self.content.tpdu[..] else {
            return Service::Other;
        };
        match u16::from(first & 3) << 8 | u16::from(second) {
            0x3F1 => Service::Secure,
            _ if self.group().is_none() => Service::Other,
            0x000..=0x03F => Service::Read,
            0x040..=0x07F => Service::Response,
            0x080..=0x0BF => Service::Write,
            _ => Service::Other,
        }
    }

    /// The group address that it was sent to.
    pub fn group(&self) -> Option<u16> {
        let content = &self.content;
        (content.to_group && content.destination != 0).then_some(content.destination)
    }

    /// The value of a write or response. Values of up to 6 bits are in one byte,
    /// and then the second part is `true`.
    pub fn data(&self) -> Option<(Vec<u8>, bool)> {
        if !matches!(self.service(), Service::Write | Service::Response) {
            return None;
        }
        match &self.content.tpdu[..] {
            [_, small] => Some((vec![small & 0x3F], true)),
            [_, _, data @ ..] => Some((data.to_vec(), false)),
            _ => None,
        }
    }

    /// The content as it was sent, from the application layer on.
    pub fn raw(&self) -> String {
        let bytes: Vec<_> = match self.data() {
            Some((data, _)) => data,
            None => self.content.tpdu.clone(),
        };
        let bytes: Vec<_> = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
        bytes.join(" ")
    }

    /// Name of the service, and its data in words if it is not a group value.
    pub(crate) fn describe(&self) -> (String, String) {
        let name = match self.service() {
            Service::Read => "Read",
            Service::Response => "Response",
            Service::Write => "Write",
            Service::Secure => return ("Secure".to_owned(), format!("0x {}", self.raw())),
            Service::Other => {
                let text = describe_tpdu(&self.content.tpdu);
                let (name, data) = text.split_once(' ').unwrap_or((&text, ""));
                return (name.to_owned(), data.to_owned());
            }
        };
        (name.to_owned(), String::new())
    }

    /// Date and time in the time zone of this computer.
    pub fn local_time(&self) -> String {
        let time = DateTime::<Local>::from(self.time);
        time.format("%Y-%m-%d %H:%M:%S%.3f").to_string()
    }
}
