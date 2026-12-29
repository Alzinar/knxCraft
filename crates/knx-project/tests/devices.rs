//! The project in `fixtures/sample` is made up. The expected results follow the
//! rules that were checked with projects saved by ETS, which are not part of
//! this repository.

use std::io::{Cursor, Write};

use knx_project::{Device, DeviceState, ParameterChange, ProjectFile, compare};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const PROGRAM: &str = include_str!("fixtures/sample/program.xml");
const DEVICES: &str = include_str!("fixtures/sample/0.xml");

fn open(program: &str, devices: &str) -> ProjectFile {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("knx_master.xml", include_str!("fixtures/sample/master.xml")),
        (
            "M-00FA/Hardware.xml",
            include_str!("fixtures/sample/hardware.xml"),
        ),
        ("M-00FA/M-00FA_A-AF01-10-0000.xml", program),
        (
            "P-0001/project.xml",
            include_str!("fixtures/sample/project.xml"),
        ),
        ("P-0001/0.xml", devices),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

fn replace(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replace(from, to)
}

fn parameters(device: &Device) -> Vec<(String, String, String)> {
    let parameters = device.parameters.iter();
    parameters
        .map(|p| (p.path.join("/"), p.name.clone(), p.value_text()))
        .collect()
}

fn as_strs(list: &[(String, String, String)]) -> Vec<(&str, &str, &str)> {
    list.iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect()
}

#[test]
fn reads_what_ets_shows() {
    let devices = open(PROGRAM, DEVICES).devices("de").unwrap();
    // Sorted by address, not by text.
    let addresses: Vec<_> = devices.iter().map(|d| d.address.as_str()).collect();
    assert_eq!(addresses, ["1.1.2", "1.1.10"]);

    let device = &devices[1];
    assert_eq!(device.manufacturer, "Muster & Söhne");
    assert_eq!(device.product, "Schaltaktor");
    assert_eq!(device.order_number, "SW-2");
    assert_eq!(device.location, ["Haus", "Flur"]);
    assert_eq!(
        as_strs(&parameters(device)),
        [
            ("Allgemein", "Kanäle", "2"),
            ("Allgemein", "Alarm", "Ein"),
            ("Kanal 1/Function", "Name", "Licht"),
            ("Kanal 1/Function", "Ausschaltverzögerung", "Ein"),
            ("Kanal 1/Function", "Dauer", "00:01:30"),
            ("Kanal 2/Function", "Name", ""),
            ("Kanal 2/Function", "Ausschaltverzögerung", "Aus"),
        ]
    );
    let objects: Vec<_> = device
        .objects
        .iter()
        .map(|o| (o.number.unwrap(), o.name.as_str()))
        .collect();
    assert_eq!(
        objects,
        [
            (1, "Alarm"),
            // Visible through a hidden parameter that an assignment sets.
            (2, "Both channels"),
            (10, "Kanal 1: Licht"),
            (20, "Kanal 2: ohne Namen"),
        ]
    );
    let switch = &device.objects[2];
    let links: Vec<_> = switch.links.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(links, ["Flur", "Zentral"]);
    assert!(switch.flags.read && !switch.default_flags.read);
}

#[test]
fn a_fixed_value_that_is_visible_replaces_the_one_of_the_user() {
    let devices = replace(DEVICES, r#"Value="2""#, r#"Value="0""#);
    let devices = open(PROGRAM, &devices).devices("en").unwrap();
    let alarm = &devices[1].parameters[1];
    assert_eq!(
        (alarm.name.as_str(), alarm.value_text()),
        ("Alarm", "Off".into())
    );
    assert!(alarm.read_only);
    // The condition names the other reference to the same parameter.
    assert!(devices[1].objects.iter().all(|o| o.name != "Alarm"));
}

#[test]
fn conditions_on_hidden_parameters_are_ignored() {
    let entry = r#"<ParameterRefRef RefId="M-00FA_A-AF01-10-0000_P-2_R-1" />"#;
    let below = |parameter: &str| {
        let id = format!("M-00FA_A-AF01-10-0000_{parameter}_R-1");
        // Neither parameter has the value 9, so the entry is hidden.
        format!(r#"<choose ParamRefId="{id}"><when test="9">{entry}</when></choose>"#)
    };
    let has_object = |program: &str| {
        let devices = open(program, DEVICES).devices("en").unwrap();
        devices[1].objects.iter().any(|o| o.name == "Both channels")
    };
    assert!(has_object(PROGRAM));
    assert!(!has_object(&replace(PROGRAM, entry, &below("P-1"))));
    // Without a place of its own, the value counts.
    assert!(has_object(&replace(PROGRAM, entry, "")));
    assert!(has_object(&replace(PROGRAM, entry, &below("P-2"))));
}

#[test]
fn a_page_can_get_another_title() {
    // Channel 1 uses the delay, channel 2 does not. The new title comes after
    // the start of the page that it belongs to.
    let below = r#"<when test="1"><ParameterRefRef RefId="M-00FA_A-AF01-10-0000_MD-1_P-3_R-1" />"#;
    let rename = r#"<Rename Id="M-00FA_A-AF01-10-0000_MD-1_PR-1" RefId="M-00FA_A-AF01-10-0000_MD-1_PB-1" Text="Delay {{No}}" />"#;
    let program = replace(PROGRAM, below, &format!("{below}{rename}"));
    let devices = open(&program, DEVICES).devices("en").unwrap();
    let mut pages: Vec<_> = parameters(&devices[1]).into_iter().map(|p| p.0).collect();
    pages.dedup();
    assert_eq!(
        pages,
        ["General", "Channel 1/Delay 1", "Channel 2/Function"]
    );
}

#[test]
fn compares_with_a_reference() {
    let project = open(PROGRAM, DEVICES);
    let old = replace(DEVICES, "Aktor Flur", "Aktor");
    let old = replace(&old, r#"P-2_R-1" Value="1""#, r#"P-2_R-1" Value="0""#);
    let old = replace(&old, "GA-2 GA-1", "GA-1");
    let comparison = compare(&project, &open(PROGRAM, &old), "de").unwrap();
    assert!(comparison.removed.is_empty());
    assert_eq!(comparison.devices[0].state, DeviceState::Unchanged);

    let device = &comparison.devices[1];
    assert_eq!(device.state, DeviceState::Changed);
    assert_eq!(device.old_name.as_deref(), Some("Aktor"));
    let changed: Vec<_> = device
        .device
        .parameters
        .iter()
        .zip(&device.parameters)
        .filter(|(_, change)| **change != ParameterChange::None)
        .map(|(parameter, change)| (parameter.name.as_str(), change.clone()))
        .collect();
    // The duration was hidden before, but had the same value already.
    let expected = ParameterChange::Changed("Aus".to_owned());
    assert_eq!(changed, [("Ausschaltverzögerung", expected)]);
    let links = device.objects[2].links.as_ref().unwrap();
    assert_eq!(links[0].name, "Zentral");
    assert!(device.objects[2].flags.is_none());
}

#[test]
fn finds_new_and_removed_devices() {
    let full = open(PROGRAM, DEVICES);
    let start = DEVICES
        .find(r#"<DeviceInstance Id="P-0001-0_DI-2""#)
        .unwrap();
    let end = start + DEVICES[start..].find("/>").unwrap() + 2;
    let one = format!("{}{}", &DEVICES[..start], &DEVICES[end..]);
    let one = open(PROGRAM, &one);
    let comparison = compare(&full, &one, "de").unwrap();
    assert_eq!(comparison.devices[0].state, DeviceState::New);
    let comparison = compare(&one, &full, "de").unwrap();
    assert_eq!(comparison.removed[0].address, "1.1.2");
}

#[test]
fn a_moved_device_is_still_the_same() {
    let old = replace(DEVICES, r#"Address="10""#, r#"Address="11""#);
    let old = open(PROGRAM, &old);
    let comparison = compare(&open(PROGRAM, DEVICES), &old, "de").unwrap();
    let device = &comparison.devices[1];
    assert_eq!(device.old_address.as_deref(), Some("1.1.11"));
    assert!(
        device
            .parameters
            .iter()
            .all(|c| *c == ParameterChange::None)
    );
}

#[test]
fn missing_product_data_does_not_hide_the_links() {
    let program = replace(PROGRAM, r#"Program Id="M-00FA"#, r#"Program Id="M-00FB"#);
    let devices = open(&program, DEVICES).devices("de").unwrap();
    assert!(!devices[1].has_product_data);
    assert_eq!(devices[1].objects[0].links.len(), 2);
}

#[test]
fn a_hidden_object_keeps_its_links_and_flags() {
    let hidden = replace(DEVICES, r#"R-1" Value="2""#, r#"R-1" Value="0""#);
    let devices = open(PROGRAM, &hidden).devices("de").unwrap();
    let object = &devices[1].objects[0];
    assert_eq!((object.number, object.links.len()), (None, 2));
    assert!(object.flags.read && object.flags.communication && !object.default_flags.read);
}

#[test]
fn a_module_that_contains_itself_is_an_error() {
    let own = r#"<ParameterBlock Id="M-00FA_A-AF01-10-0000_MD-1_PB-1" Text="Function">"#;
    let module =
        r#"<Module Id="M-00FA_A-AF01-10-0000_MD-1_M-9" RefId="M-00FA_A-AF01-10-0000_MD-1" />"#;
    let program = replace(PROGRAM, own, &format!("{own}{module}"));
    assert!(open(&program, DEVICES).devices("de").is_err());
}
