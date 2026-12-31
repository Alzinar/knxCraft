use std::fmt;
use std::str::FromStr;

use crate::Error;

/// How a project writes its group addresses (`GroupAddressStyle` in ETS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupAddressStyle {
    /// `main/middle/sub`
    ThreeLevel,
    /// `main/sub`
    TwoLevel,
    /// One number
    Free,
}

impl GroupAddressStyle {
    /// As it is stored in a project.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ThreeLevel => "ThreeLevel",
            Self::TwoLevel => "TwoLevel",
            Self::Free => "Free",
        }
    }
}

impl FromStr for GroupAddressStyle {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        match text {
            "ThreeLevel" => Ok(Self::ThreeLevel),
            "TwoLevel" => Ok(Self::TwoLevel),
            "Free" => Ok(Self::Free),
            _ => Err(Error::InvalidStyle(text.to_owned())),
        }
    }
}

/// A group address from 1 to 65535. Address 0 is the broadcast address and
/// cannot be used as a group address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupAddress(u16);

impl GroupAddress {
    pub fn new(raw: u16) -> Result<Self, Error> {
        if raw == 0 {
            return Err(Error::InvalidAddress("0".to_owned()));
        }
        Ok(Self(raw))
    }

    pub fn raw(self) -> u16 {
        self.0
    }

    pub fn parse(text: &str, style: GroupAddressStyle) -> Result<Self, Error> {
        let invalid = || Error::InvalidAddress(text.to_owned());
        let part = |part: &str, max: u16| -> Result<u16, Error> {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            match part.parse::<u16>() {
                Ok(value) if value <= max => Ok(value),
                _ => Err(invalid()),
            }
        };
        let parts: Vec<&str> = text.split('/').collect();
        let raw = match (style, parts.as_slice()) {
            (GroupAddressStyle::ThreeLevel, [main, middle, sub]) => {
                part(main, 31)? << 11 | part(middle, 7)? << 8 | part(sub, 255)?
            }
            (GroupAddressStyle::TwoLevel, [main, sub]) => part(main, 31)? << 11 | part(sub, 2047)?,
            (GroupAddressStyle::Free, [address]) => part(address, u16::MAX)?,
            _ => return Err(invalid()),
        };
        Self::new(raw).map_err(|_| invalid())
    }

    pub fn format(self, style: GroupAddressStyle) -> String {
        let raw = self.0;
        match style {
            GroupAddressStyle::ThreeLevel => {
                format!("{}/{}/{}", raw >> 11, raw >> 8 & 7, raw & 255)
            }
            GroupAddressStyle::TwoLevel => format!("{}/{}", raw >> 11, raw & 2047),
            GroupAddressStyle::Free => raw.to_string(),
        }
    }
}

/// A datapoint type such as 1.001, stored by ETS as `DPST-1-1`, or a main type
/// without subtype, stored as `DPT-1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DatapointType {
    pub main: u16,
    pub sub: Option<u16>,
}

impl fmt::Display for DatapointType {
    /// Writes the form that ETS uses in its files.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.sub {
            Some(sub) => write!(f, "DPST-{}-{sub}", self.main),
            None => write!(f, "DPT-{}", self.main),
        }
    }
}

impl FromStr for DatapointType {
    type Err = Error;

    /// Accepts `DPST-1-1`, `DPT-1` and `1.001`.
    fn from_str(text: &str) -> Result<Self, Error> {
        let invalid = || Error::InvalidDatapointType(text.to_owned());
        let number = |part: &str| -> Result<u16, Error> {
            if !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            part.parse().map_err(|_| invalid())
        };
        let (main, sub) = if let Some(rest) = text.strip_prefix("DPST-") {
            let (main, sub) = rest.split_once('-').ok_or_else(invalid)?;
            (main, Some(sub))
        } else if let Some(main) = text.strip_prefix("DPT-") {
            (main, None)
        } else {
            let (main, sub) = text.split_once('.').ok_or_else(invalid)?;
            (main, Some(sub))
        };
        Ok(Self {
            main: number(main)?,
            sub: sub.map(number).transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GroupAddressStyle::*;

    #[test]
    fn matches_the_address_ets_sent() {
        // ETS 6.4.1 put 1/2/3 on the network as 0A 03 (tools/knxip-sim capture).
        assert_eq!(
            GroupAddress::parse("1/2/3", ThreeLevel).unwrap().raw(),
            0x0A03
        );
    }

    #[test]
    fn every_address_survives_all_styles() {
        for raw in 1..=u16::MAX {
            let address = GroupAddress::new(raw).unwrap();
            for style in [ThreeLevel, TwoLevel, Free] {
                assert_eq!(
                    GroupAddress::parse(&address.format(style), style).unwrap(),
                    address
                );
            }
        }
    }

    #[test]
    fn rejects_invalid_addresses() {
        for text in [
            "0/0/0", "32/0/0", "1/8/0", "1/0/256", "1/2", "+1/2/3", "", "1//3",
        ] {
            assert!(GroupAddress::parse(text, ThreeLevel).is_err(), "{text}");
        }
        assert!(GroupAddress::parse("1/2048", TwoLevel).is_err());
        assert!(GroupAddress::parse("65536", Free).is_err());
    }

    #[test]
    fn datapoint_types() {
        for (text, stored) in [
            ("1.001", "DPST-1-1"),
            ("DPST-9-1", "DPST-9-1"),
            ("DPT-5", "DPT-5"),
        ] {
            assert_eq!(text.parse::<DatapointType>().unwrap().to_string(), stored);
        }
        for text in ["", "1", "DPST-1", "x.1", "1.", "+1.1"] {
            assert!(text.parse::<DatapointType>().is_err(), "{text}");
        }
    }
}
