//! The archives are made here by hand. No file exported by ETS was used.

use std::io::{Cursor, Read, Write};

use knx_project::{Error, GroupAddress, GroupAddressStyle, ProjectFile};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const INFO: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23"><Project Id="P-0001"><ProjectInformation Name="Haus &amp; Hof" GroupAddressStyle="ThreeLevel" LastUsedPuid="40" Guid='x' /></Project></KNX>"#;

const INSTALLATION: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23"><Project Id="P-0001"><Installations><Installation Name=""><GroupAddresses><GroupRanges><GroupRange Id="P-0001-0_GR-1" RangeStart="2048" RangeEnd="4095" Name="Licht" Puid="5"><GroupRange Id="P-0001-0_GR-2" RangeStart="2048" RangeEnd="2303" Name="EG" Puid="6" /></GroupRange></GroupRanges></GroupAddresses></Installation></Installations></Project></KNX>"#;

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (index, (name, content)) in files.iter().enumerate() {
        let method = if index % 2 == 0 {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        };
        let options = SimpleFileOptions::default().compression_method(method);
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn project() -> Vec<u8> {
    archive(&[
        ("knx_master.xml", b"<KNX />"),
        ("P-0001.signature", b"signature"),
        ("P-0001/project.xml", INFO.as_bytes()),
        ("P-0001/0.xml", INSTALLATION.as_bytes()),
        ("M-0001/Baggages/picture.bin", &[0, 159, 146, 150, 255]),
    ])
}

fn files(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(Cursor::new(archive)).unwrap();
    (0..zip.len())
        .map(|index| {
            let mut entry = zip.by_index(index).unwrap();
            let mut content = Vec::new();
            entry.read_to_end(&mut content).unwrap();
            (entry.name().to_owned(), content)
        })
        .collect()
}

fn add_group(project: &mut ProjectFile) {
    let address = GroupAddress::parse("1/0/1", GroupAddressStyle::ThreeLevel).unwrap();
    project
        .groups_mut()
        .add_group(address, "Flur", None)
        .unwrap();
}

#[test]
fn an_unedited_project_keeps_its_bytes() {
    let source = project();
    let project = ProjectFile::from_bytes(source.clone()).unwrap();
    assert_eq!(project.id(), "P-0001");
    assert_eq!(project.name(), "Haus & Hof");
    assert_eq!(project.groups().style(), GroupAddressStyle::ThreeLevel);
    assert_eq!(project.to_bytes().unwrap(), source);
}

#[test]
fn an_edit_changes_only_the_files_concerned() {
    let source = project();
    let mut project = ProjectFile::from_bytes(source.clone()).unwrap();
    add_group(&mut project);
    let saved = project.to_bytes().unwrap();

    let before = files(&source);
    let after = files(&saved);
    assert_eq!(before.len(), after.len());
    for ((old_name, old), (new_name, new)) in before.iter().zip(&after) {
        assert_eq!(old_name, new_name);
        match new_name.as_str() {
            "P-0001/0.xml" => assert_eq!(new, project.groups().to_xml().as_bytes()),
            "P-0001/project.xml" => {
                let start = r#"<ProjectInformation Name="Haus &amp; Hof" GroupAddressStyle="ThreeLevel" LastUsedPuid="41" Guid="x" />"#;
                assert!(String::from_utf8_lossy(new).contains(start));
            }
            _ => assert_eq!(old, new),
        }
    }

    let reopened = ProjectFile::from_bytes(saved).unwrap();
    let ranges = reopened.groups().ranges().unwrap();
    assert_eq!(ranges[0].ranges[0].groups[0].name, "Flur");
    assert_eq!(reopened.groups().last_used_puid(), 41);
}

#[test]
fn saves_over_an_existing_file() {
    let folder = std::env::temp_dir().join(format!("knx-project-test-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("test.knxproj");
    std::fs::write(&path, project()).unwrap();
    let mut project = ProjectFile::open(&path).unwrap();
    add_group(&mut project);
    project.save(&path).unwrap();
    let saved = std::fs::read(&path).unwrap();
    let left_over = std::fs::read_dir(&folder).unwrap().count();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(saved, project.to_bytes().unwrap());
    assert_eq!(left_over, 1);
}

#[test]
fn explains_what_it_cannot_open() {
    let locked = archive(&[("knx_master.xml", b"<KNX />"), ("P-0001.zip", b"locked")]);
    let error = ProjectFile::from_bytes(locked).unwrap_err();
    assert_eq!(error, Error::PasswordProtected);
    let product = archive(&[("M-0001/Catalog.xml", b"<KNX />")]);
    let error = ProjectFile::from_bytes(product).unwrap_err();
    assert_eq!(error, Error::NotAProject);
    let error = ProjectFile::from_bytes(b"not a zip".to_vec()).unwrap_err();
    assert!(matches!(error, Error::Archive(_)));
    let mut damaged = project();
    damaged.truncate(damaged.len() / 2);
    assert!(ProjectFile::from_bytes(damaged).is_err());
}
