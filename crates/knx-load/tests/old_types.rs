//! Loads the push button as a device of the system types 0x0701, 0x0020, 0x0021 and
//! 0x0025. The
//! expected order of the telegrams comes from recordings of ETS 6.4.1 with other
//! products, which are not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use common::{DEVICE, archive_with_changes, button, serve};
use knx_ip::{Direction, Tunnel, describe};
use knx_load::{Error, FullDownload, Job, jobs};
use knx_project::{GroupAddress, ProjectFile};
use knx_sim::{LOADED, Shared, SimulatedDevice, UNLOADED, lock};

const BUTTON: &str = "P-0002-0_DI-1";
const SWITCH: &str = "O-0_R-0";
/// The tables for the links are next to each other.
const DYNAMIC: [(&str, &str); 6] = [
    (
        "Address=\"16897\" Size=\"17\" />",
        "Address=\"16401\" Size=\"17\" />",
    ),
    (
        "LsmIdx=\"2\" SegType=\"0\" Address=\"16897\"",
        "LsmIdx=\"2\" SegType=\"0\" Address=\"16401\"",
    ),
    (
        "LsmIdx=\"2\" Address=\"16897\"",
        "LsmIdx=\"2\" Address=\"16401\"",
    ),
    (
        "<LdCtrlCompareProp ObjIdx=\"0\" PropId=\"78\" InlineData=\"000000000A0100000000\" />",
        "",
    ),
    (
        "<LdCtrlRestart />",
        "<LdCtrlRestart /><LdCtrlTaskSegment LsmIdx=\"5\" Address=\"17408\" />",
    ),
    (
        "ApplicationVersion=\"1\"",
        "ApplicationVersion=\"1\" DynamicTableManagement=\"true\"",
    ),
];
const SYSTEM_701: [(&str, &str); 1] = [("MV-0705", "MV-0701")];
const BCU_2: [(&str, &str); 6] = [
    ("MV-0705", "MV-0021"),
    // The head of the program. The mask leaves out what ETS fills in.
    (
        "_AS-5000\" Address=\"20480\" Size=\"4\"><Data>AAAAAA==</Data>",
        "_AS-5000\" Address=\"256\" Size=\"22\"><Data>/wAAAAAAAAAAAP//AAAAAAAAAAAAAA==</Data><Mask>/wAAAAAAAAAAAP///wAAAAAAAAAAAA==</Mask>",
    ),
    (
        "Address=\"20480\" Size=\"4\"",
        "Address=\"256\" Size=\"22\"",
    ),
    // Objects with short pointers, not at the start.
    ("AwcABxDfAAcR3wAAAAAAAA==", "AAAAAAPOEPcAEf8AAAAAAA=="),
    ("_AS-4400\" Offset=\"0\"", "_AS-4400\" Offset=\"4\""),
    (
        "<LdCtrlConnect />",
        "<LdCtrlConnect /><LdCtrlWriteProp ObjIdx=\"0\" PropId=\"8\" InlineData=\"0000\" />",
    ),
];
/// The lock object is visible.
const LOCK: (&str, &str) = ("PT-YesNo\" Value=\"0\"", "PT-YesNo\" Value=\"1\"");

fn project(changes: &[(&str, &str)]) -> ProjectFile {
    let changes = [&DYNAMIC[..], changes].concat();
    ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap()
}

fn empty(mask_version: u16) -> Shared {
    let simulator = button();
    let mut device = SimulatedDevice::new(DEVICE, mask_version);
    device.load_states = [UNLOADED; 5];
    device.properties.insert((0, 12), vec![0x00, 0xFA]);
    device.properties.insert((0, 8), vec![0; 10]);
    lock(&simulator).device = device;
    simulator
}

fn link(project: &mut ProjectFile, object: &str, addresses: &[&str]) {
    let groups = project.groups_mut();
    groups.add_main_group(1, "Lights").unwrap();
    groups.add_middle_group(1, 2, "Upstairs").unwrap();
    for text in addresses {
        let groups = project.groups_mut();
        let address = GroupAddress::parse(text, groups.style()).unwrap();
        let group = groups.add_group(address, "Light", None).unwrap();
        project.add_link(BUTTON, object, &group).unwrap();
    }
}

fn full(project: &ProjectFile) -> Result<FullDownload, Error> {
    FullDownload::new(&project.device_image(BUTTON).unwrap())
}

/// Brings the difference between two projects into the device.
fn update(new: &ProjectFile, old: &ProjectFile, tunnel: &mut Tunnel) -> Job {
    let state = |project: &ProjectFile| {
        let device = project.device(BUTTON, "en").unwrap();
        (device, project.device_image(BUTTON).unwrap())
    };
    let (new, old) = (state(new), state(old));
    let (job, old_job) = jobs((&new.0, &new.1), (&old.0, &old.1)).unwrap();
    let before = old_job.read(tunnel).unwrap();
    assert_eq!(old_job.unexpected(&before), []);
    job.program(tunnel, &before, &mut false).unwrap();
    job
}

/// All that changes the device.
fn sent(tunnel: &Tunnel, start: usize) -> Vec<String> {
    let sent = tunnel.recording()[start..].iter();
    let sent = sent.filter(|telegram| telegram.direction == Direction::Sent);
    let sent = sent.map(|telegram| describe(&telegram.cemi).replacen("1.1.5 ", "", 1));
    sent.filter(|text| text.contains("Write") || text == "Restart")
        .collect()
}

#[test]
fn loads_0701_through_its_memory() {
    let simulator = empty(0x0701);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut project = project(&SYSTEM_701);
    full(&project).unwrap().program(&mut tunnel).unwrap();
    {
        let device = &lock(&simulator).device;
        assert_eq!(device.load_states[..4], [LOADED, LOADED, LOADED, UNLOADED]);
        assert_eq!(device.memory[0x4000], 1);
        assert_eq!(device.memory[0x5004..0x5008], [0, 20, 2, 9]);
    }

    let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    link(&mut project, SWITCH, &["1/2/3"]);
    let start = tunnel.recording().len();
    update(&project, &old, &mut tunnel);
    let event = |head: &str| format!("MemoryWrite 0x0104 (11) {head}{}", " 00".repeat(10));
    assert_eq!(
        sent(&tunnel, start),
        [
            event("14"),
            event("24"),
            event("11"),
            // Only as long as the table.
            "MemoryWrite 0x0104 (11) 13 00 00 40 00 00 05 FF 03 80 00".to_owned(),
            "MemoryWrite 0x4000 (1) 02".to_owned(),
            "MemoryWrite 0x4003 (2) 0A 03".to_owned(),
            "MemoryWrite 0x0104 (11) 13 02 00 40 00 00 00 FA AF 02 01".to_owned(),
            event("12"),
            event("21"),
            // The rest is for the second table, which has moved.
            "MemoryWrite 0x0104 (11) 23 00 00 40 05 00 1D FF 03 80 00".to_owned(),
            "MemoryWrite 0x4005 (3) 01 01 00".to_owned(),
            "MemoryWrite 0x0104 (11) 23 02 00 40 05 00 00 FA AF 02 01".to_owned(),
            event("22"),
            event("31"),
            "MemoryWrite 0x4400 (11) 02 07 00 07 10 47 00 07 11 DB 00".to_owned(),
            event("32"),
            "Restart".to_owned(),
        ]
    );
    // Back again, so the second table moves over the first one.
    update(&old, &project, &mut tunnel);
    let device = &lock(&simulator).device;
    assert_eq!((device.memory[0x4000], device.memory[0x4003]), (1, 0));
}

#[test]
fn loads_a_bus_coupling_unit_2() {
    let simulator = empty(0x0021);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let changes = [&BCU_2[..], &[LOCK]].concat();
    let mut project = project(&changes);
    full(&project).unwrap().program(&mut tunnel).unwrap();
    {
        let device = &lock(&simulator).device;
        assert_eq!(device.load_states[..4], [LOADED, LOADED, LOADED, UNLOADED]);
        // One byte stays free between the tables.
        assert_eq!(device.memory[0x4004..0x4009], [2, 0xFE, 0, 0xFE, 1]);
        assert_eq!(device.memory[0x0100..0x0104], [0xFF, 0, 0, 0x00]);
        assert_eq!(device.memory[0x0104..0x0108], [0xFA, 0xAF, 0x02, 0x01]);
        assert_eq!(device.memory[0x0111], 0x04);
    }

    let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    link(&mut project, SWITCH, &["1/2/3"]);
    let start = tunnel.recording().len();
    update(&project, &old, &mut tunnel);
    let sent = sent(&tunnel, start);
    let memory: Vec<_> = sent
        .iter()
        .filter(|text| text.starts_with("Memory"))
        .collect();
    assert_eq!(
        memory,
        [
            "MemoryWrite 0x4000 (1) 02",
            "MemoryWrite 0x4003 (2) 0A 03",
            "MemoryWrite 0x4006 (5) 02 01 00 FE 01",
            "MemoryWrite 0x4404 (8) 02 CE 10 67 00 11 33 00",
            "MemoryWrite 0x0111 (1) 06",
        ]
    );
    assert_eq!(
        sent[0],
        "PropertyWrite object 0 property 8 start 1 count 1 00 00"
    );
}

#[test]
fn loads_what_the_product_has_after_its_tables() {
    let types = [("MV-0021", "MV-0025")];
    let longer = [
        (
            "Address=\"16401\" Size=\"17\" Access",
            "Address=\"16401\" Size=\"18\" Access",
        ),
        (
            "Address=\"16401\" Size=\"17\" />",
            "Address=\"16401\" Size=\"18\"><Data>AAAAAAAAAAAAAAAAAAAAAAD/</Data>MASK</AbsoluteSegment>",
        ),
    ];
    // The program head is loaded before the objects.
    let order = [
        ("Address=\"17408\" Size=\"16\" Access", "FIRST"),
        (
            "Address=\"256\" Size=\"22\" Access",
            "Address=\"17408\" Size=\"16\" Access",
        ),
        ("FIRST", "Address=\"256\" Size=\"22\" Access"),
    ];
    // Only with a mask, the product can say that this byte does not matter.
    let masks = [("", true), ("<Mask>//////////////////////8A</Mask>", false)];
    for (mask, is_loaded) in masks {
        let simulator = empty(0x0025);
        let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
        let mask = [("MASK", mask)];
        let changes = [&BCU_2[..], &types, &longer, &mask, &order].concat();
        let mut project = project(&changes);
        full(&project).unwrap().program(&mut tunnel).unwrap();
        let last = "MemoryWrite 0x4022 (1) FF".to_owned();
        assert_eq!(sent(&tunnel, 0).contains(&last), is_loaded);

        let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
        link(&mut project, SWITCH, &["1/2/3"]);
        let start = tunnel.recording().len();
        update(&project, &old, &mut tunnel);
        let sent = sent(&tunnel, start);
        assert!(!sent.contains(&last));
        let place = |head: &str| sent.iter().position(|text| text.starts_with(head)).unwrap();
        assert!(place("MemoryWrite 0x0111") < place("MemoryWrite 0x44"));
    }
}

#[test]
fn only_a_newer_bus_coupling_unit_2_takes_an_older_program() {
    let accepts = |product: &'static str, device: u16| {
        let simulator = empty(device);
        let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
        let changes = [&BCU_2[1..], &[("MV-0705", product)]].concat();
        let result = full(&project(&changes)).unwrap().check(&mut tunnel);
        assert!(
            matches!(result, Ok(_) | Err(Error::WrongDevice { .. })),
            "{product} {device:04X}"
        );
        result.is_ok()
    };
    assert!(accepts("MV-0020", 0x0020));
    assert!(accepts("MV-0020", 0x0021));
    assert!(!accepts("MV-0021", 0x0020));
    assert!(!accepts("MV-0021", 0x0025));
    assert!(!accepts("MV-0025", 0x0021));
}

#[test]
fn several_addresses_for_objects_of_a_bus_coupling_unit_2() {
    let simulator = empty(0x0021);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let associations = |length: usize| {
        let device = &lock(&simulator).device;
        let start = 0x4000 + usize::from(device.memory[0x0111]);
        device.memory[start..start + length].to_vec()
    };
    // The lock object is hidden, so it takes the second address of the other one.
    let mut project = project(&BCU_2);
    link(&mut project, SWITCH, &["1/2/4", "1/2/3"]);
    full(&project).unwrap().program(&mut tunnel).unwrap();
    assert_eq!(associations(5), [2, 2, 0, 1, 0]);
    // It has the flags of the product, but it does not communicate.
    assert_eq!(
        lock(&simulator).device.memory[0x4409..0x440C],
        [0x11, 0x33, 0]
    );

    let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    let groups = project.groups_mut();
    let address = GroupAddress::parse("1/2/5", groups.style()).unwrap();
    let group = groups.add_group(address, "Light", None).unwrap();
    project.add_link(BUTTON, SWITCH, &group).unwrap();
    update(&project, &old, &mut tunnel);
    assert_eq!(associations(7), [3, 2, 0, 3, 0, 1, 0]);

    // Another order means the same, as long as the first position stays.
    let image = project.device_image(BUTTON).unwrap();
    let job = Job::with_links(&image, &image, false).unwrap();
    let change = |bytes: [u8; 7]| {
        let device = &mut lock(&simulator).device;
        let start = 0x4000 + usize::from(device.memory[0x0111]);
        device.memory[start..start + 7].copy_from_slice(&bytes);
    };
    change([3, 2, 0, 1, 0, 3, 0]);
    let memory = job.read(&mut tunnel).unwrap();
    assert_eq!(job.unexpected(&memory), []);
    change([3, 1, 0, 2, 0, 3, 0]);
    let memory = job.read(&mut tunnel).unwrap();
    assert_ne!(job.unexpected(&memory), []);
}

#[test]
fn another_manufacturer_is_refused() {
    let simulator = empty(0x0701);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let download = full(&project(&SYSTEM_701)).unwrap();
    // A device without this property was loaded by ETS too.
    lock(&simulator).device.properties.remove(&(0, 12));
    download.check(&mut tunnel).unwrap();
    let wrong = vec![0x00, 0x01];
    lock(&simulator).device.properties.insert((0, 12), wrong);
    let result = download.program(&mut tunnel);
    assert!(
        matches!(result, Err(Error::WrongDevice { .. })),
        "{result:?}"
    );
    assert_eq!(lock(&simulator).device.load_states, [UNLOADED; 5]);
}
