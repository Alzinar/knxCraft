//! Programs a made-up push button of system type 0x07B0 (System B) on the
//! simulated bus. The expected order of the telegrams comes from a recording of
//! ETS 6.4.1 with another product, which is not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use std::thread;

use common::{DEVICE, LOADED_MEMORY, archive_with_changes, serve, serve_cut};
use knx_ip::{Direction, Telegram, Tunnel, describe};
use knx_load::{Error, FullDownload, Job, jobs};
use knx_project::{GroupAddress, ProjectFile};
use knx_sim::{LOADED, Shared, SimulatedDevice, Simulator, UNLOADED, lock};

const BUTTON: &str = "P-0002-0_DI-1";
/// Where the simulated device has the settings.
const SETTINGS: usize = 0x1_0000;

/// The button of the other tests as a product of System B.
fn changed(more: &[(&str, &str)]) -> ProjectFile {
    let id = "M-00FA_A-AF02-01-0000";
    let place = |name: &str| format!(r#"CodeSegment="{id}_AS-{name}" Offset="0""#);
    let start = r#"<AbsoluteSegment Id="M-00FA_A-AF02-01-0000_AS-"#;
    let segment = |name: &str, rest: &str| format!(r#"{start}{name}" Address="{rest}"#);
    let steps = r#"<LoadProcedures><LoadProcedure MergeId="2">
        <LdCtrlRelSegment LsmIdx="4" Size="16" Mode="1" Fill="255" AppliesTo="full" />
        <LdCtrlRelSegment LsmIdx="4" Size="16" Mode="0" Fill="255" AppliesTo="par" />
        <LdCtrlWriteProp ObjIdx="4" PropId="27" InlineData="00000008003200000000" />
        <LdCtrlWriteProp ObjIdx="4" PropId="27" StartElement="2" InlineData="00000008013200000000" />
        </LoadProcedure><LoadProcedure MergeId="4">
        <LdCtrlWriteRelMem ObjIdx="4" Offset="0" Size="16" Verify="true" AppliesTo="full,par" />
        </LoadProcedure><LoadProcedure MergeId="7">
        <LdCtrlLoadImageProp ObjIdx="4" PropId="27" Count="2" />
        </LoadProcedure>"#;
    let program = include_str!("fixtures/program.xml");
    let from = program.find("<LoadProcedures>").unwrap();
    let to = program.find("</LoadProcedures>").unwrap();
    let mut changes = vec![
        // All that is only about the fixed places.
        (program[from..to].to_owned(), steps.to_owned()),
        ("MV-0705".into(), "MV-07B0".into()),
        ("ProductProcedure".into(), "MergedProcedure".into()),
        (
            segment(
                "5000",
                r#"20480" Size="4"><Data>AAAAAA==</Data></AbsoluteSegment>"#,
            ),
            String::new(),
        ),
        (segment("4000", r#"16384" Size="17" />"#), String::new()),
        (segment("4201", r#"16897" Size="17" />"#), String::new()),
        (
            segment(
                "4400",
                r#"17408" Size="16"><Data>AwcABxDfAAcR3wAAAAAAAA==</Data></AbsoluteSegment>"#,
            ),
            String::new(),
        ),
        (
            segment("5004", r#"20484" Size="16">"#),
            format!(
                r#"<RelativeSegment Id="{id}_AS-5004" Offset="0" Size="16" LoadStateMachine="4">"#
            ),
        ),
        // The product says nothing about the bytes 6, 7, 14 and 15.
        (
            "</AbsoluteSegment>".into(),
            "<Mask>////////AAD///////8AAA==</Mask></RelativeSegment>".into(),
        ),
        (place("4000"), String::new()),
        (place("4201"), String::new()),
        (place("4400"), String::new()),
        // The objects count from 1.
        (r#"Number="1""#.into(), r#"Number="2""#.into()),
        (
            r#"Number="0""#.into(),
            r#"Number="1" ReadOnInitFlag="Enabled""#.into(),
        ),
        (
            "<Parameters>".into(),
            format!(
                r#"<Parameters><Parameter Id="{id}_P-9" Name="Hardware" Text="" ParameterType="{id}_PT-Hardware" Access="None" Value="0"><Property ObjectIndex="0" PropertyId="78" Offset="0" BitOffset="0" /></Parameter>"#
            ),
        ),
        (
            "<ParameterTypes>".into(),
            format!(
                r#"<ParameterTypes><ParameterType Id="{id}_PT-Hardware" Name="Hardware"><TypeRestriction Base="BinaryValue" SizeInBit="48"><Enumeration Id="{id}_PT-Hardware_EN-0" Text="000000000A01" Value="0" BinaryValue="AAAAAAoB" /></TypeRestriction></ParameterType>"#
            ),
        ),
    ];
    changes.extend(more.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())));
    let changes: Vec<_> = changes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap()
}

fn open() -> ProjectFile {
    changed(&[])
}

/// The lock object, which has two addresses, and the switch, which sends to one
/// of them.
fn linked() -> ProjectFile {
    let mut project = open();
    let groups = project.groups_mut();
    groups.add_main_group(1, "Lights").unwrap();
    groups.add_middle_group(1, 2, "Upstairs").unwrap();
    // Not in the order of the addresses.
    let ids = ["1/2/4", "1/2/3"].map(|text| {
        let address = GroupAddress::parse(text, groups.style()).unwrap();
        groups.add_group(address, text, None).unwrap()
    });
    project.set_parameter(BUTTON, "P-4_R-4", "1", "en").unwrap();
    project.add_link(BUTTON, "O-1_R-1", &ids[0]).unwrap();
    project.add_link(BUTTON, "O-1_R-1", &ids[1]).unwrap();
    project.add_link(BUTTON, "O-0_R-0", &ids[1]).unwrap();
    project
}

/// The jobs for the new and the old state.
fn both_jobs(old: &ProjectFile, new: &ProjectFile) -> (Job, Job) {
    let state = |project: &ProjectFile| {
        let device = project.device(BUTTON, "en").unwrap();
        (device, project.device_image(BUTTON).unwrap())
    };
    let (old, new) = (state(old), state(new));
    jobs((&new.0, &new.1), (&old.0, &old.1)).unwrap()
}

fn button() -> Shared {
    let mut device = SimulatedDevice::new(DEVICE, 0x07B0);
    device.reserved = [2, 2, 6, 16, 0];
    device.memory[SETTINGS..][..16].copy_from_slice(&LOADED_MEMORY);
    // The tables without links. Something else comes after them.
    device.memory[0x4000..0x4004].copy_from_slice(&[0, 0, 9, 9]);
    device.memory[0x5000..0x5004].copy_from_slice(&[0, 0, 9, 9]);
    device.memory[0x6000..0x6006].copy_from_slice(&[0, 2, 0x63, 0, 0, 0]);
    for (key, value) in [
        ((0, 78), vec![0, 0, 0, 0, 0x0A, 0x01]),
        ((0, 12), vec![0x00, 0xFA]),
        ((4, 13), vec![0x00, 0xFA, 0xAF, 0x02, 0x01]),
    ] {
        device.properties.insert(key, value);
    }
    Simulator::new(device)
}

/// Everything that changes the device, and from where its memory starts.
fn written(sent: &[Telegram]) -> Vec<String> {
    let texts = sent
        .iter()
        .filter(|telegram| telegram.direction == Direction::Sent)
        .map(|telegram| describe(&telegram.cemi));
    let texts = texts.map(|text| text.split_once(' ').unwrap().1.to_owned());
    texts
        .filter(|t| t.contains("Write") || t.contains("Read object") && t.contains("property 7 "))
        .collect()
}

fn control(object: u8, value: &str) -> String {
    format!("PropertyWrite object {object} property 5 start 1 count 1 {value}")
}

fn event(object: u8, event: &str) -> String {
    control(object, &format!("{event}{}", " 00".repeat(9)))
}

fn pointer(object: u8) -> String {
    format!("PropertyRead object {object} property 7 start 1 count 1")
}

#[test]
fn writes_only_the_settings_that_change() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut blue = open();
    blue.set_parameter(BUTTON, "P-3_R-3", "2", "en").unwrap();
    let (job, old_job) = both_jobs(&open(), &blue);
    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(old_job.unexpected(&before), []);
    let changes = job.changes(&before);
    assert_eq!(changes.len(), 1);
    assert_eq!(knx_load::format_place(changes[0].address), "4:0x0003");
    assert_eq!(job.bytes_written(&before), 1);

    let already_sent = tunnel.recording().len();
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);
    let mut expected = LOADED_MEMORY;
    expected[3] = 0x29;
    assert_eq!(lock(&simulator).device.memory[SETTINGS..][..16], expected);
    let part = |start: u8, value: &str| {
        format!("PropertyWrite object 4 property 27 start {start} count 1 {value}")
    };
    let sent = written(&tunnel.recording()[already_sent..]);
    // The first and the last connection only read.
    assert_eq!(
        sent[1..sent.len() - 1],
        [
            pointer(4),
            event(4, "04"),
            event(4, "01"),
            control(4, "03 0B 00 00 00 10 00 FF 00 00"),
            part(1, "00 00 00 08 00 32 00 00"),
            part(2, "00 00 00 08 01 32 00 00"),
            pointer(4),
            "PropertyWrite object 0 property 14 start 1 count 1 04".to_owned(),
            "UserMemoryWrite 0x10003 (1) 29".to_owned(),
            "PropertyWrite object 4 property 13 start 1 count 1 00 FA AF 02 01".to_owned(),
            event(4, "02"),
        ]
    );
}

#[test]
fn a_device_may_not_say_how_long_its_telegrams_are() {
    let simulator = button();
    lock(&simulator).device.properties.remove(&(0, 56));
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let (job, _) = both_jobs(&open(), &linked());
    let before = job.read(&mut tunnel).unwrap();
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);

    // One that takes less than what is sent is still refused.
    let short = vec![0, 14];
    lock(&simulator).device.properties.insert((0, 56), short);
    assert!(matches!(
        job.read(&mut tunnel),
        Err(Error::Unsupported(what)) if what == "short telegrams"
    ));
}

#[test]
fn links_have_tables_with_two_bytes() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let (job, old_job) = both_jobs(&open(), &linked());
    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(old_job.unexpected(&before), []);
    let already_sent = tunnel.recording().len();
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);
    let sent = written(&tunnel.recording()[already_sent..]);
    let sent: Vec<_> = sent
        .into_iter()
        .filter(|t| {
            t.contains("MemoryWrite") || t.contains("03 0B") || t.contains("5 start 1 count 1 04")
        })
        .collect();
    assert_eq!(
        sent,
        [
            event(4, "04"),
            event(3, "04"),
            event(2, "04"),
            event(1, "04"),
            control(4, "03 0B 00 00 00 10 00 FF 00 00"),
            control(3, "03 0B 00 00 00 06 00 00 00 00"),
            control(1, "03 0B 00 00 00 06 00 00 00 00"),
            control(2, "03 0B 00 00 00 0E 00 00 00 00"),
            "UserMemoryWrite 0x10004 (2) 01 4D".to_owned(),
            // The switch reads its value after a start.
            "MemoryWrite 0x6002 (3) 67 00 17".to_owned(),
            // First the address that each object sends to.
            "MemoryWrite 0x5000 (12) 00 03 00 01 00 01 00 02 00 02 00 01".to_owned(),
            "MemoryWrite 0x500C (2) 00 02".to_owned(),
            "MemoryWrite 0x4000 (6) 00 02 0A 03 0A 04".to_owned(),
        ]
    );

    // Back again. The memory after the shorter tables does not count.
    let (job, old_job) = both_jobs(&linked(), &open());
    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(old_job.unexpected(&before), []);
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);
    assert_eq!(lock(&simulator).device.reserved, [2, 2, 6, 16, 0]);
}

#[test]
fn leaves_out_what_stays_the_same() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let (job, _) = both_jobs(&open(), &linked());
    let before = job.read(&mut tunnel).unwrap();
    job.program(&mut tunnel, &before, &mut false).unwrap();
    // The lock keeps the address that it sends to and loses the other one, which
    // the switch still has. So the table of the objects stays the same. The one
    // of the addresses does too, but ETS always loads it with the associations.
    let mut fewer = linked();
    let device = fewer.device(BUTTON, "en").unwrap();
    let lock_object = device.objects.iter().find(|o| o.id == "O-1_R-1").unwrap();
    let group = lock_object.links[1].id.clone();
    fewer
        .groups_mut()
        .remove_link(BUTTON, "O-1_R-1", &group)
        .unwrap();
    let (job, _) = both_jobs(&linked(), &fewer);
    let before = job.read(&mut tunnel).unwrap();
    let already_sent = tunnel.recording().len();
    job.program(&mut tunnel, &before, &mut false).unwrap();
    let sent = written(&tunnel.recording()[already_sent..]);
    let unloaded: Vec<_> = sent
        .iter()
        .filter(|t| t.contains("count 1 04 00"))
        .collect();
    assert_eq!(unloaded, [&event(2, "04"), &event(1, "04")]);
}

#[test]
fn refuses_another_device() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let (job, _) = both_jobs(&open(), &linked());
    let mut read_with = |key: (u8, u8), value: Vec<u8>| {
        let old = lock(&simulator)
            .device
            .properties
            .insert(key, value)
            .unwrap();
        let result = job.read(&mut tunnel);
        lock(&simulator).device.properties.insert(key, old);
        result
    };
    for (key, value) in [
        ((0, 78), vec![0, 0, 0, 0, 0x0A, 0x02]),
        ((0, 12), vec![0, 1]),
        ((4, 13), vec![0x00, 0xFA, 0xAF, 0x02, 0x02]),
    ] {
        let result = read_with(key, value);
        assert!(
            matches!(result, Err(Error::WrongDevice { .. })),
            "{result:?}"
        );
    }
    lock(&simulator).device.load_states[0] = UNLOADED;
    let result = job.read(&mut tunnel);
    assert!(
        matches!(result, Err(Error::NotLoaded(UNLOADED))),
        "{result:?}"
    );
}

#[test]
fn unknown_forms_are_refused() {
    let refused = |project: ProjectFile| {
        Job::new(&project.device_image(BUTTON).unwrap())
            .unwrap_err()
            .to_string()
    };
    let other = refused(changed(&[(r#"PropertyId="78""#, r#"PropertyId="79""#)]));
    assert!(
        other.contains("a setting that is not in the memory"),
        "{other}"
    );
    // This would erase the application when only settings change.
    let other = refused(changed(&[(r#"Mode="0""#, r#"Mode="1""#)]));
    assert!(other.contains("LdCtrlRelSegment"), "{other}");
    let other = refused(changed(&[("LdCtrlLoadImageProp", "LdCtrlOther")]));
    assert!(other.contains("LdCtrlOther"), "{other}");
    let zero = changed(&[(r#"Number="2""#, r#"Number="0""#)]);
    let tables = Job::with_links(
        &linked_state(zero),
        &open().device_image(BUTTON).unwrap(),
        true,
    );
    assert!(tables.unwrap_err().to_string().contains("group object 0"));
    // Without this, it is not known how to load a new device.
    let changes = changed(&[(
        r#"Mode="1" Fill="255" AppliesTo="full""#,
        r#"Mode="0" Fill="255" AppliesTo="par""#,
    )]);
    let new = FullDownload::new(&changes.device_image(BUTTON).unwrap());
    assert!(matches!(new, Err(Error::Unsupported(_))));
}

fn linked_state(mut project: ProjectFile) -> knx_project::DeviceImage {
    project.set_parameter(BUTTON, "P-4_R-4", "1", "en").unwrap();
    project.device_image(BUTTON).unwrap()
}

#[test]
fn loads_a_new_device_completely() {
    let simulator = button();
    {
        let device = &mut lock(&simulator).device;
        device.load_states = [UNLOADED; 5];
        device.reserved = [0; 5];
        device.properties.insert((4, 13), vec![0; 5]);
    }
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let download = FullDownload::new(&linked().device_image(BUTTON).unwrap()).unwrap();
    download.check(&mut tunnel).unwrap();
    let already_sent = tunnel.recording().len();
    download.program(&mut tunnel).unwrap();
    let sent = written(&tunnel.recording()[already_sent..]);
    let start = [
        event(5, "04"),
        event(4, "04"),
        event(3, "04"),
        event(2, "04"),
        event(1, "04"),
    ];
    assert_eq!(sent[..5], start);
    assert_eq!(
        sent[5..7],
        [event(4, "01"), control(4, "03 0B 00 00 00 10 01 FF 00 00")]
    );
    {
        let device = &lock(&simulator).device;
        let mut expected = LOADED_MEMORY;
        expected[4..8].copy_from_slice(&[1, 77, 0xFF, 0xFF]);
        expected[14..].fill(0xFF);
        assert_eq!(device.memory[SETTINGS..][..16], expected);
        assert_eq!(device.memory[0x4000..0x4006], [0, 2, 0x0A, 3, 0x0A, 4]);
        assert_eq!(device.load_states[..4], [LOADED; 4]);
        assert_eq!(device.properties[&(4, 13)], [0x00, 0xFA, 0xAF, 0x02, 0x01]);
    }
    // It has exactly this content now, but not that of another project.
    download.check(&mut tunnel).unwrap();
    let other = FullDownload::new(&open().device_image(BUTTON).unwrap()).unwrap();
    assert!(matches!(
        other.check(&mut tunnel),
        Err(Error::AlreadyLoaded)
    ));
}

#[test]
fn newer_products_use_the_extended_memory_services() {
    let project = changed(&[(
        r#"<Options DownloadInvisibleParameters="Background" />"#,
        r#"<Options DownloadInvisibleParameters="Background" SupportsExtendedMemoryServices="true" />"#,
    )]);
    let simulator = button();
    lock(&simulator).device.load_states = [UNLOADED; 5];
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let download = FullDownload::new(&project.device_image(BUTTON).unwrap()).unwrap();
    download.program(&mut tunnel).unwrap();
    download.check(&mut tunnel).unwrap();
    let sent = written(tunnel.recording());
    let writes: Vec<_> = sent.iter().filter(|t| t.contains("MemoryWrite")).collect();
    assert_eq!(
        writes[..2],
        [
            "ExtendedMemoryWrite 0x010000 (6) 00 14 02 09 00 05",
            "ExtendedMemoryWrite 0x010008 (6) 08 09 0A 0B 0C 0D",
        ]
    );
    assert!(writes.iter().all(|t| t.starts_with("ExtendedMemoryWrite")));
    // No verify mode.
    assert!(!sent.iter().any(|t| t.contains("object 0 property 14")));
}

/// Loses the connection after so many datagrams, and repeats the job with a new
/// connection. Returns whether the first attempt has failed.
fn repeat_after_cut(limit: usize) -> bool {
    let (job, _) = both_jobs(&open(), &linked());
    let simulator = button();
    let direct = serve(&simulator);
    let before = job.read(&mut Tunnel::connect(direct).unwrap()).unwrap();
    let mut started = false;
    let has_failed = {
        let mut tunnel = Tunnel::connect(serve_cut(&simulator, limit).address).unwrap();
        job.program(&mut tunnel, &before, &mut started).is_err()
    };
    let mut tunnel = Tunnel::connect(direct).unwrap();
    let after = job.program(&mut tunnel, &before, &mut started);
    let after = after.unwrap_or_else(|again| panic!("{limit}: {again:?}"));
    assert_eq!(job.changes(&after), [], "{limit}");
    let device = &lock(&simulator).device;
    assert_eq!(device.load_states[..4], [LOADED; 4]);
    assert_eq!(device.memory[SETTINGS + 4..][..2], [1, 77]);
    has_failed
}

#[test]
fn a_lost_connection_can_be_repeated_everywhere() {
    let cut = {
        let (job, _) = both_jobs(&open(), &linked());
        let simulator = button();
        let before = job
            .read(&mut Tunnel::connect(serve(&simulator)).unwrap())
            .unwrap();
        let cut = serve_cut(&simulator, usize::MAX);
        let mut tunnel = Tunnel::connect(cut.address).unwrap();
        job.program(&mut tunnel, &before, &mut false).unwrap();
        cut
    };
    let states = cut.states.lock().unwrap().clone();
    let find = |test: &dyn Fn(&common::State) -> bool| states.iter().position(test).unwrap();
    let restart = find(&|state| state.2 == 1);
    let limits = [
        // The application is unloaded, then it is being loaded.
        find(&|state| state.0[3] == UNLOADED),
        find(&|state| state.0[..4] == [2; 4]),
        // The application is loaded, but the tables are not.
        find(&|state| state.0[..4] == [2, 2, 2, LOADED]),
        restart,
        states.len() - 20,
    ];
    let cuts = limits.map(|limit| thread::spawn(move || repeat_after_cut(limit)));
    for cut in cuts {
        assert!(cut.join().unwrap());
    }
}
