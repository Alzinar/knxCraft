//! Compares two versions of the made-up project in `fixtures/sample`.

use std::io::{Cursor, Write};
use std::sync::Arc;

use knx_project::{Aspect, Difference, ProjectDifference, ProjectFile, Side, Value, differences};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const DEVICES: &str = include_str!("fixtures/sample/0.xml");
const INFO: &str = include_str!("fixtures/sample/project.xml");

fn open(devices: &str) -> ProjectFile {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("knx_master.xml", include_str!("fixtures/sample/master.xml")),
        (
            "M-00FA/Hardware.xml",
            include_str!("fixtures/sample/hardware.xml"),
        ),
        (
            "M-00FA/M-00FA_A-AF01-10-0000.xml",
            include_str!("fixtures/sample/program.xml"),
        ),
        ("P-0001/project.xml", INFO),
        ("P-0001/0.xml", devices),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

/// The sample with these replacements.
fn changed(changes: &[(&str, &str)]) -> ProjectFile {
    let mut text = DEVICES.to_owned();
    for (from, to) in changes {
        assert!(text.contains(from), "{from}");
        text = text.replace(from, to);
    }
    open(&text)
}

fn diff(first: &ProjectFile, second: &ProjectFile) -> ProjectDifference {
    let devices = |project: &ProjectFile| -> Vec<_> {
        let devices = project.devices("de").unwrap();
        devices.into_iter().map(Arc::new).collect()
    };
    differences((first, &devices(first)), (second, &devices(second))).unwrap()
}

fn text(text: &str) -> Option<Value> {
    Some(Value::Text(text.to_owned()))
}

fn values(difference: &Difference) -> (&Option<Value>, &Option<Value>) {
    (&difference.first, &difference.second)
}

/// The names in the exported file, in its order.
fn exported(difference: &ProjectDifference, project: &ProjectFile, from: Side) -> Vec<String> {
    let xml = difference.to_ets_import(project, from).unwrap();
    let names = xml.split(" Name=\"").skip(1);
    names
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect()
}

#[test]
fn the_same_project_has_no_differences() {
    let project = open(DEVICES);
    let difference = diff(&project, &project);
    assert!(difference.devices.is_empty() && difference.groups.is_empty());
}

#[test]
fn finds_changed_settings_links_and_texts_in_both_directions() {
    let first = open(DEVICES);
    let second = changed(&[
        (r#"P-3_R-1" Value="90""#, r#"P-3_R-1" Value="30""#),
        (r#"Links="GA-2 GA-1""#, r#"Links="GA-1""#),
        (r#"Name="Aktor Flur""#, r#"Name="Aktor Diele""#),
    ]);
    let difference = diff(&first, &second);
    let [device] = &difference.devices[..] else {
        panic!("{:?}", difference.devices);
    };
    let [name, setting, links] = &device.values[..] else {
        panic!("{:?}", device.values);
    };
    assert_eq!(name.aspect, Aspect::Name);
    assert_eq!(values(name), (&text("Aktor Flur"), &text("Aktor Diele")));
    assert!(matches!(&setting.aspect, Aspect::Parameter { name, .. } if name == "Dauer"));
    let time = |text: &str| {
        let text = text.to_owned();
        Some(Value::Setting {
            text,
            is_hidden: false,
        })
    };
    assert_eq!(values(setting), (&time("00:01:30"), &time("00:00:30")));
    let count = |value: &Option<Value>| match value {
        Some(Value::Links(links)) => links.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!((count(&links.first), count(&links.second)), (2, 1));

    let back = diff(&second, &first);
    let back = &back.devices[0].values;
    assert_eq!(back.len(), 3);
    for (there, back) in device.values.iter().zip(back) {
        assert_eq!(values(there), (&back.second, &back.first));
    }
}

#[test]
fn a_hidden_setting_and_its_object_differ_too() {
    let first = open(DEVICES);
    // Without the first channel, its settings and its object are hidden.
    let second = changed(&[
        (r#"P-3_R-1" Value="90""#, r#"P-3_R-1" Value="30""#),
        (r#"P-2_R-1" Value="1""#, r#"P-2_R-1" Value="0""#),
    ]);
    for (difference, is_back) in [
        (diff(&first, &second), false),
        (diff(&second, &first), true),
    ] {
        let values = &difference.devices[0].values;
        let duration = values
            .iter()
            .find(|v| matches!(&v.aspect, Aspect::Parameter { name, .. } if name == "Dauer"))
            .unwrap();
        let is_hidden = |value: &Option<Value>| match value {
            Some(Value::Setting { is_hidden, .. }) => *is_hidden,
            other => panic!("{other:?}"),
        };
        let hidden = (is_hidden(&duration.first), is_hidden(&duration.second));
        assert_eq!(hidden, (is_back, !is_back));
    }
}

#[test]
fn devices_in_one_project_and_with_another_product() {
    let first = open(DEVICES);
    let line = DEVICES
        .lines()
        .find(|line| line.contains("DI-2\""))
        .unwrap();
    let second = changed(&[(line, "")]);
    let difference = diff(&first, &second);
    let [device] = &difference.devices[..] else {
        panic!("{:?}", difference.devices);
    };
    assert!(device.first.is_some() && device.second.is_none());
    assert!(device.values.iter().all(|value| value.second.is_none()));

    let second = changed(&[(
        r#"Name="Aktor Flur" Description="" ProductRefId="M-00FA_H-1-1_P-SW2" Hardware2ProgramRefId="M-00FA_H-1-1_HP-AF01-10-0000""#,
        r#"Name="Aktor Flur" Description="" ProductRefId="M-00FB_H-1_P-1" Hardware2ProgramRefId="""#,
    )]);
    let difference = diff(&first, &second);
    let device = &difference.devices[0];
    assert!(device.has_other_product);
    let is_fact = |v: &Difference| !matches!(v.aspect, Aspect::Parameter { .. } | Aspect::Links(_));
    assert!(!device.values.is_empty() && device.values.iter().all(is_fact));
}

#[test]
fn groups_are_matched_by_address_and_exported_from_either_side() {
    let first = open(DEVICES);
    let second = changed(&[
        // Moved, with the same ID and name.
        (
            r#"Address="2050" Name="Flur""#,
            r#"Address="2055" Name="Flur""#,
        ),
        (
            r#"Address="2049" Name="Zentral" />"#,
            r#"Address="2049" Name="Zentral" Comment="nur hier" />
               <GroupAddress Id="P-0001-0_GA-3" Address="2060" Name="Neu" DatapointType="DPST-1-1" />"#,
        ),
        (
            r#"RangeEnd="2303" Name="EG""#,
            r#"RangeEnd="2303" Name="Erdgeschoss""#,
        ),
    ]);
    let difference = diff(&first, &second);
    let found: Vec<_> = difference
        .groups
        .iter()
        .map(|group| {
            let name = |g: &Option<knx_project::GroupEntry>| g.as_ref().map(|g| g.name.clone());
            let aspects = group.values.iter().map(|v| v.aspect.clone());
            (name(&group.first), name(&group.second), aspects.collect())
        })
        .collect();
    let some = |text: &str| Some(text.to_owned());
    let expected: Vec<(_, _, Vec<Aspect>)> = vec![
        (some("EG"), some("Erdgeschoss"), vec![Aspect::Name]),
        (some("Zentral"), some("Zentral"), vec![Aspect::Comment]),
        (some("Flur"), some("Flur"), vec![Aspect::Address]),
        (None, some("Neu"), vec![Aspect::Name, Aspect::DatapointType]),
    ];
    assert_eq!(found, expected);

    // The groups around them are there, but not the one with another comment only.
    let names = exported(&difference, &second, Side::Second);
    assert_eq!(
        names,
        ["Licht", "Erdgeschoss", "Neu", "Flur"].map(String::from)
    );
    let names = exported(&difference, &first, Side::First);
    assert_eq!(names, ["Licht", "EG", "Flur"].map(String::from));
}

#[test]
fn a_new_address_with_the_id_of_another_one_is_not_the_same() {
    let new = |address: &str, name: &str| {
        let group = format!(
            r#"Name="Zentral" /><GroupAddress Id="P-0001-0_GA-3" Address="{address}" Name="{name}" />"#
        );
        changed(&[(r#"Name="Zentral" />"#, &group)])
    };
    let difference = diff(&new("2060", "Markise"), &new("2061", "Pumpe"));
    let sides = difference.groups.iter();
    let sides: Vec<_> = sides
        .map(|g| (g.first.is_some(), g.second.is_some()))
        .collect();
    assert_eq!(sides, [(true, false), (false, true)]);
}
