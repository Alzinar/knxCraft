//! How the value of a setting is checked and written to device memory.

use std::net::Ipv4Addr;

use crate::program::{ValueKind, same_value};
use crate::xml::Element;

/// The type of a setting, from the `ParameterType` of the product data.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ValueType {
    /// `bits` wide, with the lowest and highest value.
    Integer {
        bits: usize,
        signed: bool,
        min: i64,
        max: i64,
    },
    /// Each choice is stored as a number.
    Choice {
        bits: usize,
        values: Vec<i64>,
    },
    /// Two bytes in the form of datapoint type 9, with the limits.
    Float16 {
        min: f64,
        max: f64,
    },
    /// IEEE 754 with 32 or 64 bits.
    Float {
        bits: usize,
        min: f64,
        max: f64,
    },
    Text {
        bits: usize,
    },
    /// An IPv4 address, or the mask of a subnet.
    IpAddress {
        is_mask: bool,
    },
    /// A label or picture without a value.
    None,
    /// A type whose stored form has not been checked against ETS.
    Unknown {
        name: String,
        bits: usize,
    },
}

impl ValueType {
    pub fn read(parameter_type: &Element) -> Self {
        let Some(element) = parameter_type.elements().next() else {
            return Self::Unknown {
                name: String::new(),
                bits: 0,
            };
        };
        let bits = element.attribute("SizeInBit").and_then(|b| b.parse().ok());
        let unknown = || Self::Unknown {
            name: element.name.clone(),
            bits: bits.unwrap_or(0),
        };
        let limit = |name| -> Option<f64> { element.attribute(name)?.parse().ok() };
        let (min, max) = (limit("minInclusive"), limit("maxInclusive"));
        match element.name.as_str() {
            "TypeNone" | "TypePicture" => Self::None,
            // Times are stored in their unit. The packed ones are different.
            "TypeNumber" | "TypeTime" => {
                let packed = element
                    .attribute("Unit")
                    .is_some_and(|unit| unit.starts_with("Packed"));
                let (Some(bits @ 1..=32), false) = (bits, packed) else {
                    return unknown();
                };
                let signed = element.attribute("Type") == Some("signedInt");
                let (lowest, highest) = if signed {
                    (-(1_i64 << (bits - 1)), (1_i64 << (bits - 1)) - 1)
                } else {
                    (0, (1_i64 << bits) - 1)
                };
                Self::Integer {
                    bits,
                    signed,
                    min: min.map_or(lowest, |v| (v as i64).max(lowest)),
                    max: max.map_or(highest, |v| (v as i64).min(highest)),
                }
            }
            "TypeRestriction" if element.attribute("Base") == Some("Value") => {
                let values: Option<Vec<i64>> = element
                    .elements()
                    .filter(|e| e.name == "Enumeration")
                    .map(|e| e.attribute("Value")?.parse().ok())
                    .collect();
                match (bits, values) {
                    (Some(bits @ 1..=32), Some(values)) => Self::Choice { bits, values },
                    _ => unknown(),
                }
            }
            "TypeFloat" => {
                let min = min.unwrap_or(f64::NEG_INFINITY);
                let max = max.unwrap_or(f64::INFINITY);
                match element.attribute("Encoding") {
                    Some("DPT 9") => Self::Float16 { min, max },
                    Some("IEEE-754 Single") => Self::Float { bits: 32, min, max },
                    Some("IEEE-754 Double") => Self::Float { bits: 64, min, max },
                    _ => unknown(),
                }
            }
            // One byte for each of the three parts.
            "TypeColor" if matches!(element.attribute("Space"), Some("RGB" | "HSV")) => {
                Self::Unknown {
                    name: element.name.clone(),
                    bits: 24,
                }
            }
            "TypeIPAddress" if matches!(element.attribute("Version"), None | Some("IPv4")) => {
                Self::IpAddress {
                    is_mask: element.attribute("AddressType") == Some("SubnetMask"),
                }
            }
            "TypeText" => bits.map_or_else(unknown, |bits| Self::Text { bits }),
            _ => unknown(),
        }
    }

    /// Whether ETS would accept the value.
    pub fn allows(&self, value: &str) -> bool {
        match self {
            Self::Integer { min, max, .. } => {
                whole_number(value).is_some_and(|v| (*min..=*max).contains(&v))
            }
            Self::Choice { values, .. } => whole_number(value).is_some_and(|v| values.contains(&v)),
            Self::Float16 { min, max } | Self::Float { min, max, .. } => value
                .parse::<f64>()
                .is_ok_and(|v| v.is_finite() && (*min..=*max).contains(&v)),
            Self::IpAddress { is_mask } => value.parse::<Ipv4Addr>().is_ok_and(|address| {
                let bits = u32::from(address);
                !is_mask || bits.leading_ones() + bits.trailing_zeros() >= 32
            }),
            Self::Text { .. } => self.encode(value).is_some(),
            Self::None | Self::Unknown { .. } => false,
        }
    }

    pub fn bits(&self) -> usize {
        match self {
            Self::Integer { bits, .. }
            | Self::Choice { bits, .. }
            | Self::Float { bits, .. }
            | Self::Text { bits }
            | Self::Unknown { bits, .. } => *bits,
            Self::Float16 { .. } => 16,
            Self::IpAddress { .. } => 32,
            Self::None => 0,
        }
    }

    pub fn has_no_value(&self) -> bool {
        matches!(self, Self::None)
    }

    /// The value as it stands in memory, highest byte first. Sizes that are not
    /// whole bytes are aligned to the right. `None` if the form is not known.
    pub fn encode(&self, value: &str) -> Option<Vec<u8>> {
        let bytes = self.bits().div_ceil(8);
        match self {
            Self::Integer { bits, .. } | Self::Choice { bits, .. } => {
                let number = whole_number(value)?;
                let mask = (1_u64 << bits) - 1;
                let raw = (number as u64) & mask;
                Some(raw.to_be_bytes()[8 - bytes..].to_vec())
            }
            Self::Float16 { .. } => encode_float16(value.parse().ok()?).map(|v| v.to_vec()),
            Self::Float { bits: 32, .. } => Some(value.parse::<f32>().ok()?.to_be_bytes().to_vec()),
            Self::Float { .. } => Some(value.parse::<f64>().ok()?.to_be_bytes().to_vec()),
            Self::IpAddress { .. } => Some(value.parse::<Ipv4Addr>().ok()?.octets().to_vec()),
            Self::Text { .. } => {
                // ETS writes texts in Latin-1 and fills the rest with zeros.
                let mut text: Vec<u8> = value
                    .chars()
                    .map(|c| u8::try_from(u32::from(c)).ok())
                    .collect::<Option<_>>()?;
                if text.len() > bytes {
                    return None;
                }
                text.resize(bytes, 0);
                Some(text)
            }
            Self::None | Self::Unknown { .. } => None,
        }
    }

    /// The value for what stands in memory, the other way round than
    /// [`Self::encode`]. `None` if no value is stored like this.
    pub fn decode(&self, raw: &[u8]) -> Option<String> {
        let number = || {
            let bytes = raw.iter().fold(0_u64, |n, byte| n << 8 | u64::from(*byte));
            i64::try_from(bytes).ok()
        };
        let value = match self {
            Self::Integer { bits, signed, .. } => {
                let number = number()?;
                let is_negative = *signed && number >> (bits - 1) & 1 == 1;
                (if is_negative {
                    number - (1 << bits)
                } else {
                    number
                })
                .to_string()
            }
            Self::Choice { bits, values } => {
                let (number, mask) = (number()?, (1_i64 << bits) - 1);
                let choice = values.iter().find(|value| **value & mask == number);
                choice.copied().unwrap_or(number).to_string()
            }
            Self::Float16 { .. } => {
                let raw = u16::from_be_bytes(raw.try_into().ok()?);
                let mantissa = i32::from(raw & 0x07FF) - i32::from(raw >> 15) * 2048;
                let value = f64::from(mantissa) * f64::from(1_u32 << (raw >> 11 & 15));
                (value / 100.0).to_string()
            }
            Self::Float { bits: 32, .. } => f32::from_be_bytes(raw.try_into().ok()?).to_string(),
            Self::Float { .. } => f64::from_be_bytes(raw.try_into().ok()?).to_string(),
            Self::IpAddress { .. } => Ipv4Addr::from(<[u8; 4]>::try_from(raw).ok()?).to_string(),
            Self::Text { .. } => {
                let text = raw.iter().map(|byte| char::from(*byte)).collect::<String>();
                text.trim_end_matches('\0').to_owned()
            }
            Self::None | Self::Unknown { .. } => return None,
        };
        (self.encode(&value).as_deref() == Some(raw)).then_some(value)
    }

    /// Finds the stored value for what a user typed: a stored value, or the
    /// text of a choice.
    pub fn parse(&self, input: &str, kind: &ValueKind) -> Option<String> {
        let input = input.trim();
        if self.allows(input) {
            return Some(match self {
                Self::Integer { .. } | Self::Choice { .. } => whole_number(input)?.to_string(),
                _ => input.to_owned(),
            });
        }
        match kind {
            ValueKind::Choice(choices) => choices
                .iter()
                .find(|(_, text)| text.eq_ignore_ascii_case(input))
                .map(|(value, _)| value.clone()),
            ValueKind::Time(unit) => {
                let total = read_time(input)?;
                let value = (total % unit == 0).then(|| (total / unit).to_string())?;
                self.allows(&value).then_some(value)
            }
            _ => None,
        }
    }

    /// The allowed values in words, for error messages.
    pub fn describe(&self, kind: &ValueKind) -> String {
        match (self, kind) {
            (Self::Integer { min, max, .. }, ValueKind::Time(_)) => {
                let show = |value: &i64| kind.show(&value.to_string());
                format!("{}..{}", show(min), show(max))
            }
            (Self::Integer { min, max, .. }, _) => format!("{min}..{max}"),
            (Self::Choice { .. }, ValueKind::Choice(choices)) => choices
                .iter()
                .map(|(value, text)| format!("{value} = {text}"))
                .collect::<Vec<_>>()
                .join(", "),
            (Self::Float16 { min, max } | Self::Float { min, max, .. }, _) => {
                format!("{min}..{max}")
            }
            (Self::IpAddress { .. }, _) => "0.0.0.0..255.255.255.255".to_owned(),
            (Self::Text { bits }, _) => format!("text up to {} characters", bits / 8),
            _ => String::new(),
        }
    }
}

/// The milliseconds of a time such as `01:30:00` or `00:00:01.500`.
fn read_time(text: &str) -> Option<u64> {
    let number = |text: &str| -> Option<u64> {
        let is_number = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        text.parse().ok().filter(|_| is_number)
    };
    let (time, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let [hours, minutes, seconds] = time.split(':').collect::<Vec<_>>()[..] else {
        return None;
    };
    let (minutes, seconds) = (number(minutes)?, number(seconds)?);
    if minutes > 59 || seconds > 59 || fraction.len() > 3 {
        return None;
    }
    let milliseconds = number(&format!("{fraction:0<3}"))?;
    let hours = number(hours)?.checked_mul(3600)?;
    let seconds = hours.checked_add(minutes * 60 + seconds)?;
    seconds.checked_mul(1000)?.checked_add(milliseconds)
}

/// Numbers can be stored as `2.100000000000000E+001`.
fn whole_number(value: &str) -> Option<i64> {
    if let Ok(number) = value.parse() {
        return Some(number);
    }
    let number: f64 = value.parse().ok()?;
    let whole = number as i64;
    same_value(&whole.to_string(), value).then_some(whole)
}

/// Sign, four bits exponent and eleven bits mantissa in hundredths.
fn encode_float16(value: f64) -> Option<[u8; 2]> {
    let mut mantissa = (value * 100.0).round();
    let mut exponent = 0_u16;
    while !(-2048.0..=2047.0).contains(&mantissa) {
        exponent += 1;
        if exponent > 15 {
            return None;
        }
        mantissa = (value * 100.0 / f64::from(1_u32 << exponent)).round();
    }
    let mantissa = mantissa as i16 as u16;
    Some(((mantissa & 0x8000) | (exponent << 11) | (mantissa & 0x07FF)).to_be_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::Document;

    fn value_type(inner: &str) -> ValueType {
        ValueType::read(&Document::parse(&format!("<T>{inner}</T>")).unwrap().root)
    }

    #[test]
    fn numbers() {
        let number = value_type(
            r#"<TypeNumber SizeInBit="16" Type="unsignedInt" minInclusive="5" maxInclusive="90"/>"#,
        );
        assert!(number.allows("5") && number.allows("9.000000000000000E+001"));
        assert!(!number.allows("4") && !number.allows("91") && !number.allows("5.5"));
        assert_eq!(number.encode("90"), Some(vec![0, 90]));
        let signed = value_type(r#"<TypeNumber SizeInBit="4" Type="signedInt"/>"#);
        assert!(signed.allows("-8") && !signed.allows("8"));
        assert_eq!(signed.encode("-1"), Some(vec![0x0F]));
    }

    #[test]
    fn ip_addresses() {
        let address = value_type(r#"<TypeIPAddress AddressType="HostAddress"/>"#);
        assert_eq!(address.encode("192.0.2.7"), Some(vec![192, 0, 2, 7]));
        assert_eq!(
            address.decode(&[192, 0, 2, 7]).as_deref(),
            Some("192.0.2.7")
        );
        assert!(address.allows("192.0.2.7"));
        assert!(!address.allows("192.0.2") && !address.allows("192.0.2.256"));
        let mask = value_type(r#"<TypeIPAddress AddressType="SubnetMask"/>"#);
        assert!(mask.allows("255.255.255.0") && mask.allows("0.0.0.0"));
        assert!(!mask.allows("255.0.255.0"));
        let other = value_type(r#"<TypeIPAddress AddressType="HostAddress" Version="IPv6"/>"#);
        assert_eq!(other.encode("192.0.2.7"), None);
    }

    #[test]
    fn choices_are_found_by_text() {
        let choice = value_type(
            r#"<TypeRestriction Base="Value" SizeInBit="8"><Enumeration Text="0 s" Value="0"/><Enumeration Text="Off" Value="7"/></TypeRestriction>"#,
        );
        let kind = ValueKind::Choice(vec![("0".into(), "0 s".into()), ("7".into(), "Off".into())]);
        assert_eq!(choice.parse("off", &kind).as_deref(), Some("7"));
        assert_eq!(choice.parse("0", &kind).as_deref(), Some("0"));
        assert_eq!(choice.parse("3", &kind), None);
    }

    #[test]
    fn times_are_read_as_they_are_shown() {
        let time = value_type(
            r#"<TypeTime SizeInBit="16" Unit="Seconds" minInclusive="5" maxInclusive="7200"/>"#,
        );
        let parse = |text: &str, unit| time.parse(text, &ValueKind::Time(unit));
        assert_eq!(parse("01:30:00", 1000).as_deref(), Some("5400"));
        assert_eq!(parse("5124095576030431:59:59", 1000), None);
        assert_eq!(parse("90", 1000).as_deref(), Some("90"));
        assert_eq!(parse("00:00:01.5", 100).as_deref(), Some("15"));
        // Too long, not a multiple of the unit, and not a time.
        for text in [
            "02:00:01",
            "00:00:10.5",
            "00:90:00",
            "1:2",
            "::",
            "+1:00:00",
        ] {
            assert_eq!(parse(text, 1000), None, "{text}");
        }
        assert_eq!(time.describe(&ValueKind::Time(1000)), "00:00:05..02:00:00");
    }

    #[test]
    fn floats_and_texts() {
        // Examples from the definition of datapoint type 9.
        assert_eq!(encode_float16(0.0), Some([0, 0]));
        assert_eq!(encode_float16(21.0), Some([0x0C, 0x1A]));
        assert_eq!(encode_float16(-30.0), Some([0x8A, 0x24]));
        assert_eq!(encode_float16(1e9), None);
        let text = value_type(r#"<TypeText SizeInBit="32"/>"#);
        assert_eq!(text.encode("Tür"), Some(vec![b'T', 0xFC, b'r', 0]));
        assert!(!text.allows("Küche") && !text.allows("€"));
    }

    #[test]
    fn values_are_read_back_from_memory() {
        let number = value_type(r#"<TypeNumber SizeInBit="12" Type="unsignedInt"/>"#);
        assert_eq!(number.decode(&[0x0F, 0xA0]).as_deref(), Some("4000"));
        // More bits than the type has
        assert_eq!(number.decode(&[0x1F, 0xA0]), None);
        let signed = value_type(r#"<TypeNumber SizeInBit="4" Type="signedInt"/>"#);
        assert_eq!(signed.decode(&[0x0F]).as_deref(), Some("-1"));
        let choice = value_type(
            r#"<TypeRestriction Base="Value" SizeInBit="8"><Enumeration Text="A" Value="-1"/></TypeRestriction>"#,
        );
        assert_eq!(choice.decode(&[0xFF]).as_deref(), Some("-1"));
        assert_eq!(choice.decode(&[3]).as_deref(), Some("3"));
        let float = value_type(r#"<TypeFloat Encoding="DPT 9"/>"#);
        assert_eq!(float.decode(&[0x0C, 0x1A]).as_deref(), Some("21"));
        assert_eq!(float.decode(&[0x8A, 0x24]).as_deref(), Some("-30"));
        let text = value_type(r#"<TypeText SizeInBit="32"/>"#);
        assert_eq!(text.decode(&[b'T', 0xFC, b'r', 0]).as_deref(), Some("Tür"));
        assert_eq!(value_type("<TypeNone/>").decode(&[0]), None);
    }
}
