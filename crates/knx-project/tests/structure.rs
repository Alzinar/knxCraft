//! The project in `fixtures/sample` is made up.

use std::io::{Cursor, Write};

use knx_project::{Error, GroupAddress, PlaceKind, ProjectFile, Property};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn open(devices: &str) -> ProjectFile {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let info = include_str!("fixtures/sample/project.xml");
    for (name, content) in [("P-0001/project.xml", info), ("P-0001/0.xml", devices)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

const DEVICES: &str = include_str!("fixtures/sample/0.xml");

#[test]
fn reads_buildings_and_topology() {
    let devices = DEVICES
        .replace(r#"Number="0""#, r#"Number="0" MediumTypeRefId="MT-0""#)
        .replace(
            "</Topology>",
            r#"<UnassignedDevices><DeviceInstance Id="P-0001-0_DI-3" /></UnassignedDevices></Topology>"#,
        );
    let project = open(&devices);
    let [area] = &project.topology()[..] else {
        panic!("one area expected");
    };
    assert_eq!((&area.kind, area.number.as_str()), (&PlaceKind::Area, "1"));
    let [line] = &area.places[..] else {
        panic!("one line expected");
    };
    assert_eq!(line.devices, ["P-0001-0_DI-1", "P-0001-0_DI-2"]);
    assert_eq!(line.medium.as_deref(), Some("MT-0"));

    let [house] = &project.buildings()[..] else {
        panic!("one building expected");
    };
    assert_eq!(house.kind, PlaceKind::Space("Building".to_owned()));
    assert!(house.devices.is_empty());
    assert_eq!(house.places[0].name, "Flur");
    assert_eq!(house.places[0].devices, ["P-0001-0_DI-1"]);
}

#[test]
fn reads_details() {
    let devices = DEVICES
        .replace(
            r#"Name="Aktor Flur""#,
            r#"Name="Aktor Flur" SerialNumber="APoSNFZ4" Comment="{\rtf1 a\par b}" ParametersLoaded="true""#,
        )
        .replace(
            r#"Name="Zentral""#,
            r#"Name="Zentral" Central="true" Security="On" Description="x""#,
        );
    let project = open(&devices);
    let device = project.device_details("P-0001-0_DI-1").unwrap();
    assert_eq!(device.serial_number.as_deref(), Some("00FA:12345678"));
    assert_eq!(device.comment, "a\nb");
    assert!(device.loaded.parameters && !device.loaded.application);
    let group = project.group_details("P-0001-0_GA-1").unwrap();
    assert!(group.central && !group.unfiltered);
    assert_eq!(group.security.as_deref(), Some("On"));
    assert_eq!(group.description, "x");
    assert!(project.group_details("P-0001-0_DI-1").is_none());
}

#[test]
fn undoes_edits_and_makes_them_again() {
    let original = open(DEVICES);
    let mut edited = original.clone();
    let address = GroupAddress::new(2060).unwrap();
    let id = edited.groups_mut().add_group(address, "Neu", None).unwrap();
    let (back, forward) = (edited.step_to(&original), original.step_to(&edited));

    let mut project = edited.clone();
    project.go(&back).unwrap();
    assert_eq!(project.to_bytes(), original.to_bytes());
    project.go(&forward).unwrap();
    assert_eq!(project.groups().to_xml(), edited.groups().to_xml());

    // The ID of the undone group address is not given to another one.
    project.go(&back).unwrap();
    let other = project.groups_mut().add_group(address, "", None).unwrap();
    assert_ne!(other, id);
}

#[test]
fn changes_properties() {
    let original = open(DEVICES);
    let mut project = original.clone();
    let (device, room) = ("P-0001-0_DI-1", "P-0001-0_BP-2");
    for (id, property, value) in [
        (device, Property::Name, "Aktor <1>"),
        (device, Property::Description, "im Flur"),
        (device, Property::Comment, "Zeile 1\nTür {2}"),
        (device, Property::InstallationHints, "oben"),
        (room, Property::Name, "Diele"),
        (room, Property::Number, "0.1"),
        ("P-0001-0_L-1", Property::Name, "Linie"),
        ("P-0001-0_GA-1", Property::Central, "1"),
        ("P-0001-0_GA-1", Property::Comment, "alles aus"),
    ] {
        project.set_property(id, property, value).unwrap();
    }
    // As it is after saving and opening
    let read = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    let changed = read.device(device, "en-US").unwrap();
    assert_eq!(changed.name, "Aktor <1>");
    assert_eq!(changed.description, "im Flur");
    assert_eq!(changed.location, ["Haus", "Diele"]);
    let details = read.device_details(device).unwrap();
    assert_eq!(details.comment, "Zeile 1\nTür {2}");
    assert_eq!(details.installation_hints, "oben");
    assert_eq!(read.buildings()[0].places[0].number, "0.1");
    assert_eq!(read.topology()[0].places[0].name, "Linie");
    let group = read.group_details("P-0001-0_GA-1").unwrap();
    assert!(group.central);
    assert_eq!(group.comment, "alles aus");

    // Same text, so the formatting stays.
    let formatted = DEVICES.replace(r#"Name="Aktor Flur""#, r#"Name="x" Comment="{\rtf1 \b a}""#);
    let mut project = open(&formatted);
    project
        .set_property(device, Property::Comment, "a")
        .unwrap();
    assert_eq!(project.groups().to_xml(), formatted);

    let mut project = original.clone();
    project
        .set_property(device, Property::Comment, "a")
        .unwrap();
    project.set_property(device, Property::Comment, "").unwrap();
    assert!(!project.groups().to_xml().contains("Comment"));
    for (id, property) in [(device, Property::Number), ("P-0001-0_X-1", Property::Name)] {
        let result = project.set_property(id, property, "1");
        assert_eq!(result, Err(Error::NotFound(id.to_owned())));
    }
}
