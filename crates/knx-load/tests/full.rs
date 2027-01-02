//! Loads everything into a new, made-up push button on the simulated bus. The
//! expected order of the telegrams comes from a recording of ETS 6.4.1 with
//! another product, which is not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use std::thread;

use common::{
    DEVICE, LOADED_MEMORY, LOADED_TABLES, START, archive_with_changes, archive_with_program,
    button, serve, serve_cut,
};
use knx_ip::{Direction, Error as BusError, NO_ADDRESS, Tunnel, assign_address, describe};
use knx_load::{Error, FullDownload};
use knx_project::ProjectFile;
use knx_sim::{LOADED, LOADING, Shared, SimulatedDevice, UNLOADED, lock};

fn download() -> FullDownload {
    full(&common::project_archive()).unwrap()
}

fn full(archive: &[u8]) -> Result<FullDownload, Error> {
    let project = ProjectFile::from_bytes(archive.to_vec()).unwrap();
    FullDownload::new(&project.device_image("P-0002-0_DI-1").unwrap())
}

fn new_button() -> Shared {
    let simulator = button();
    {
        let device = &mut lock(&simulator).device;
        let mut empty = SimulatedDevice::empty(0x0705);
        for (key, value) in &device.properties {
            if key != &(3, 13) {
                empty.properties.insert(*key, value.clone());
            }
        }
        *device = empty;
    }
    simulator
}

#[test]
fn commissions_a_new_device() {
    let simulator = new_button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    assign_address(&mut tunnel, DEVICE).unwrap();
    {
        let device = &lock(&simulator).device;
        assert_eq!((device.address, device.programming_mode), (DEVICE, false));
    }
    let already_sent = tunnel.recording().len();
    download().program(&mut tunnel).unwrap();

    let control = |object: u8, value: &str| {
        format!("PropertyWrite object {object} property 5 start 1 count 1 {value}")
    };
    let event = |object: u8, event: &str| control(object, &format!("{event}{}", " 00".repeat(9)));
    let sent = tunnel.recording()[already_sent..].iter();
    let sent = sent.filter(|telegram| telegram.direction == Direction::Sent);
    let sent = sent.map(|telegram| describe(&telegram.cemi).replacen("1.1.5 ", "", 1));
    let sent: Vec<_> = sent
        .filter(|text| text.contains("Write") || text == "Restart")
        .collect();
    assert_eq!(
        sent,
        [
            event(1, "04"),
            event(2, "04"),
            event(3, "04"),
            event(1, "01"),
            control(1, "03 00 40 00 00 11 FF 03 80 00"),
            "PropertyWrite object 0 property 14 start 1 count 1 04".to_owned(),
            "MemoryWrite 0x4000 (1) 01".to_owned(),
            control(1, "03 02 40 00 00 00 FA AF 02 01"),
            event(1, "02"),
            event(2, "01"),
            control(2, "03 00 42 01 00 11 FF 03 80 00"),
            "MemoryWrite 0x4201 (1) 00".to_owned(),
            control(2, "03 02 42 01 00 00 FA AF 02 01"),
            event(2, "02"),
            event(3, "01"),
            // Working memory, which is only reserved.
            control(3, "03 00 07 00 00 3C 00 02 00 00"),
            control(3, "03 00 44 00 00 10 FF 03 80 00"),
            "MemoryWrite 0x4400 (12) 03 07 00 07 10 43 00 07 11 DB 00 00".to_owned(),
            "MemoryWrite 0x440C (4) 00 00 00 00".to_owned(),
            control(3, "03 00 50 00 00 04 FF 03 80 00"),
            "MemoryWrite 0x5000 (4) 00 00 00 00".to_owned(),
            control(3, "03 00 50 04 00 10 FF 03 80 00"),
            "MemoryWrite 0x5004 (12) 00 14 02 09 00 05 06 07 08 09 0A 0B".to_owned(),
            "MemoryWrite 0x5010 (4) 0C 0D 0E 0F".to_owned(),
            control(3, "03 02 44 00 00 00 FA AF 02 01"),
            event(3, "02"),
            "Restart".to_owned(),
        ]
    );
    let device = &lock(&simulator).device;
    assert_eq!(device.load_states[..4], [LOADED, LOADED, LOADED, UNLOADED]);
    assert_eq!(device.memory[START..START + 16], LOADED_MEMORY);
    for (address, table) in &LOADED_TABLES[1..] {
        assert_eq!(device.memory[*address..address + table.len()], **table);
    }
}

#[test]
fn a_device_with_another_content_is_not_overwritten() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    // The same content may be loaded again, after an interrupted restart.
    download().check(&mut tunnel).unwrap();
    lock(&simulator).device.memory[START + 1] = 9;
    let result = download().program(&mut tunnel);
    assert!(matches!(result, Err(Error::AlreadyLoaded)), "{result:?}");
    let device = &lock(&simulator).device;
    assert_eq!((device.restarts, device.memory[START + 1]), (0, 9));
}

#[test]
fn finishes_an_interrupted_full_download() {
    let simulator = new_button();
    {
        let device = &mut lock(&simulator).device;
        device.address = DEVICE;
        device.load_states = [LOADED, LOADING, UNLOADED, UNLOADED, UNLOADED];
    }
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    download().program(&mut tunnel).unwrap();
    assert_eq!(lock(&simulator).device.load_states[..3], [LOADED; 3]);
}

#[test]
fn a_hardware_that_does_not_fit_stays_empty() {
    let simulator = new_button();
    {
        let device = &mut lock(&simulator).device;
        device.address = DEVICE;
        device.properties.insert((0, 12), vec![0x00, 0x01]);
    }
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let result = download().program(&mut tunnel);
    assert!(
        matches!(result, Err(Error::WrongDevice { .. })),
        "{result:?}"
    );
    assert_eq!(lock(&simulator).device.load_states, [UNLOADED; 5]);
}

#[test]
fn unknown_load_steps_are_refused() {
    for (from, to) in [
        ("<LdCtrlRestart />", "<LdCtrlDelay MilliSeconds=\"1\" />"),
        (
            r#"<LdCtrlAbsSegment LsmIdx="3" SegType="0" Address="17408""#,
            r#"<LdCtrlAbsSegment LsmIdx="3" SegType="0" Address="17664""#,
        ),
        (
            r#"<LdCtrlUnload LsmIdx="3" />"#,
            r#"<LdCtrlUnload LsmIdx="4" />"#,
        ),
    ] {
        let result = full(&archive_with_program(from, to));
        assert!(matches!(result, Err(Error::Unsupported(_))), "{to}");
    }
}

#[test]
fn gives_an_address_only_to_one_new_device() {
    let simulator = new_button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    // The device had another address before.
    lock(&simulator).device.address = 0x1109;
    let result = assign_address(&mut tunnel, DEVICE);
    assert!(
        matches!(result, Err(BusError::NotNew(0x1109))),
        "{result:?}"
    );
    lock(&simulator).device.address = NO_ADDRESS;
    lock(&simulator).device.programming_mode = false;
    assert!(assign_address(&mut tunnel, DEVICE).is_err());
    assert_eq!(lock(&simulator).device.address, NO_ADDRESS);
    assert!(knx_ip::check_new_device(&[NO_ADDRESS, NO_ADDRESS], DEVICE).is_err());
}

/// Loses the connection after so many datagrams, and repeats everything with a
/// new connection. Returns the error of the first attempt.
fn repeat_after_cut(limit: usize) -> Option<String> {
    let commission = |tunnel: &mut Tunnel| {
        if !knx_ip::is_used(tunnel, DEVICE).map_err(Error::Bus)? {
            assign_address(tunnel, DEVICE).map_err(Error::Bus)?;
        }
        download().program(tunnel)
    };
    let simulator = new_button();
    let direct = serve(&simulator);
    let first = {
        let mut tunnel = Tunnel::connect(serve_cut(&simulator, limit).address).unwrap();
        commission(&mut tunnel).err()
    };
    let again = commission(&mut Tunnel::connect(direct).unwrap());
    assert!(again.is_ok(), "{limit}: {first:?}, then {again:?}");
    let device = &lock(&simulator).device;
    assert_eq!(device.load_states[..3], [LOADED; 3]);
    assert!(!device.programming_mode);
    first.map(|error| format!("{error:?}"))
}

#[test]
fn a_lost_connection_can_be_repeated_everywhere() {
    let simulator = new_button();
    let cut = serve_cut(&simulator, usize::MAX);
    let mut tunnel = Tunnel::connect(cut.address).unwrap();
    assign_address(&mut tunnel, DEVICE).unwrap();
    download().program(&mut tunnel).unwrap();
    drop(tunnel);
    let states = cut.states.lock().unwrap().clone();
    let first = |test: &dyn Fn(&common::State) -> bool| states.iter().position(test).unwrap();
    // The first restart ends the programming mode, the second one the download.
    let address = first(&|(.., restarts)| *restarts == 1);
    let tables = first(&|(loaded, ..)| loaded[..3] == [LOADED, LOADING, UNLOADED]);
    let restart = first(&|(.., restarts)| *restarts == 2);
    let places = [address, tables, restart, states.len() - 20];
    let cuts = places.map(|limit| thread::spawn(move || repeat_after_cut(limit)));
    let errors = cuts.map(|cut| cut.join().unwrap().unwrap());
    let expected = ["Bus", "Incomplete", "Incomplete", "NotChecked"];
    let is_expected = |(error, expected): (&String, &str)| error.starts_with(expected);
    assert!(errors.iter().zip(expected).all(is_expected), "{errors:?}");
}

#[test]
fn tables_at_the_same_place_are_refused() {
    let project = ProjectFile::from_bytes(common::project_archive()).unwrap();
    let mut image = project.device_image("P-0002-0_DI-1").unwrap();
    let tables = image.tables.as_mut().unwrap();
    tables.objects_at = tables.addresses_at;
    let result = FullDownload::new(&image);
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
}

#[test]
fn the_age_of_the_product_decides_about_hidden_settings() {
    let option = r#" DownloadInvisibleParameters="Background""#;
    let style = r#" LoadProcedureStyle="ProductProcedure""#;
    let hidden = r#"<Parameter Id="M-00FA_A-AF02-01-0000_P-5" "#;
    let load = |version: &str, more: &[(&str, &str)]| {
        let version = format!("{style}{version}");
        let changes = [&[(option, ""), (style, &version)], more].concat();
        full(&archive_with_changes(&changes))
    };
    let old = r#" MinEtsVersion="4.0""#;
    assert_eq!(load(old, &[]).unwrap().writes(), download().writes());
    // Without a version it is not known what ETS does.
    let result = load("", &[]);
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
    // Newer products get the defaults of all settings: the lock value and, in
    // the union without a setting in use, that of the default part.
    let new = r#" MinEtsVersion="5.0""#;
    let settings = |download: FullDownload| {
        let writes = download.writes().into_iter();
        let mut memory = writes.filter(|block| block.address == 0x5004);
        memory.next().unwrap().data
    };
    let mut expected = settings(download());
    expected[5] = 77;
    expected[8] = 33;
    assert_eq!(settings(load(new, &[]).unwrap()), expected);
    let without = [(r#" DefaultUnionParameter="true""#, "")];
    expected[8] = 8;
    assert_eq!(settings(load(new, &without).unwrap()), expected);
    // Its default is written although it is hidden.
    let always = format!(r#"{hidden}LegacyPatchAlways="true" "#);
    let mut expected = settings(download());
    expected[5] = 77;
    let always = [(hidden, always.as_str())];
    assert_eq!(settings(load(old, &always).unwrap()), expected);
    // Here it shares its place with a setting that is in use.
    let shared = [
        always[0],
        (r#"_AS-5004" Offset="5""#, r#"_AS-5004" Offset="4""#),
    ];
    let result = load(old, &shared);
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
}

#[test]
fn loads_what_the_product_has_after_a_table() {
    let table = r#"_AS-4201" Offset="0" MaxEntries="#;
    let (max, fewer) = (format!(r#"{table}"8""#), format!(r#"{table}"7""#));
    let empty = r#"_AS-4201" Address="16897" Size="17" />"#;
    let data = r#"_AS-4201" Address="16897" Size="17"><Data>AAAAAAAAAAAAAAAAAAAAAAA=</Data></AbsoluteSegment>"#;
    let archive = common::archive_with_changes(&[(&max, &fewer), (empty, data)]);
    let writes = full(&archive).unwrap().writes();
    let table: Vec<_> = writes
        .iter()
        .filter(|block| (0x4201..0x4212).contains(&block.address))
        .map(|block| (block.address, &block.data[..]))
        .collect();
    assert_eq!(table, [(0x4201, &[0][..]), (0x4210, &[0, 0])]);
}

#[test]
fn writes_only_settings_where_the_product_has_no_data() {
    let with = r#"Size="16"><Data>AAECAwQFBgcICQoLDA0ODw==</Data></AbsoluteSegment>"#;
    let writes = full(&archive_with_program(with, r#"Size="16" />"#))
        .unwrap()
        .writes();
    let places = writes.iter().filter(|block| block.address >= 0x5004);
    let places: Vec<_> = places
        .map(|block| (block.address, block.data.len()))
        .collect();
    assert_eq!(places, [(0x5004, 2), (0x5007, 3), (0x500C, 3)]);
}

/// The value comes from a recording of ETS 6.4.1 with another product.
#[test]
fn names_a_part_of_the_task() {
    let end = r#"<LdCtrlLoadCompleted LsmIdx="3" />"#;
    let step = format!(r#"<LdCtrlTaskCtrl1 LsmIdx="3" Address="18107" Count="1" />{end}"#);
    let simulator = new_button();
    lock(&simulator).device.address = DEVICE;
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let download = full(&archive_with_program(end, &step)).unwrap();
    download.program(&mut tunnel).unwrap();
    let texts = tunnel
        .recording()
        .iter()
        .map(|telegram| describe(&telegram.cemi));
    let value = "object 3 property 5 start 1 count 1 03 04 46 BB 01 00 00 00 00 00";
    assert!(texts.into_iter().any(|text| text.contains(value)));
}
