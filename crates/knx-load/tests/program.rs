//! Programs a made-up push button on the simulated bus. The expected order of
//! the telegrams comes from a recording of ETS 6.4.1 with another product,
//! which is not part of this repository.

mod common;

use common::{DEVICE, LOADED_MEMORY, START, button, project_archive, serve};
use knx_ip::{Direction, Tunnel, describe};
use knx_load::{Change, Error, Job};
use knx_project::{Error as ProjectError, ProjectFile};
use knx_sim::{LOADED, LOADING, Shared, UNLOADED, lock};

const BUTTON: &str = "P-0002-0_DI-1";

fn open() -> ProjectFile {
    ProjectFile::from_bytes(project_archive()).unwrap()
}

fn job(project: &ProjectFile) -> Job {
    Job::new(&project.device_image(BUTTON).unwrap()).unwrap()
}

fn blue() -> Job {
    let mut project = open();
    let edit = project
        .set_parameter(BUTTON, "P-3_R-3", "blue", "en")
        .unwrap();
    assert_eq!((edit.before.as_str(), edit.after.as_str()), ("Off", "Blue"));
    job(&project)
}

fn memory(simulator: &Shared) -> Vec<u8> {
    lock(simulator).device.memory[START..START + 16].to_vec()
}

#[test]
fn image_is_what_ets_would_load() {
    let project = open();
    let image = project.device_image(BUTTON).unwrap();
    assert_eq!(image.problems, Vec::<String>::new());
    assert_eq!(image.segments[1].data, LOADED_MEMORY);
    // Hidden settings and unions in full length belong to the settings.
    let is_setting: Vec<_> = image.segments[1].settings.iter().map(|m| *m != 0).collect();
    let expected: Vec<_> = (0..16)
        .map(|i| [0, 1, 3, 4, 5, 8, 9, 10].contains(&i))
        .collect();
    assert_eq!(is_setting, expected);
}

#[test]
fn settings_are_checked() {
    let mut project = open();
    let mut set = |id: &str, value: &str| project.set_parameter(BUTTON, id, value, "en");
    assert!(matches!(
        set("P-1_R-1", "0"),
        Err(ProjectError::InvalidValue { allowed, .. }) if allowed == "5..90"
    ));
    assert!(matches!(
        set("P-3_R-3", "Green"),
        Err(ProjectError::InvalidValue { .. })
    ));
    // The setting is hidden.
    assert!(matches!(
        set("P-5_R-5", "1"),
        Err(ProjectError::NotFound(_))
    ));
}

#[test]
fn programs_like_ets() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = blue();

    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(before[0].data, LOADED_MEMORY);
    let change = Change {
        address: START as u16 + 3,
        before: 0x09,
        after: 0x29,
    };
    assert_eq!(job.changes(&before), [change]);
    assert_eq!(memory(&simulator), LOADED_MEMORY);

    let already_sent = tunnel.recording().len();
    let after = job.program(&mut tunnel, &before).unwrap();
    let mut expected = LOADED_MEMORY;
    expected[3] = 0x29;
    assert_eq!(after[0].data, expected);
    assert_eq!(memory(&simulator), expected);
    assert_eq!(lock(&simulator).device.load_states[2], LOADED);
    assert_eq!(lock(&simulator).device.restarts, 1);

    let sent: Vec<String> = tunnel.recording()[already_sent..]
        .iter()
        .filter(|telegram| telegram.direction == Direction::Sent)
        .map(|telegram| describe(&telegram.cemi))
        .filter(|text| !text.contains(" Ack "))
        .collect();
    // The second connection writes. The others only read.
    let mut connections = sent.split(|text| text.ends_with(" Connect")).skip(2);
    let short: Vec<&str> = connections
        .next()
        .unwrap()
        .iter()
        .map(|text| text.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(
        short,
        [
            "DescriptorRead",
            "PropertyRead object 0 property 56 start 1 count 1",
            "Authorize",
            "PropertyRead object 0 property 11 start 1 count 1",
            "MemoryRead 0xB6EC (1)",
            "PropertyRead object 3 property 13 start 1 count 1",
            "MemoryRead 0xB6ED (1)",
            "PropertyRead object 0 property 12 start 1 count 1",
            "PropertyRead object 0 property 78 start 1 count 1",
            "PropertyRead object 0 property 78 start 1 count 1",
            "PropertyWrite object 3 property 5 start 1 count 1 01 00 00 00 00 00 00 00 00 00",
            "PropertyRead object 0 property 14 start 1 count 1",
            "PropertyWrite object 0 property 14 start 1 count 1 04",
            "MemoryWrite 0x5004 (2) 00 14",
            "MemoryWrite 0x5007 (3) 29 00 05",
            "MemoryWrite 0x500C (3) 08 09 0A",
            "PropertyWrite object 3 property 5 start 1 count 1 02 00 00 00 00 00 00 00 00 00",
            "Restart",
            "Disconnect",
        ]
    );
}

#[test]
fn refuses_unexpected_memory() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = blue();
    let before = job.read(&mut tunnel).unwrap();
    // Somebody else programs the device in the meantime.
    lock(&simulator).device.memory[START + 1] = 9;
    let changed = START as u16 + 1;
    assert!(matches!(
        job.program(&mut tunnel, &before),
        Err(Error::MemoryChanged(address)) if address == changed
    ));
    assert_eq!(lock(&simulator).device.restarts, 0);
    assert_eq!(lock(&simulator).device.load_states[2], LOADED);
}

#[test]
fn refuses_another_device() {
    for (key, value) in [
        ((3, 13), vec![0x00, 0xFA, 0xAF, 0x02, 0x02]),
        ((0, 12), vec![0x00, 0xFB]),
        ((0, 78), vec![0, 0, 0, 0, 0x0A, 0x02]),
    ] {
        let simulator = button();
        lock(&simulator).device.properties.insert(key, value);
        let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
        assert!(matches!(
            blue().read(&mut tunnel),
            Err(Error::WrongDevice { .. })
        ));
    }
    let simulator = button();
    lock(&simulator).device.load_states[2] = UNLOADED;
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    assert!(matches!(
        blue().read(&mut tunnel),
        Err(Error::NotLoaded(UNLOADED))
    ));
}

#[test]
fn finishes_an_interrupted_download() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = blue();
    let before = job.read(&mut tunnel).unwrap();
    {
        // The new content is there, but loading was not completed.
        let device = &mut lock(&simulator).device;
        device.load_states[2] = LOADING;
        device.memory[START + 3] = 0x29;
    }
    let after = job.program(&mut tunnel, &before).unwrap();
    assert_eq!(job.changes(&after), []);
    assert_eq!(lock(&simulator).device.load_states[2], LOADED);
}

#[test]
fn keys_of_tunnels_are_found_but_not_shown() {
    let tunnels = open().secure_tunnels("1.1.6").unwrap();
    assert_eq!(tunnels.len(), 1);
    assert_eq!(tunnels[0].number, 1);
    assert_eq!(tunnels[0].user_key, knx_ip::crypto::user_key("tunnel"));
    assert_eq!(
        tunnels[0].device_key,
        Some(knx_ip::crypto::device_key("device"))
    );
    assert_eq!(format!("{:?}", tunnels[0]), "SecureTunnel(1, ..)");
    assert!(!open().has_device_key());
    assert_eq!(DEVICE, 0x1105);
}
