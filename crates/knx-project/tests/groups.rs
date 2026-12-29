use knx_project::{DatapointType, Error, GroupAddress, GroupAddressStyle, GroupAddresses};

/// Saved by ETS 6.4.1 (build 8718) after adding main group 0 "Testgruppe" to a
/// new, empty project.
const ETS_MAIN_GROUP: &str = include_str!("fixtures/ets-store-01-main-group.xml");

/// Written by hand in the form of an exported project; not saved by ETS.
const EXPORT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23">
  <Project Id="P-0001">
    <Installations>
      <Installation Name="">
        <Topology><Unknown keep='this'/><ComObjectInstanceRef RefId="O-1_R-1" Links="GA-1 GA-3" /></Topology>
        <GroupAddresses>
          <GroupRanges>
            <GroupRange Id="P-0001-0_GR-1" RangeStart="2048" RangeEnd="4095" Name="Licht" Puid="5">
              <GroupRange Id="P-0001-0_GR-2" RangeStart="2048" RangeEnd="2303" Name="EG" Puid="6">
                <GroupAddress Id="P-0001-0_GA-1" Address="2049" Name="Flur" DatapointType="DPST-1-1" Puid="7" />
                <GroupAddress Id="P-0001-0_GA-2" Address="2050" Name="K&#252;che" Puid="8" />
              </GroupRange>
            </GroupRange>
          </GroupRanges>
        </GroupAddresses>
      </Installation>
    </Installations>
  </Project>
</KNX>"#;

fn export() -> GroupAddresses {
    GroupAddresses::open(EXPORT, "P-0001-0", GroupAddressStyle::ThreeLevel, 20).unwrap()
}

fn address(text: &str) -> GroupAddress {
    GroupAddress::parse(text, GroupAddressStyle::ThreeLevel).unwrap()
}

#[test]
fn adding_a_main_group_gives_the_file_that_ets_saved() {
    // The starting point is assumed: the file was not kept before the edit.
    let empty =
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<GAs>\r\n  <GRs />\r\n</GAs>";
    let mut groups =
        GroupAddresses::open(empty, "P-04EE-0", GroupAddressStyle::ThreeLevel, 9).unwrap();
    groups.add_main_group(0, "Testgruppe").unwrap();
    assert_eq!(groups.to_xml(), ETS_MAIN_GROUP);
    // ETS saved LastUsedPuid="10" in the project information.
    assert_eq!(groups.last_used_puid(), 10);
}

#[test]
fn reads_groups_and_keeps_the_document() {
    let groups = export();
    assert_eq!(groups.to_xml(), EXPORT);
    let ranges = groups.ranges().unwrap();
    let ground_floor = &ranges[0].ranges[0];
    assert_eq!(ground_floor.name, "EG");
    assert_eq!(ground_floor.groups[1].name, "Küche");
    assert_eq!(ground_floor.groups[1].address, address("1/0/2"));
    assert_eq!(ground_floor.groups[1].datapoint_type, None);
}

#[test]
fn adding_changes_nothing_else() {
    let mut groups = export();
    let datapoint_type: DatapointType = "5.001".parse().unwrap();
    let id = groups
        .add_group(address("1/0/7"), "Dimmen <1>", Some(datapoint_type))
        .unwrap();
    // A device still links to the missing GA-3, so that number is not used again.
    assert_eq!(id, "P-0001-0_GA-4");
    let new = "\n                <GroupAddress Id=\"P-0001-0_GA-4\" Address=\"2055\" Name=\"Dimmen &lt;1&gt;\" DatapointType=\"DPST-5-1\" Puid=\"21\" />";
    let anchor = "Puid=\"8\" />";
    assert_eq!(
        groups.to_xml(),
        EXPORT.replace(anchor, &format!("{anchor}{new}"))
    );
}

#[test]
fn edits_and_moves() {
    let mut groups = export();
    groups.add_middle_group(1, 1, "OG").unwrap();
    groups.rename("P-0001-0_GA-2", "Bad").unwrap();
    groups
        .set_address("P-0001-0_GA-2", address("1/1/4"))
        .unwrap();
    groups.set_datapoint_type("P-0001-0_GA-1", None).unwrap();
    let ranges = groups.ranges().unwrap();
    let [eg, og] = &ranges[0].ranges[..] else {
        panic!("two middle groups expected")
    };
    assert_eq!(eg.groups.len(), 1);
    assert_eq!(eg.groups[0].datapoint_type, None);
    assert_eq!(og.groups[0].name, "Bad");
    assert_eq!(og.groups[0].address, address("1/1/4"));
}

#[test]
fn refuses_edits_that_would_damage_the_project() {
    let mut groups = export();
    let error = groups.add_group(address("1/0/1"), "x", None).unwrap_err();
    assert_eq!(error, Error::AddressInUse(2049));
    let error = groups.add_group(address("1/1/1"), "x", None).unwrap_err();
    assert_eq!(error, Error::NoRangeFor(2305));
    let error = groups
        .set_address("P-0001-0_GA-2", address("1/0/1"))
        .unwrap_err();
    assert_eq!(error, Error::AddressInUse(2049));
    let error = groups.add_main_group(1, "x").unwrap_err();
    assert_eq!(error, Error::RangeOverlaps("P-0001-0_GR-1".into()));
    let error = groups.remove_group("P-0001-0_GA-1").unwrap_err();
    assert_eq!(error, Error::StillReferenced("P-0001-0_GA-1".into()));
    let error = groups.remove_range("P-0001-0_GR-2").unwrap_err();
    assert_eq!(error, Error::RangeNotEmpty("P-0001-0_GR-2".into()));
    let error = groups.rename("P-0001-0_GA-2", "a\u{1}").unwrap_err();
    assert_eq!(error, Error::InvalidName("a\u{1}".into()));
    let error = groups.rename("P-0001-0_GA-99", "x").unwrap_err();
    assert_eq!(error, Error::NotFound("P-0001-0_GA-99".into()));
    assert_eq!(groups.to_xml(), EXPORT);
    assert_eq!(groups.last_used_puid(), 20);
}

#[test]
fn adding_and_removing_restores_the_document() {
    let mut groups = export();
    let main = groups.add_main_group(31, "Test").unwrap();
    let middle = groups.add_middle_group(31, 7, "Test").unwrap();
    let group = groups.add_group(address("31/7/255"), "Test", None).unwrap();
    groups.remove_group(&group).unwrap();
    groups.remove_range(&middle).unwrap();
    groups.remove_range(&main).unwrap();
    assert_eq!(groups.to_xml(), EXPORT);
}

#[test]
fn does_not_delete_when_the_devices_are_in_another_file() {
    let mut groups = GroupAddresses::open(
        ETS_MAIN_GROUP,
        "P-04EE-0",
        GroupAddressStyle::ThreeLevel,
        10,
    )
    .unwrap();
    let middle = groups.add_middle_group(0, 1, "Test").unwrap();
    let id = groups.add_group(address("0/1/1"), "Test", None).unwrap();
    let before = groups.to_xml();
    let error = groups.remove_group(&id).unwrap_err();
    assert_eq!(error, Error::UsesUnknown(id));
    let error = groups.remove_range(&middle).unwrap_err();
    assert_eq!(error, Error::RangeNotEmpty(middle));
    assert_eq!(groups.to_xml(), before);
}

#[test]
fn the_description_goes_behind_the_name() {
    let mut groups = export();
    groups.set_description("P-0001-0_GA-1", "a").unwrap();
    groups.set_description("P-0001-0_GR-2", "b").unwrap();
    let xml = groups.to_xml();
    assert!(xml.contains(r#"Name="Flur" Description="a" DatapointType"#));
    assert!(xml.contains(r#"Name="EG" Description="b" Puid"#));
    groups.set_description("P-0001-0_GA-1", "").unwrap();
    groups.set_description("P-0001-0_GR-2", "").unwrap();
    assert!(!groups.to_xml().contains("Description"));
}
