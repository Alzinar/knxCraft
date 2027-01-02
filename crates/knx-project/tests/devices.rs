//! The project in `fixtures/sample` is made up. The expected results follow the
//! rules that were checked with projects saved by ETS, which are not part of
//! this repository.

use std::io::{Cursor, Write};

use knx_project::{Device, DeviceState, Error, ParameterChange, ProjectFile, compare};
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
fn a_page_that_is_only_for_reading_has_settings_that_can_change() {
    let settings = |program: &str| {
        let devices = open(program, DEVICES).devices("en").unwrap();
        let settings = devices[0]
            .parameters
            .iter()
            .map(|p| (p.name.clone(), p.read_only));
        settings.collect::<Vec<_>>()
    };
    let page = r#"PB-1" Name="General" "#;
    let program = replace(PROGRAM, page, &format!("{page}Access=\"Read\" "));
    assert_eq!(settings(&program), settings(PROGRAM));
    assert!(settings(&program).iter().any(|(_, read_only)| !read_only));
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
    // A visible assignment to the hidden parameter counts like a place of it.
    assert!(has_object(PROGRAM));
    assert!(has_object(&replace(PROGRAM, entry, &below("P-1"))));

    let assign = r#"<Assign TargetParamRefRef="M-00FA_A-AF01-10-0000_P-2_R-1" Value="1" />"#;
    let program = replace(PROGRAM, assign, "");
    let default =
        r#"Text="Internal" Access="None" ParameterType="M-00FA_A-AF01-10-0000_PT-OnOff" Value="#;
    let old = format!(r#"{default}"0""#);
    let program = replace(&program, &old, &format!(r#"{default}"1""#));
    assert!(has_object(&program));
    assert!(!has_object(&replace(&program, entry, &below("P-1"))));
    // Without a place of its own, the value counts.
    assert!(has_object(&replace(&program, entry, "")));
    assert!(has_object(&replace(&program, entry, &below("P-2"))));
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

fn stored(project: &ProjectFile, id: &str) -> Option<String> {
    let xml = project.groups().to_xml();
    let rest = xml.split_once(&format!(r#"{id}" Value=""#))?.1;
    Some(rest.split('"').next()?.to_owned())
}

#[test]
fn an_assigned_value_is_stored_with_the_setting() {
    let mut project = open(PROGRAM, DEVICES);
    let edit = project
        .set_parameter("P-0001-0_DI-2", "P-1_R-1", "2", "en")
        .unwrap();
    assert_eq!(stored(&project, "P-2_R-1").as_deref(), Some("1"));
    let effects = edit.effects;
    // The user does not see the assigned setting itself.
    assert!(effects.changed.is_empty() && effects.hidden.is_empty());
    let names: Vec<_> = effects.shown.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Name", "Off delay"]);
    let numbers = |objects: &[knx_project::GroupObject]| -> Vec<_> {
        objects.iter().filter_map(|o| o.number).collect()
    };
    assert_eq!(numbers(&effects.shown_objects), [2, 20]);

    let edit = project
        .set_parameter("P-0001-0_DI-1", "P-1_R-1", "0", "en")
        .unwrap();
    let hidden = edit.effects.hidden_objects;
    assert_eq!(numbers(&hidden), [1, 2, 10, 20]);
    assert_eq!(hidden[2].links.len(), 2);
}

/// `PROGRAM` with a calculation between two settings of a channel.
fn with_calculation(forward: &str, backward: &str) -> String {
    let id = "M-00FA_A-AF01-10-0000_MD-1";
    let calculation = format!(
        r#"</ParameterRefs><ParameterCalculations><ParameterCalculation Id="{id}_PC-1" Language="JavaScript" Name="Delay">
        <RLTransformation>{backward}</RLTransformation><LRTransformation>{forward}</LRTransformation>
        <LParameters><ParameterRefRef RefId="{id}_P-2_R-1" AliasName="use" /></LParameters>
        <RParameters><ParameterRefRef RefId="{id}_P-3_R-1" AliasName="delay" /></RParameters>
        </ParameterCalculation></ParameterCalculations><ComObjects>"#
    );
    let (start, end) = PROGRAM.split_once("<ComObjects>").unwrap();
    let start = start.trim_end().strip_suffix("</ParameterRefs>").unwrap();
    format!("{start}{calculation}{end}")
}

#[test]
fn a_calculated_value_is_stored_with_the_setting() {
    let program = with_calculation(
        "if (use &gt; 0) delay = 120\nelse delay = 0",
        "use = delay &gt; 0 ? 1 : 0",
    );
    let mut project = open(&program, DEVICES);
    let mut set = |parameter: &str, value: &str| {
        let id = format!("MD-1_M-1_MI-2_{parameter}_R-1");
        let edit = project.set_parameter("P-0001-0_DI-1", &id, value, "en");
        (edit.unwrap().effects, project.groups().to_xml())
    };
    let (effects, _) = set("P-2", "On");
    assert_eq!(effects.shown[0].value_text(), "00:02:00");
    // Only the channel of the setting is calculated.
    assert!(effects.shown.len() == 1 && effects.changed.is_empty());

    // The other direction, which must not start the first one again.
    let (effects, _) = set("P-3", "30");
    assert!(effects.changed.is_empty());
    let (effects, xml) = set("P-3", "0");
    let (parameter, before) = &effects.changed[0];
    assert_eq!((parameter.name.as_str(), &**before), ("Off delay", "On"));
    assert_eq!(parameter.value_text(), "Off");
    assert!(xml.contains(r#"MD-1_M-1_MI-1_P-2_R-1" Value="1""#));
}

#[test]
fn an_impossible_result_changes_nothing() {
    for script in ["delay = 70000", "delay = ", "delay = use / 0"] {
        let mut project = open(&with_calculation(script, ""), DEVICES);
        let before = project.groups().to_xml();
        let result = project.set_parameter("P-0001-0_DI-1", "MD-1_M-1_MI-2_P-2_R-1", "1", "en");
        assert!(matches!(result, Err(Error::NotCalculated(id)) if id == "MD-1_PC-1"));
        assert_eq!(project.groups().to_xml(), before);
    }
}

#[test]
fn a_new_device_has_the_settings_of_the_product() {
    let mut project = open(PROGRAM, DEVICES);
    let products = project.products("de").unwrap();
    let product = &products[0];
    assert_eq!(products.len(), 1);
    assert_eq!(
        (product.manufacturer.as_str(), product.name.as_str()),
        ("Muster & Söhne", "Schaltaktor")
    );
    assert_eq!(
        (product.application.as_str(), product.application_version),
        ("Switching", Some(16))
    );

    let id = project.add_device("1.1.7", product, "Neu").unwrap();
    assert_eq!(id, "P-0001-0_DI-3");
    let device = project.device(&id, "de").unwrap();
    assert_eq!(
        (device.address.as_str(), device.name.as_str()),
        ("1.1.7", "Neu")
    );
    assert!(device.has_product_data);
    // Nothing else has changed.
    let xml = project.groups().to_xml();
    let start = xml.find(r#"<DeviceInstance Id="P-0001-0_DI-3""#).unwrap();
    let end = start + xml[start..].find("/>").unwrap() + 2;
    let rest = format!("{}{}", xml[..start].trim_end(), &xml[end..]);
    assert_eq!(rest, DEVICES);

    // It can be edited like the others, also after saving.
    project.set_parameter(&id, "P-1_R-1", "2", "de").unwrap();
    project
        .add_link(&id, "MD-1_M-1_MI-2_O-1-0_R-1", "P-0001-0_GA-1")
        .unwrap();
    let saved = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    let device = saved.device(&id, "de").unwrap();
    assert_eq!(device.objects.last().unwrap().links[0].name, "Zentral");
}

#[test]
fn a_new_device_needs_a_free_address() {
    let end = r#"HP-AF01-10-0000" />
</Segment>"#;
    let tunnels = r#"HP-AF01-10-0000"><AdditionalAddresses><Address Address="200" /></AdditionalAddresses></DeviceInstance>
</Segment>"#;
    let devices = replace(DEVICES, end, tunnels);
    let devices = replace(
        &devices,
        r#"Id="P-0001-0_S-1""#,
        r#"Id="P-0001-0_S-1" MediumTypeRefId="MT-0""#,
    );
    let mut project = open(PROGRAM, &devices);
    let product = project.products("en").unwrap().remove(0);
    let mut add = |address: &str| project.add_device(address, &product, "").unwrap_err();
    for used in ["1.1.2", "1.1.10", "1.1.200"] {
        assert_eq!(add(used), Error::DeviceAddressInUse(used.to_owned()));
    }
    for invalid in ["1.1", "1.1.0", "1.16.1", "1.1.256", "1.1.1.1", "x"] {
        assert_eq!(
            add(invalid),
            Error::InvalidDeviceAddress(invalid.to_owned())
        );
    }
    assert_eq!(add("1.2.1"), Error::NotFound("line 1.2".to_owned()));
    assert_eq!(project.groups().to_xml(), devices);
}

#[test]
fn a_new_device_needs_a_line_with_its_medium() {
    let line = r#"Id="P-0001-0_S-1""#;
    let radio = replace(DEVICES, line, r#"Id="P-0001-0_S-1" MediumTypeRefId="MT-2""#);
    let mut project = open(PROGRAM, &radio);
    let product = project.products("en").unwrap().remove(0);
    assert_eq!(
        project.add_device("1.1.7", &product, ""),
        Err(Error::WrongMedium("1.1.7".to_owned()))
    );
    assert_eq!(project.groups().to_xml(), radio);
}
