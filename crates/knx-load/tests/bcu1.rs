//! Loads the push button as a bus coupling unit 1. The expected order of the
//! telegrams comes from a recording of ETS 6.4.1 with another product, which is
//! not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{DEVICE, archive_with_changes, serve};
use knx_ip::{Direction, Tunnel, describe};
use knx_load::{Error, FullDownload, Job, jobs};
use knx_project::{GroupAddress, ProjectFile};
use knx_sim::{Shared, SimulatedDevice, Simulator, lock};

const BUTTON: &str = "P-0002-0_DI-1";
/// Errors of the application as cleared bits.
const RUN_ERROR: usize = 0x010D;
const COUNT: usize = 0x0116;
const OBJECTS: usize = 0x0150;
const SETTINGS: usize = 0x0180;

fn project(system_type: &str) -> ProjectFile {
    let program = include_str!("fixtures/program.xml");
    let part = |from: &str, to: &str| {
        let start = program.find(from).unwrap();
        let end = start + program[start..].find(to).unwrap();
        program[start..end].to_owned()
    };
    let mut data = [0; 256];
    data[0] = 0xFF;
    // This has to fit, and the application is another one.
    data[4..13].copy_from_slice(&[0x48, 1, 2, 3, 0xFB, 0, 0, 0, 0x31]);
    data[OBJECTS - 0x100..][..8].copy_from_slice(&[2, 0xCE, 0xD0, 0xFF, 0, 0xD1, 0xFF, 0]);
    data[0x80..0x90].copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    let segment = format!(
        r#"<Code><AbsoluteSegment Id="M-00FA_A-AF02-01-0000_AS-0100" Address="256" Size="256"><Data>{}</Data></AbsoluteSegment>"#,
        STANDARD.encode(data)
    );
    let mut changes = vec![
        (part("<Code>", "</Code>"), segment),
        (
            part("<LoadProcedures>", "</LoadProcedures>"),
            "<LoadProcedures>".into(),
        ),
        ("MV-0705".into(), system_type.into()),
        ("ProductProcedure".into(), "DefaultProcedure".into()),
        (
            r#"ApplicationVersion="1""#.into(),
            r#"ApplicationVersion="1" DynamicTableManagement="true""#.into(),
        ),
        // Room for 8 links: one byte and two for each of them.
        (
            r#"_AS-4000" Offset="0""#.into(),
            r#"_AS-0100" Offset="22""#.into(),
        ),
        (
            r#"_AS-4201" Offset="0""#.into(),
            r#"_AS-0100" Offset="41""#.into(),
        ),
        (
            r#"_AS-4400" Offset="0""#.into(),
            r#"_AS-0100" Offset="80""#.into(),
        ),
    ];
    for offset in [0, 3, 4, 5, 8] {
        changes.push((
            format!(r#"_AS-5004" Offset="{offset}""#),
            format!(r#"_AS-0100" Offset="{}""#, 128 + offset),
        ));
    }
    let changes: Vec<_> = changes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap()
}

fn empty(system_type: u16) -> Shared {
    let mut device = SimulatedDevice::new(DEVICE, system_type);
    device.memory[0x0104] = 0xFA;
    device.memory[0x010C] = 0x31;
    device.memory[0x0117..0x0119].copy_from_slice(&[0x11, 0x05]);
    device.memory[0x00CE] = 7;
    Simulator::new(device)
}

fn copy(project: &ProjectFile) -> ProjectFile {
    ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap()
}

fn link(project: &mut ProjectFile, addresses: &[&str]) {
    let groups = project.groups_mut();
    groups.add_main_group(1, "Lights").unwrap();
    groups.add_middle_group(1, 2, "Upstairs").unwrap();
    for text in addresses {
        let groups = project.groups_mut();
        let address = GroupAddress::parse(text, groups.style()).unwrap();
        let group = groups.add_group(address, "Light", None).unwrap();
        project.add_link(BUTTON, "O-0_R-0", &group).unwrap();
    }
}

fn full(project: &ProjectFile) -> FullDownload {
    FullDownload::new(&project.device_image(BUTTON).unwrap()).unwrap()
}

fn both(new: &ProjectFile, old: &ProjectFile) -> (Job, Job) {
    let state = |project: &ProjectFile| {
        let device = project.device(BUTTON, "en").unwrap();
        (device, project.device_image(BUTTON).unwrap())
    };
    let (new, old) = (state(new), state(old));
    jobs((&new.0, &new.1), (&old.0, &old.1)).unwrap()
}

fn sent(tunnel: &Tunnel, start: usize) -> Vec<String> {
    let sent = tunnel.recording()[start..].iter();
    let sent = sent.filter(|telegram| telegram.direction == Direction::Sent);
    let sent = sent.map(|telegram| describe(&telegram.cemi).replacen("1.1.5 ", "", 1));
    sent.filter(|text| text.contains("Write") || text == "Restart")
        .collect()
}

#[test]
fn loads_a_new_device_and_changes_it() {
    let simulator = empty(0x0012);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let first = project("MV-0012");
    full(&first).program(&mut tunnel).unwrap();
    {
        let device = &lock(&simulator).device;
        let memory = &device.memory;
        // The hardware and the address of the device stay as they are.
        assert_eq!(
            memory[0x0104..0x010E],
            [0xFA, 0xAF, 2, 1, 0xFB, 0, 0, 0, 0x31, 0xFF]
        );
        assert_eq!(memory[0x0111], 0x19);
        // No links: the objects are there without an address.
        assert_eq!(memory[COUNT..0x011E], [1, 0x11, 5, 2, 0xFE, 0, 0xFE, 1]);
        assert_eq!(
            memory[OBJECTS..][..8],
            [2, 0xCE, 0xD0, 0xE3, 0, 0xD1, 0xB3, 0]
        );
        assert_eq!(memory[SETTINGS..][..4], [0, 20, 2, 9]);
        assert_eq!(memory[0x00CE], 0);
        assert_eq!(device.restarts, 1);
    }

    let mut second = copy(&first);
    second.set_parameter(BUTTON, "P-3_R-3", "2", "en").unwrap();
    link(&mut second, &["1/2/3", "1/2/4"]);
    let (job, old) = both(&second, &first);
    let before = old.read(&mut tunnel).unwrap();
    assert_eq!(old.unexpected(&before), []);
    let start = tunnel.recording().len();
    job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(
        sent(&tunnel, start),
        [
            "MemoryWrite 0x010D (1) 00",
            "MemoryWrite 0x0116 (1) 01",
            "MemoryWrite 0x0111 (1) 1D",
            "MemoryWrite 0x0119 (4) 0A 03 0A 04",
            "MemoryWrite 0x011D (4) 02 01 00 02",
            "MemoryWrite 0x0153 (1) E7",
            "MemoryWrite 0x0183 (1) 29",
            "MemoryWrite 0x0116 (1) 03",
            "MemoryWrite 0x010D (1) FF",
            "Restart",
        ]
    );

    // Only a setting changes, and the links stay.
    let mut third = copy(&second);
    third.set_parameter(BUTTON, "P-3_R-3", "7", "en").unwrap();
    let (job, old) = both(&third, &second);
    let before = old.read(&mut tunnel).unwrap();
    job.program(&mut tunnel, &before, &mut false).unwrap();
    let memory = &lock(&simulator).device.memory;
    assert_eq!((memory[COUNT], memory[SETTINGS + 3]), (3, 0x79));
}

#[test]
fn finishes_an_interrupted_change() {
    let simulator = empty(0x0012);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut first = project("MV-0012");
    link(&mut first, &["1/2/3"]);
    full(&first).program(&mut tunnel).unwrap();
    let mut second = copy(&first);
    second.set_parameter(BUTTON, "P-3_R-3", "2", "en").unwrap();
    let (job, old) = both(&second, &first);
    let before = old.read(&mut tunnel).unwrap();
    {
        let memory = &mut lock(&simulator).device.memory;
        (memory[RUN_ERROR], memory[COUNT]) = (0, 1);
    }
    assert!(matches!(job.read(&mut tunnel), Err(Error::NotLoaded(_))));
    job.program(&mut tunnel, &before, &mut true).unwrap();
    let memory = &lock(&simulator).device.memory;
    assert_eq!((memory[RUN_ERROR], memory[COUNT]), (0xFF, 2));
    assert_eq!(memory[SETTINGS + 3], 0x29);
}

#[test]
fn checks_the_device() {
    // A newer device fits, an older one does not.
    let old = full(&project("MV-0010"));
    let new = full(&project("MV-0012"));
    let simulator = empty(0x0011);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    old.check(&mut tunnel).unwrap();
    let refused = |result: Result<(), Error>| {
        assert!(
            matches!(result, Err(Error::WrongDevice { .. })),
            "{result:?}"
        );
    };
    refused(new.program(&mut tunnel));
    // Another hardware, and another manufacturer.
    for address in [0x010C, 0x0104] {
        lock(&simulator).device.memory[address] = 9;
        refused(old.program(&mut tunnel));
    }
    assert_eq!(lock(&simulator).device.restarts, 0);
}

#[test]
fn another_application_is_not_overwritten() {
    let simulator = empty(0x0012);
    {
        let memory = &mut lock(&simulator).device.memory;
        memory[0x0105..0x0108].copy_from_slice(&[1, 2, 3]);
        memory[RUN_ERROR] = 0xFF;
    }
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let result = full(&project("MV-0012")).program(&mut tunnel);
    assert!(matches!(result, Err(Error::AlreadyLoaded)), "{result:?}");
}
