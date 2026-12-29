//! Repeats edits that were made in ETS 6.4.1 (build 8718) and compares the
//! result with the files that ETS saved, byte for byte.

use knx_project::{GroupAddress, GroupAddressStyle, GroupAddresses};

const STYLE: GroupAddressStyle = GroupAddressStyle::ThreeLevel;

const MAIN_GROUP: &str = include_str!("fixtures/ets-store-01-main-group.xml");
const MIDDLE_GROUPS: &str = include_str!("fixtures/ets-store-02-middle-groups.xml");
const THREE_ADDRESSES: &str = include_str!("fixtures/ets-store-03-three-addresses.xml");
const DATAPOINT_TYPE: &str = include_str!("fixtures/ets-store-04-datapoint-type.xml");
const RENAME: &str = include_str!("fixtures/ets-store-05-rename-and-address.xml");
const MOVE: &str = include_str!("fixtures/ets-store-06-move.xml");
const DELETE: &str = include_str!("fixtures/ets-store-07-delete.xml");
const ADD_AFTER_DELETE: &str = include_str!("fixtures/ets-store-08-add-after-delete.xml");
/// `P-04EE/0.xml` from the project that ETS exported afterwards.
const EXPORT: &str = include_str!("fixtures/ets-export-0.xml");

fn open(xml: &str, last_used_puid: u32) -> GroupAddresses {
    GroupAddresses::open(xml, "P-04EE-0", STYLE, last_used_puid).unwrap()
}

fn address(text: &str) -> GroupAddress {
    GroupAddress::parse(text, STYLE).unwrap()
}

#[test]
fn the_same_edits_give_the_same_files() {
    let mut groups = open(MAIN_GROUP, 10);

    groups.add_middle_group(0, 0, "Mitte A").unwrap();
    groups.add_middle_group(0, 1, "Küche & <B> \"x\"").unwrap();
    assert_eq!(groups.to_xml(), MIDDLE_GROUPS);
    assert_eq!(groups.last_used_puid(), 12);

    for sub in ["0/0/1", "0/0/2", "0/0/3"] {
        groups.add_group(address(sub), "Licht", None).unwrap();
    }
    assert_eq!(groups.to_xml(), THREE_ADDRESSES);
    assert_eq!(groups.last_used_puid(), 15);

    let switch = "1.001".parse().unwrap();
    groups
        .set_datapoint_type("P-04EE-0_GA-1", Some(switch))
        .unwrap();
    assert_eq!(groups.to_xml(), DATAPOINT_TYPE);

    let one_bit = "DPT-1".parse().unwrap();
    groups
        .set_datapoint_type("P-04EE-0_GA-2", Some(one_bit))
        .unwrap();
    groups.rename("P-04EE-0_GA-3", "Flur").unwrap();
    groups
        .set_address("P-04EE-0_GA-3", address("0/0/9"))
        .unwrap();
    assert_eq!(groups.to_xml(), RENAME);

    groups
        .set_address("P-04EE-0_GA-3", address("0/1/9"))
        .unwrap();
    assert_eq!(groups.to_xml(), MOVE);
}

#[test]
fn a_gap_in_the_ids_is_not_filled() {
    let mut groups = open(DELETE, 15);
    groups.add_group(address("0/0/2"), "Neu1", None).unwrap();
    assert_eq!(groups.to_xml(), ADD_AFTER_DELETE);
    assert_eq!(groups.last_used_puid(), 16);
}

#[test]
fn the_number_of_a_deleted_address_is_not_used_again() {
    // ETS did the same: after deleting GA-4 the next address became GA-5.
    let mut groups = open(EXPORT, 17);
    let first = groups.add_group(address("0/0/3"), "a", None).unwrap();
    groups.remove_group(&first).unwrap();
    let second = groups.add_group(address("0/0/3"), "b", None).unwrap();
    assert_eq!(first, "P-04EE-0_GA-6");
    assert_eq!(second, "P-04EE-0_GA-7");
}

#[test]
fn edits_an_exported_project_without_other_changes() {
    let mut groups = open(EXPORT, 17);
    assert_eq!(groups.to_xml(), EXPORT);
    groups.remove_group("P-04EE-0_GA-5").unwrap();
    let line = EXPORT
        .split_inclusive('\n')
        .find(|line| line.contains("GA-5"))
        .unwrap();
    assert_eq!(groups.to_xml(), EXPORT.replace(line, ""));
}
