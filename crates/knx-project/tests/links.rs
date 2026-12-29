//! The project and the product data are made up. What changes with a link was
//! compared with ETS 6.4.1, except for `CommunicationPartLoaded`: that needs a
//! device that has been programmed.

use std::io::{Cursor, Write};

use knx_project::{Error, GroupAddress, GroupAddressStyle, GroupAddresses, ProjectFile};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const INFO: &str = r#"<KNX xmlns="http://knx.org/xml/project/23"><Project Id="P-0001"><ProjectInformation Name="Test" GroupAddressStyle="ThreeLevel" LastUsedPuid="40" /></Project></KNX>"#;

const HARDWARE: &str = r#"<KNX><ManufacturerData><Manufacturer RefId="M-0001"><Hardware><Hardware Id="M-0001_H-1"><Products><Product Id="M-0001_H-1_P-1" Text="Switch" OrderNumber="1" /></Products><Hardware2Programs><Hardware2Program Id="M-0001_H-1_HP-1"><ApplicationProgramRef RefId="M-0001_A-1" /></Hardware2Program></Hardware2Programs></Hardware></Hardware></Manufacturer></ManufacturerData></KNX>"#;

const PROGRAM: &str = r#"<KNX><ManufacturerData><Manufacturer RefId="M-0001"><ApplicationPrograms><ApplicationProgram Id="M-0001_A-1" ApplicationVersion="1" Name="Switch" DefaultLanguage="en-US"><Static><ComObjectTable>
<ComObject Id="M-0001_A-1_O-1" Number="1" Name="a" Text="Switch" FunctionText="On/Off" ObjectSize="1 Bit" />
<ComObject Id="M-0001_A-1_O-2" Number="2" Name="b" Text="Status" FunctionText="On/Off" ObjectSize="1 Bit" DatapointType="DPST-1-11 DPST-1-1" />
<ComObject Id="M-0001_A-1_O-3" Number="3" Name="c" Text="Value" FunctionText="Dim" ObjectSize="1 Byte" />
<ComObject Id="M-0001_A-1_O-4" Number="4" Name="d" Text="Hidden" FunctionText="-" ObjectSize="1 Bit" />
</ComObjectTable><ComObjectRefs>
<ComObjectRef Id="M-0001_A-1_O-1_R-1" RefId="M-0001_A-1_O-1" />
<ComObjectRef Id="M-0001_A-1_O-2_R-2" RefId="M-0001_A-1_O-2" />
<ComObjectRef Id="M-0001_A-1_O-3_R-3" RefId="M-0001_A-1_O-3" />
<ComObjectRef Id="M-0001_A-1_O-4_R-4" RefId="M-0001_A-1_O-4" />
</ComObjectRefs></Static><Dynamic><ChannelIndependentBlock><ParameterBlock Id="M-0001_A-1_PB-1" Name="p" Text="General">
<ComObjectRefRef RefId="M-0001_A-1_O-1_R-1" /><ComObjectRefRef RefId="M-0001_A-1_O-3_R-3" />
</ParameterBlock></ChannelIndependentBlock><Channel Id="M-0001_A-1_CH-1" Name="c" Text="Channel" Number="1"><ParameterBlock Id="M-0001_A-1_PB-2" Name="q" Text="Status"><ComObjectRefRef RefId="M-0001_A-1_O-2_R-2" /></ParameterBlock></Channel></Dynamic></ApplicationProgram></ApplicationPrograms></Manufacturer></ManufacturerData></KNX>"#;

const INSTALLATION: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23">
  <Project Id="P-0001">
    <Installations>
      <Installation Name="">
        <Topology>
          <Area Id="P-0001-0_A-1" Address="1" Puid="1">
            <Line Id="P-0001-0_L-1" Address="1" Puid="2">
              <DeviceInstance Id="P-0001-0_DI-1" Address="1" ProductRefId="M-0001_H-1_P-1" Hardware2ProgramRefId="M-0001_H-1_HP-1" CommunicationPartLoaded="true" Puid="3">
                <ComObjectInstanceRefs>
                  <ComObjectInstanceRef RefId="O-1_R-1" Text="Mine" Links="GA-1 GA-2" />
                </ComObjectInstanceRefs>
              </DeviceInstance>
              <DeviceInstance Id="P-0001-0_DI-2" Address="2" ProductRefId="M-0001_H-1_P-1" Hardware2ProgramRefId="M-0001_H-1_HP-1" Puid="4">
                <ParameterInstanceRefs />
                <Security />
              </DeviceInstance>
            </Line>
          </Area>
        </Topology>
        <GroupAddresses>
          <GroupRanges>
            <GroupRange Id="P-0001-0_GR-1" RangeStart="2048" RangeEnd="4095" Name="Licht" Puid="5">
              <GroupRange Id="P-0001-0_GR-2" RangeStart="2048" RangeEnd="2303" Name="EG" Puid="6">
                <GroupAddress Id="P-0001-0_GA-1" Address="2049" Name="Flur" Puid="7" />
                <GroupAddress Id="P-0001-0_GA-2" Address="2050" Name="Zentral" Puid="8" />
                <GroupAddress Id="P-0001-0_GA-3" Address="2051" Name="Bad" Puid="9" />
              </GroupRange>
            </GroupRange>
          </GroupRanges>
        </GroupAddresses>
      </Installation>
    </Installations>
  </Project>
</KNX>"#;

const FIRST: &str = "P-0001-0_DI-1";
const SECOND: &str = "P-0001-0_DI-2";

fn project() -> ProjectFile {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("knx_master.xml", "<KNX />"),
        ("M-0001/Hardware.xml", HARDWARE),
        ("M-0001/M-0001_A-1.xml", PROGRAM),
        ("P-0001/project.xml", INFO),
        ("P-0001/0.xml", INSTALLATION),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

fn group(number: u32) -> String {
    format!("P-0001-0_GA-{number}")
}

/// Device, object and linked addresses, shortened for comparison.
fn links(project: &ProjectFile) -> Vec<String> {
    let links = project.groups().links().unwrap();
    links
        .iter()
        .map(|link| {
            let names: Vec<_> = link.groups.iter().map(|g| g.name.as_str()).collect();
            format!("{} {} {}", link.device_id, link.object_id, names.join(","))
        })
        .collect()
}

/// `INSTALLATION` after the links of the first device have changed.
fn changed(links: &str) -> String {
    INSTALLATION
        .replace(" Links=\"GA-1 GA-2\"", links)
        .replace("Loaded=\"true\"", "Loaded=\"false\"")
}

#[test]
fn reads_links_in_order() {
    assert_eq!(links(&project()), ["P-0001-0_DI-1 O-1_R-1 Flur,Zentral"]);
}

#[test]
fn adds_a_link_to_an_existing_object() {
    let mut project = project();
    project.add_link(FIRST, "O-1_R-1", &group(3)).unwrap();
    let expected = changed(" Links=\"GA-1 GA-2 GA-3\"");
    assert_eq!(project.groups().to_xml(), expected);
    // The same link again changes nothing.
    project.add_link(FIRST, "O-1_R-1", &group(3)).unwrap();
    assert_eq!(project.groups().to_xml(), expected);
}

#[test]
fn creates_what_is_missing_for_a_new_link() {
    let mut project = project();
    project.add_link(SECOND, "O-2_R-2", &group(1)).unwrap();
    let anchor = "                <ParameterInstanceRefs />\n";
    let new = "                <ComObjectInstanceRefs>\n                  <ComObjectInstanceRef RefId=\"O-2_R-2\" ChannelId=\"CH-1\" Links=\"GA-1\" />\n                </ComObjectInstanceRefs>\n";
    // The address takes the type of the object, because it has none.
    let typed = INSTALLATION.replace(
        "Name=\"Flur\" ",
        "Name=\"Flur\" DatapointType=\"DPST-1-11\" ",
    );
    let expected = typed.replace(anchor, &format!("{anchor}{new}"));
    assert_eq!(project.groups().to_xml(), expected);
    // The edit survives saving, and the device shows the link.
    let saved = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    let devices = saved.devices("en").unwrap();
    let object = devices[1].objects.iter().find(|o| o.id == "O-2_R-2");
    assert_eq!(object.unwrap().links[0].name, "Flur");
    // Without the link nothing of the entry is left, but the type stays.
    let groups = project.groups_mut();
    groups.remove_link(SECOND, "O-2_R-2", &group(1)).unwrap();
    assert_eq!(groups.to_xml(), typed);
}

#[test]
fn removes_links_and_changes_the_sending_address() {
    let mut project = project();
    let groups = project.groups_mut();
    groups
        .set_sending_link(FIRST, "O-1_R-1", &group(2))
        .unwrap();
    assert_eq!(groups.to_xml(), changed(" Links=\"GA-2 GA-1\""));
    groups.remove_link(FIRST, "O-1_R-1", &group(2)).unwrap();
    assert_eq!(groups.to_xml(), changed(" Links=\"GA-1\""));
    groups.remove_link(FIRST, "O-1_R-1", &group(1)).unwrap();
    assert_eq!(groups.to_xml(), changed(""));
    // Nothing uses the address any more, so it can be deleted now.
    groups.remove_group(&group(1)).unwrap();
}

#[test]
fn refuses_links_that_ets_would_not_allow() {
    let mut project = project();
    let not_found = |id: &str| Err(Error::NotFound(id.to_owned()));
    let missing = group(9);
    assert_eq!(
        project.add_link(FIRST, "O-1_R-1", &missing),
        not_found(&missing)
    );
    assert_eq!(
        project.add_link("DI-9", "O-1_R-1", &group(1)),
        not_found("DI-9")
    );
    for object in ["O-4_R-4", "O-9_R-9"] {
        let result = project.add_link(FIRST, object, &group(1));
        assert_eq!(result, not_found(object));
    }
    let result = project.add_link(SECOND, "O-3_R-3", &group(1));
    assert!(matches!(result, Err(Error::SizeMismatch { .. })));
    let result = project
        .groups_mut()
        .remove_link(FIRST, "O-1_R-1", &group(3));
    assert_eq!(result, not_found(&group(3)));
    assert_eq!(project.groups().to_xml(), INSTALLATION);
}

#[test]
fn reads_but_does_not_edit_the_old_format() {
    let old = INSTALLATION
        .replace("project/23", "project/14")
        .replace("O-1_R-1", "M-0001_A-1_O-1_R-1")
        .replace(
            " Links=\"GA-1 GA-2\" />",
            "><Connectors><Send GroupAddressRefId=\"P-0001-0_GA-1\" /><Receive GroupAddressRefId=\"P-0001-0_GA-2\" /></Connectors></ComObjectInstanceRef>",
        );
    let mut groups =
        GroupAddresses::open(&old, "P-0001-0", GroupAddressStyle::ThreeLevel, 40).unwrap();
    let links = groups.links().unwrap();
    assert_eq!(links[0].object_id, "O-1_R-1");
    assert_eq!(links[0].groups.len(), 2);
    let result = groups.remove_link(FIRST, "O-1_R-1", &group(1));
    assert!(matches!(result, Err(Error::OldFormat(_))));
    assert_eq!(groups.to_xml(), old);
}

#[test]
fn a_file_without_devices_does_not_pretend_to_have_no_links() {
    let store = include_str!("fixtures/ets-store-09-details.xml");
    let groups =
        GroupAddresses::open(store, "P-04EE-0", GroupAddressStyle::ThreeLevel, 17).unwrap();
    assert_eq!(groups.links(), Err(Error::NoDevices));
}

#[test]
fn a_new_address_has_to_be_programmed() {
    let mut project = project();
    let new = GroupAddress::parse("1/0/9", GroupAddressStyle::ThreeLevel).unwrap();
    let groups = project.groups_mut();
    // No device uses this one.
    groups.set_address("P-0001-0_GA-3", new).unwrap();
    assert!(
        groups
            .to_xml()
            .contains(r#"CommunicationPartLoaded="true""#)
    );
    let new = GroupAddress::parse("1/0/8", GroupAddressStyle::ThreeLevel).unwrap();
    groups.set_address("P-0001-0_GA-2", new).unwrap();
    assert!(
        groups
            .to_xml()
            .contains(r#"CommunicationPartLoaded="false""#)
    );
}

#[test]
fn names_do_not_change_the_objects_of_a_device() {
    let before = project().device(FIRST, "en").unwrap();
    let mut project = project();
    let groups = project.groups_mut();
    groups.rename("P-0001-0_GA-1", "Other").unwrap();
    assert!(
        project
            .device(FIRST, "en")
            .unwrap()
            .has_same_objects(&before)
    );
    let groups = project.groups_mut();
    groups
        .set_sending_link(FIRST, "O-1_R-1", "P-0001-0_GA-2")
        .unwrap();
    assert!(
        !project
            .device(FIRST, "en")
            .unwrap()
            .has_same_objects(&before)
    );
}
