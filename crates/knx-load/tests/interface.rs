//! Programs a made-up interface of system type 0x0012 on the simulated bus. The
//! expected order of the telegrams comes from a recording of ETS 6.4.1 with
//! another product, which is not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{DEVICE, archive_with_changes, serve, serve_cut};
use knx_ip::{Direction, Tunnel, describe};
use knx_load::{Error, FullDownload, Job, jobs};
use knx_project::ProjectFile;
use knx_sim::{Shared, SimulatedDevice, Simulator, lock};

const DEVICE_ID: &str = "P-0002-0_DI-1";
/// Where the settings of the made-up product start in the memory.
const SETTINGS: usize = 0x0180;

/// The button of the other tests with the memory of an interface.
fn changed(more: &[(&str, &str)]) -> ProjectFile {
    let program = include_str!("fixtures/program.xml");
    let part = |from: &str, to: &str| {
        let start = program.find(from).unwrap();
        let end = start + program[start..].find(to).unwrap();
        program[start..end].to_owned()
    };
    let mut data = [0; 256];
    data[12] = 0xAD;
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
        ("MV-0705".into(), "MV-0012".into()),
        ("ProductProcedure".into(), "DefaultProcedure".into()),
        (r#"MaxEntries="8""#.into(), r#"MaxEntries="0""#.into()),
        (
            r#"DownloadInvisibleParameters="Background""#.into(),
            r#"DownloadInvisibleParameters="Background" SupportsExtendedMemoryServices="true""#
                .into(),
        ),
    ];
    for offset in [0, 3, 4, 5, 8] {
        changes.push((
            format!(r#"_AS-5004" Offset="{offset}""#),
            format!(r#"_AS-0100" Offset="{}""#, 128 + offset),
        ));
    }
    changes.extend(more.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())));
    let changes: Vec<_> = changes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap()
}

fn blue() -> ProjectFile {
    let mut project = changed(&[]);
    project
        .set_parameter(DEVICE_ID, "P-3_R-3", "2", "en")
        .unwrap();
    project
}

fn job(old: &ProjectFile, new: &ProjectFile) -> Job {
    let state = |project: &ProjectFile| {
        let device = project.device(DEVICE_ID, "en").unwrap();
        (device, project.device_image(DEVICE_ID).unwrap())
    };
    let (old, new) = (state(old), state(new));
    jobs((&new.0, &new.1), (&old.0, &old.1)).unwrap().0
}

/// It has the settings of the project before the change.
fn device() -> Shared {
    let mut device = SimulatedDevice::new(DEVICE, 0x0012);
    device.memory[0x0104..0x010E].copy_from_slice(&[0xFA, 0xAF, 2, 1, 0, 0, 0, 0, 0xAD, 0xFF]);
    device.memory[0x0116] = 1;
    device.memory[SETTINGS..][..4].copy_from_slice(&[0, 0x14, 0, 9]);
    device.memory[0x00CE..0x00E0].fill(7);
    Simulator::new(device)
}

#[test]
fn writes_the_settings() {
    let simulator = device();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = job(&changed(&[]), &blue());
    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(job.changes(&before).len(), 1);
    let already_sent = tunnel.recording().len();
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);
    let sent = tunnel.recording()[already_sent..].iter();
    let sent = sent
        .filter(|telegram| telegram.direction == Direction::Sent)
        .map(|telegram| describe(&telegram.cemi));
    let sent = sent.filter_map(|text| Some(text.split_once("MemoryWrite 0x")?.1.to_owned()));
    let zeros = "00 00 00 00 00 00 00 00 00";
    assert_eq!(
        sent.collect::<Vec<_>>(),
        [
            "00010D (1) 00".to_owned(),
            "000116 (1) 01".to_owned(),
            "000180 (2) 00 14".to_owned(),
            "000183 (3) 29 00 00".to_owned(),
            "000188 (3) 00 00 00".to_owned(),
            format!("0000CE (9) {zeros}"),
            format!("0000D7 (9) {zeros}"),
            "000116 (1) 01".to_owned(),
            "00010D (1) FF".to_owned(),
        ]
    );
    assert_eq!(lock(&simulator).device.restarts, 1);
}

#[test]
fn a_lost_connection_can_be_repeated() {
    let job = job(&changed(&[]), &blue());
    let mut interrupted = 0;
    for limit in (60..260).step_by(60) {
        let simulator = device();
        let direct = serve(&simulator);
        let before = job.read(&mut Tunnel::connect(direct).unwrap()).unwrap();
        let mut started = false;
        {
            let mut tunnel = Tunnel::connect(serve_cut(&simulator, limit).address).unwrap();
            let result = job.program(&mut tunnel, &before, &mut started);
            interrupted += usize::from(result.is_err() && started);
        }
        let mut tunnel = Tunnel::connect(direct).unwrap();
        let after = job.program(&mut tunnel, &before, &mut started).unwrap();
        assert_eq!(job.changes(&after), [], "{limit}");
        assert_eq!(lock(&simulator).device.memory[0x010D], 0xFF, "{limit}");
    }
    assert!(interrupted > 0);
}

#[test]
fn refuses_the_interface_that_is_in_use_and_other_devices() {
    let simulator = device();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut image = blue().device_image(DEVICE_ID).unwrap();
    let job = Job::new(&image).unwrap();
    for (address, value) in [(0x0104, 0x72), (0x0107, 2), (0x010C, 0)] {
        let old = std::mem::replace(&mut lock(&simulator).device.memory[address], value);
        let result = job.read(&mut tunnel);
        assert!(
            matches!(result, Err(Error::WrongDevice { .. })),
            "{result:?}"
        );
        lock(&simulator).device.memory[address] = old;
    }
    lock(&simulator).device.memory[0x0105..0x0108].fill(0);
    let result = job.read(&mut tunnel);
    assert!(matches!(result, Err(Error::NotLoaded(0))), "{result:?}");

    // The address of the simulated interface itself.
    image.address = "15.15.250".into();
    let sent = tunnel.recording().len();
    let result = Job::new(&image).unwrap().read(&mut tunnel);
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("the interface that KnxCraft uses"),
        "{error}"
    );
    assert_eq!(tunnel.recording().len(), sent);
}

#[test]
fn only_settings_of_interfaces_are_supported() {
    let image = |changes: &[(&str, &str)]| changed(changes).device_image(DEVICE_ID).unwrap();
    let new = FullDownload::new(&image(&[]));
    assert!(matches!(new, Err(Error::Unsupported(_))), "{new:?}");
    for change in [
        (r#"MaxEntries="0""#, r#"MaxEntries="8""#),
        (r#" SupportsExtendedMemoryServices="true""#, ""),
        ("DefaultProcedure", "ProductProcedure"),
    ] {
        let result = Job::new(&image(&[change]));
        assert!(matches!(result, Err(Error::Unsupported(_))), "{change:?}");
    }
}
