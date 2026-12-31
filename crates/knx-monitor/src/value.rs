//! Writes the values of datapoint types in words.
//!
//! Types that are not known here, and values with another length than their type
//! has, are written as hexadecimal bytes.

use knx_project::DatapointType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    German,
    English,
}

impl Language {
    /// From a code such as `de` or `de-AT`. Unknown languages give English.
    pub fn from_code(code: &str) -> Self {
        if code.to_ascii_lowercase().starts_with("de") {
            Self::German
        } else {
            Self::English
        }
    }

    fn pick(self, german: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::German => german,
            Self::English => english,
        }
    }

    /// Without zeros at the end.
    fn number(self, value: f64, decimals: usize) -> String {
        let mut text = format!("{value:.decimals$}");
        if text.contains('.') {
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if text == "-0" {
            text.remove(0);
        }
        match self {
            Self::German => text.replace('.', ","),
            Self::English => text,
        }
    }
}

/// `is_small` is for values of up to 6 bits, which are in one byte.
pub fn describe_value(
    data: &[u8],
    is_small: bool,
    datapoint_type: Option<DatapointType>,
    language: Language,
) -> String {
    let known = datapoint_type.and_then(|t| {
        let sub = t.sub.unwrap_or(0);
        if is_small {
            small(data[0], t.main, sub, language)
        } else {
            large(data, t.main, sub, language)
        }
    });
    known.unwrap_or_else(|| {
        if is_small {
            return data[0].to_string();
        }
        let bytes: Vec<_> = data.iter().map(|byte| format!("{byte:02X}")).collect();
        format!("0x {}", bytes.join(" "))
    })
}

fn small(value: u8, main: u16, sub: u16, language: Language) -> Option<String> {
    let text = match (main, value) {
        (1, 0 | 1) => return Some(bit(value == 1, sub, language)),
        (2, 0..=3) => {
            let state = bit(value & 1 == 1, sub, language);
            // Without control, the value does not count.
            if value & 2 == 0 {
                language.pick("Keine Zwangsführung", "No control")
            } else {
                let text = language.pick("Zwangsführung", "Control");
                return Some(format!("{text}: {state}"));
            }
        }
        (3, 0..=15) => {
            let (is_up, step) = (value & 8 != 0, value & 7);
            let name = match (sub, is_up) {
                (_, _) if step == 0 => return Some(language.pick("Stopp", "Stop").to_owned()),
                (8, false) => language.pick("Auf", "Up"),
                (8, true) => language.pick("Ab", "Down"),
                (_, false) => language.pick("Dunkler", "Darker"),
                (_, true) => language.pick("Heller", "Brighter"),
            };
            let percent = 100.0 / f64::from(1 << (step - 1));
            return Some(format!("{name} {} %", language.number(percent, 2)));
        }
        _ => return None,
    };
    Some(text.to_owned())
}

fn bit(is_on: bool, sub: u16, language: Language) -> String {
    let (german, english) = match sub {
        1 => (["Aus", "Ein"], ["Off", "On"]),
        2 => (["Falsch", "Wahr"], ["False", "True"]),
        3 => (["Sperren", "Freigeben"], ["Disable", "Enable"]),
        5 => (["Kein Alarm", "Alarm"], ["No alarm", "Alarm"]),
        7 => (["Verringern", "Erhöhen"], ["Decrease", "Increase"]),
        8 => (["Auf", "Ab"], ["Up", "Down"]),
        9 => (["Offen", "Geschlossen"], ["Open", "Closed"]),
        10 => (["Stopp", "Start"], ["Stop", "Start"]),
        11 => (["Inaktiv", "Aktiv"], ["Inactive", "Active"]),
        18 => (["Nicht belegt", "Belegt"], ["Not occupied", "Occupied"]),
        19 => (["Geschlossen", "Offen"], ["Closed", "Open"]),
        24 => (["Tag", "Nacht"], ["Day", "Night"]),
        100 => (["Kühlen", "Heizen"], ["Cooling", "Heating"]),
        _ => (["0", "1"], ["0", "1"]),
    };
    let texts = match language {
        Language::German => german,
        Language::English => english,
    };
    texts[usize::from(is_on)].to_owned()
}

fn large(data: &[u8], main: u16, sub: u16, language: Language) -> Option<String> {
    let number = |value: f64, decimals: usize, unit: &str| {
        let text = language.number(value, decimals);
        Some(match unit {
            "" => text,
            _ => format!("{text} {unit}"),
        })
    };
    match (main, data) {
        (4, [letter]) => Some(char::from(*letter).to_string()),
        (5, [value]) => {
            let value = f64::from(*value);
            match sub {
                1 => number(value * 100.0 / 255.0, 1, "%"),
                3 => number(value * 360.0 / 255.0, 1, "°"),
                4 => number(value, 0, "%"),
                _ => number(value, 0, ""),
            }
        }
        (6, [value]) => {
            let unit = if sub == 1 { "%" } else { "" };
            number(value.cast_signed().into(), 0, unit)
        }
        (7, [high, low]) => {
            let value = f64::from(u16::from_be_bytes([*high, *low]));
            match sub {
                2 => number(value, 0, "ms"),
                3 => number(value / 100.0, 2, "s"),
                4 => number(value / 10.0, 1, "s"),
                5 => number(value, 0, "s"),
                6 => number(value, 0, "min"),
                7 => number(value, 0, "h"),
                11 => number(value, 0, "mm"),
                12 => number(value, 0, "mA"),
                13 => number(value, 0, "lx"),
                600 => number(value, 0, "K"),
                _ => number(value, 0, ""),
            }
        }
        (8, [high, low]) => {
            let value = f64::from(i16::from_be_bytes([*high, *low]));
            match sub {
                2 => number(value, 0, "ms"),
                3 => number(value / 100.0, 2, "s"),
                4 => number(value / 10.0, 1, "s"),
                5 => number(value, 0, "s"),
                6 => number(value, 0, "min"),
                7 => number(value, 0, "h"),
                10 => number(value / 100.0, 2, "%"),
                11 => number(value, 0, "°"),
                12 => number(value, 0, "m"),
                _ => number(value, 0, ""),
            }
        }
        // This value means that the sender has no valid one.
        (9, [0x7F, 0xFF]) => Some(language.pick("Ungültig", "Invalid").to_owned()),
        (9, [high, low]) => {
            let raw = u16::from_be_bytes([*high, *low]);
            let exponent = raw >> 11 & 15;
            // Two's complement of 12 bits, with the sign at the front
            let mantissa = i32::from(raw & 0x7FF) - i32::from(raw >> 15) * 2048;
            let value = f64::from(mantissa * (1 << exponent)) / 100.0;
            number(value, 2, unit_of_9(sub))
        }
        (10, [first, minute, second]) => {
            let (day, hour) = (first >> 5, first & 31);
            let german = ["", "Mo ", "Di ", "Mi ", "Do ", "Fr ", "Sa ", "So "];
            let english = ["", "Mon ", "Tue ", "Wed ", "Thu ", "Fri ", "Sat ", "Sun "];
            let day = usize::from(day);
            let day = language.pick(german[day], english[day]);
            Some(format!(
                "{day}{hour:02}:{:02}:{:02}",
                minute & 63,
                second & 63
            ))
        }
        (11, [day, month, year]) => {
            let year = u16::from(year & 127);
            let year = if year >= 90 { 1900 + year } else { 2000 + year };
            Some(format!("{year}-{:02}-{:02}", month & 15, day & 31))
        }
        (12, [_, _, _, _]) => {
            let value = u32::from_be_bytes(data.try_into().ok()?);
            Some(value.to_string())
        }
        (13, [_, _, _, _]) => {
            let value = i32::from_be_bytes(data.try_into().ok()?);
            let unit = match sub {
                10 => "Wh",
                11 => "VAh",
                12 => "varh",
                13 => "kWh",
                14 => "kVAh",
                15 => "kvarh",
                16 => "MWh",
                100 => "s",
                _ => "",
            };
            number(value.into(), 0, unit)
        }
        (14, [_, _, _, _]) => {
            let value = f32::from_be_bytes(data.try_into().ok()?);
            if !value.is_finite() {
                return Some(language.pick("Ungültig", "Invalid").to_owned());
            }
            // As many digits as the format can hold. Very large or small numbers
            // would become very long.
            let size = value.abs();
            if size != 0.0 && !(0.001..1e9).contains(&size) {
                return Some(format!("{value:e} {}", unit_of_14(sub)).trim_end().into());
            }
            let decimals = if size >= 1000.0 { 2 } else { 3 };
            number(value.into(), decimals, unit_of_14(sub))
        }
        (16, text) if text.len() == 14 => {
            let text = text.iter().take_while(|byte| **byte != 0);
            Some(text.map(|byte| char::from(*byte)).collect())
        }
        // People and ETS count scenes from 1.
        (17, [scene]) => Some(((scene & 63) + 1).to_string()),
        (18, [scene]) => {
            let what = match scene & 0x80 {
                0 => language.pick("Abrufen", "Activate"),
                _ => language.pick("Speichern", "Learn"),
            };
            Some(format!("{what} {}", (scene & 63) + 1))
        }
        (19, [year, month, day, hour, minute, second, _, _]) => Some(format!(
            "{}-{:02}-{:02} {:02}:{:02}:{:02}",
            1900 + u16::from(*year),
            month & 15,
            day & 31,
            hour & 31,
            minute & 63,
            second & 63
        )),
        (20, [mode]) if sub == 102 => {
            let text = match mode {
                0 => language.pick("Automatik", "Auto"),
                1 => language.pick("Komfort", "Comfort"),
                2 => "Standby",
                3 => "Economy",
                4 => language.pick("Gebäudeschutz", "Building protection"),
                _ => return Some(mode.to_string()),
            };
            Some(text.to_owned())
        }
        (20, [mode]) => Some(mode.to_string()),
        (29, data) => Some(i64::from_be_bytes(data.try_into().ok()?).to_string()),
        (232, [red, green, blue]) => Some(format!("#{red:02X}{green:02X}{blue:02X}")),
        _ => None,
    }
}

fn unit_of_9(sub: u16) -> &'static str {
    match sub {
        1 => "°C",
        2 => "K",
        3 => "K/h",
        4 => "lx",
        5 => "m/s",
        6 => "Pa",
        7 => "%",
        8 => "ppm",
        9 => "m³/h",
        10 => "s",
        11 => "ms",
        20 => "mV",
        21 => "mA",
        22 => "W/m²",
        23 => "K/%",
        24 => "kW",
        25 => "l/h",
        26 => "l/m²",
        27 => "°F",
        28 => "km/h",
        29 => "g/m³",
        30 => "µg/m³",
        _ => "",
    }
}

fn unit_of_14(sub: u16) -> &'static str {
    match sub {
        7 => "°",
        19 => "A",
        27 | 28 => "V",
        31 => "J",
        33 => "Hz",
        39 => "m",
        51 => "kg",
        56 => "W",
        58 => "Pa",
        65 => "m/s",
        68 => "°C",
        69 | 70 => "K",
        74 => "s",
        76 => "m³",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(data: &[u8], datapoint_type: &str, language: Language) -> String {
        let main: u16 = datapoint_type.split('.').next().unwrap().parse().unwrap();
        let datapoint_type = datapoint_type.parse().unwrap();
        describe_value(data, main <= 3, Some(datapoint_type), language)
    }

    #[test]
    fn writes_values_in_both_languages() {
        for (data, datapoint_type, german, english) in [
            (&[1][..], "1.001", "Ein", "On"),
            (&[0], "1.008", "Auf", "Up"),
            (&[1], "1.099", "1", "1"),
            (&[3], "2.001", "Zwangsführung: Ein", "Control: On"),
            (&[0x09], "3.007", "Heller 100 %", "Brighter 100 %"),
            (&[0x04], "3.007", "Dunkler 12,5 %", "Darker 12.5 %"),
            (&[0x08], "3.007", "Stopp", "Stop"),
            (&[128], "5.001", "50,2 %", "50.2 %"),
            (&[255], "5.001", "100 %", "100 %"),
            (&[0xFE], "6.010", "-2", "-2"),
            (&[0x01, 0x00], "7.001", "256", "256"),
            (&[0x0C, 0x65], "9.001", "22,5 °C", "22.5 °C"),
            (&[0x8A, 0x24], "9.001", "-30 °C", "-30 °C"),
            (&[0x7F, 0xFF], "9.001", "Ungültig", "Invalid"),
            (&[0x4C, 30, 5], "10.001", "Di 12:30:05", "Tue 12:30:05"),
            (&[31, 12, 26], "11.001", "2026-12-31", "2026-12-31"),
            (&[0xFF; 4], "13.013", "-1 kWh", "-1 kWh"),
            (&[0x43, 0x66, 0x80, 0], "14.027", "230,5 V", "230.5 V"),
            (&[0x81], "18.001", "Speichern 2", "Learn 2"),
            (&[1], "20.102", "Komfort", "Comfort"),
            (&[255, 0, 16], "232.600", "#FF0010", "#FF0010"),
        ] {
            assert_eq!(show(data, datapoint_type, Language::German), german);
            assert_eq!(show(data, datapoint_type, Language::English), english);
        }
        let mut text = b"Gr\xFC\xDFe".to_vec();
        text.resize(14, 0);
        assert_eq!(show(&text, "16.001", Language::German), "Grüße");
    }

    #[test]
    fn writes_bytes_if_the_type_does_not_fit() {
        assert_eq!(show(&[1, 2, 3], "9.001", Language::English), "0x 01 02 03");
        assert_eq!(show(&[1, 2], "999.001", Language::English), "0x 01 02");
        // The type is for one bit, but a byte was sent.
        let one_bit = Some("1.001".parse().unwrap());
        let text = describe_value(&[1], false, one_bit, Language::English);
        assert_eq!(text, "0x 01");
        assert_eq!(describe_value(&[1], true, None, Language::English), "1");
    }
}
