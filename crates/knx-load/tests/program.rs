//! Programs a made-up push button on the simulated bus. The expected order of
//! the telegrams comes from a recording of ETS 6.4.1 with another product,
//! which is not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use std::thread;

use common::{
    DEVICE, LOADED_MEMORY, START, archive_with_changes, archive_with_program, button,
    project_archive, serve, serve_cut,
};
use knx_ip::{Direction, Telegram, Tunnel, describe};
use knx_load::{Block, Change, Error, Job, jobs};
use knx_project::{Error as ProjectError, GroupAddress, ProjectFile};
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

/// Checked with the memory of real devices that ETS had programmed.
#[test]
fn an_assigned_value_is_loaded_although_the_setting_is_hidden() {
    let id = "M-00FA_A-AF02-01-0000";
    let end = "</when></choose>";
    let assign = format!(
        r#"</when><when default="true"><Assign TargetParamRefRef="{id}_P-5_R-5" Value="200" /></when></choose>
        <choose ParamRefId="{id}_P-5_R-5"><when test="200"><ParameterRefRef RefId="{id}_UP-6_R-6" /></when></choose>"#
    );
    let archive = archive_with_program(end, &assign);
    let project = ProjectFile::from_bytes(archive).unwrap();
    let device = project.device(BUTTON, "en").unwrap();
    assert!(device.parameters.iter().all(|p| p.id != "P-5_R-5"));
    let image = project.device_image(BUTTON).unwrap();
    let mut expected = LOADED_MEMORY;
    expected[5] = 200;
    // The condition on the hidden setting counts too.
    expected[8] = 33;
    assert_eq!(image.segments[1].data, expected);
}

#[test]
fn objects_in_modules_count_from_an_argument() {
    let id = "M-00FA_A-AF02-01-0000";
    let definition = format!(
        r#"</Static><ModuleDefs><ModuleDef Id="{id}_MD-1" Name="Channel">
        <Arguments><Argument Id="{id}_MD-1_A-1" Name="First" /></Arguments>
        <Static><ComObjects><ComObject Id="{id}_MD-1_O-1-0" Number="0" BaseNumber="{id}_MD-1_A-1" Name="In" Text="In" FunctionText="Input" ObjectSize="1 Byte" CommunicationFlag="Enabled" WriteFlag="Enabled" /></ComObjects>
        <ComObjectRefs><ComObjectRef Id="{id}_MD-1_O-1-0_R-1" RefId="{id}_MD-1_O-1-0" /></ComObjectRefs></Static>
        <Dynamic><ComObjectRefRef RefId="{id}_MD-1_O-1-0_R-1" /></Dynamic>
        </ModuleDef></ModuleDefs>"#
    );
    let end = "</ParameterBlock></ChannelIndependentBlock>";
    let open = |argument: &str| {
        let module = format!(
            r#"<Module Id="{id}_MD-1_M-1" RefId="{id}_MD-1"><NumericArg RefId="{id}_MD-1_A-1" {argument} /></Module>{end}"#
        );
        let changes = [("</Static>", definition.as_str()), (end, &module)];
        ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap()
    };
    let mut project = open(r#"Value="2""#);
    let groups = project.groups_mut();
    groups.add_main_group(1, "Lights").unwrap();
    groups.add_middle_group(1, 2, "Upstairs").unwrap();
    let address = GroupAddress::parse("1/2/3", groups.style()).unwrap();
    let group = groups.add_group(address, "Scene", None).unwrap();
    let object = "MD-1_M-1_MI-1_O-1-0_R-1";
    project.add_link(BUTTON, object, &group).unwrap();
    let tables = project.device_image(BUTTON).unwrap().tables.unwrap();
    assert_eq!(tables.addresses, [0x0A03]);
    assert_eq!(tables.associations, [(1, 2)]);
    let objects = [3, 7, 0, 7, 0x10, 0x43, 0, 7, 0x11, 0xDB, 0, 0, 0, 0x17, 7];
    assert_eq!(tables.objects, objects);

    let project = open(r#"Value="2" BaseValue="A-9""#);
    let tables = project.device_image(BUTTON).unwrap().tables;
    assert!(tables.unwrap_err().contains("not fixed"));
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
        address: START as u32 + 3,
        before: 0x09,
        after: 0x29,
    };
    assert_eq!(job.changes(&before), [change]);
    assert_eq!(memory(&simulator), LOADED_MEMORY);

    let already_sent = tunnel.recording().len();
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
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

/// The button with the lock object, which has two addresses, and the switch,
/// which sends to one of them.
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

fn link_jobs(old: &ProjectFile, new: &ProjectFile, with_settings: bool) -> [Job; 2] {
    let image = |project: &ProjectFile| project.device_image(BUTTON).unwrap();
    let (old, new) = (image(old), image(new));
    [
        Job::with_links(&old, &new, with_settings).unwrap(),
        Job::with_links(&new, &old, with_settings).unwrap(),
    ]
}

/// What was sent in the connection that writes, without the checks at its start.
fn written(sent: &[Telegram]) -> Vec<String> {
    let texts = sent
        .iter()
        .filter(|telegram| telegram.direction == Direction::Sent)
        .map(|telegram| describe(&telegram.cemi))
        .filter(|text| !text.contains(" Ack "));
    let texts: Vec<String> = texts
        .map(|text| text.split_once(' ').unwrap().1.to_owned())
        .collect();
    let connection = texts.split(|text| text == "Connect").nth(2).unwrap();
    let start = connection.iter().position(|t| t.contains("property 5 "));
    connection[start.unwrap()..].to_vec()
}

#[test]
fn programs_links_like_ets() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let (plain, linked) = (open(), linked());
    let [old, new] = link_jobs(&plain, &linked, true);
    let before = old.read(&mut tunnel).unwrap();
    assert_eq!(old.unexpected(&before), []);

    let already_sent = tunnel.recording().len();
    let after = new.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(new.changes(&after), []);
    let control = |object: u8, value: &str| {
        format!("PropertyWrite object {object} property 5 start 1 count 1 {value}")
    };
    let event = |object: u8, event: &str| control(object, &format!("{event}{}", " 00".repeat(9)));
    assert_eq!(
        written(&tunnel.recording()[already_sent..]),
        [
            event(1, "04"),
            event(2, "04"),
            event(1, "01"),
            control(1, "03 00 40 00 00 11 FF 03 80 00"),
            "PropertyRead object 0 property 14 start 1 count 1".to_owned(),
            "PropertyWrite object 0 property 14 start 1 count 1 04".to_owned(),
            "MemoryWrite 0x4000 (1) 03".to_owned(),
            "MemoryWrite 0x4003 (4) 0A 03 0A 04".to_owned(),
            control(1, "03 02 40 00 00 00 FA AF 02 01"),
            event(1, "02"),
            event(2, "01"),
            control(2, "03 00 42 01 00 11 FF 03 80 00"),
            // First the address that each object sends to.
            "MemoryWrite 0x4201 (7) 03 01 00 02 01 01 01".to_owned(),
            control(2, "03 02 42 01 00 00 FA AF 02 01"),
            event(2, "02"),
            event(3, "01"),
            // Both objects communicate now. The product has more entries.
            "MemoryWrite 0x4400 (11) 02 07 00 07 10 47 00 07 11 17 00".to_owned(),
            "MemoryWrite 0x5004 (2) 00 14".to_owned(),
            "MemoryWrite 0x5007 (3) 09 01 4D".to_owned(),
            "MemoryWrite 0x500C (3) 08 09 0A".to_owned(),
            event(3, "02"),
            "Restart".to_owned(),
            "Disconnect".to_owned(),
        ]
    );

    // Back again, with shorter tables.
    let before = new.read(&mut tunnel).unwrap();
    assert_eq!(new.unexpected(&before), []);
    let already_sent = tunnel.recording().len();
    old.program(&mut tunnel, &before, &mut false).unwrap();
    let sent = written(&tunnel.recording()[already_sent..]);
    let sent: Vec<_> = sent.iter().filter(|t| t.contains("Write 0x4")).collect();
    assert_eq!(
        sent,
        [
            "MemoryWrite 0x4000 (1) 01",
            "MemoryWrite 0x4201 (1) 00",
            "MemoryWrite 0x4400 (11) 02 07 00 07 10 43 00 07 11 DB 00",
        ]
    );
}

#[test]
fn writes_no_settings_if_only_links_change() {
    let old = linked();
    let mut new = linked();
    let group = new.groups().links().unwrap()[0].groups[0].id.clone();
    new.groups_mut()
        .remove_link(BUTTON, "O-1_R-1", &group)
        .unwrap();
    let [_, job] = link_jobs(&old, &new, false);
    let written: Vec<_> = job.writes().iter().map(|block| block.address).collect();
    assert_eq!(written, [0x4000, 0x4003, 0x4201, 0x4400]);
}

#[test]
fn the_order_of_other_links_does_not_matter() {
    let [_, job] = link_jobs(&open(), &linked(), false);
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let memory = job.result(&job.read(&mut tunnel).unwrap());
    assert_eq!(job.unexpected(&memory), []);
    let mut other = memory.clone();
    // The same pairs, and each object still sends to the same address.
    other[1].data = vec![3, 2, 1, 1, 0, 1, 1];
    assert_eq!(job.unexpected(&other), []);
    assert!(!job.changes(&other).is_empty());
    // The object 1 sends to another address.
    other[1].data = vec![3, 1, 0, 1, 1, 2, 1];
    assert!(!job.unexpected(&other).is_empty());
}

#[test]
fn finishes_an_interrupted_download_of_links() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let [old, new] = link_jobs(&open(), &linked(), false);
    let before = old.read(&mut tunnel).unwrap();
    {
        let device = &mut lock(&simulator).device;
        device.load_states[..2].copy_from_slice(&[LOADING, UNLOADED]);
        device.memory[0x4000] = 3;
        device.memory[0x4003] = 0x0A;
    }
    assert!(matches!(
        new.read(&mut tunnel),
        Err(Error::NotLoaded(LOADING))
    ));
    let after = new.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(new.changes(&after), []);
    assert_eq!(lock(&simulator).device.load_states[..3], [LOADED; 3]);
}

#[test]
fn hiding_an_object_removes_its_links() {
    let mut project = linked();
    let edit = project.set_parameter(BUTTON, "P-4_R-4", "0", "en").unwrap();
    assert_eq!(edit.effects.hidden_objects[0].links.len(), 2);
    let tables = project.device_image(BUTTON).unwrap().tables.unwrap();
    assert_eq!(tables.addresses, [0x0A03]);
    assert_eq!(tables.associations, [(1, 0)]);
    project.set_parameter(BUTTON, "P-4_R-4", "1", "en").unwrap();
    let device = project.device(BUTTON, "en").unwrap();
    assert!(device.objects.iter().all(|o| o.links.len() < 2));
}

#[test]
fn the_priority_is_in_the_lowest_bits() {
    let flag = r#"TransmitFlag="Enabled""#;
    for (priority, code) in [("High", 0x41), ("Alert", 0x42), ("Low", 0x43)] {
        let with_priority = format!(r#"{flag} Priority="{priority}""#);
        let archive = archive_with_program(flag, &with_priority);
        let project = ProjectFile::from_bytes(archive).unwrap();
        let tables = project.device_image(BUTTON).unwrap().tables.unwrap();
        assert_eq!(tables.objects[5], code);
    }
}

#[test]
fn the_table_does_not_say_what_reads_its_value_after_a_start() {
    let tables = |archive: Vec<u8>| {
        let project = ProjectFile::from_bytes(archive).unwrap();
        project.device_image(BUTTON).unwrap().tables
    };
    let flag = r#"TransmitFlag="Enabled""#;
    let with_flag = format!(r#"{flag} ReadOnInitFlag="Enabled""#);
    assert_eq!(
        tables(archive_with_program(flag, &with_flag)).unwrap(),
        tables(archive_with_program(flag, flag)).unwrap()
    );
}

#[test]
fn unknown_forms_of_objects_are_refused() {
    let refuse = |from: &str, to: &str, reason: &str| {
        let project = ProjectFile::from_bytes(archive_with_program(from, to)).unwrap();
        let tables = project.device_image(BUTTON).unwrap().tables;
        let error = tables.unwrap_err();
        assert!(error.contains(reason), "{error}");
    };
    let flag = r#"TransmitFlag="Enabled""#;
    refuse(flag, r#"Priority="System""#, "priority");
    refuse(
        r#"ObjectSize="1 Bit" CommunicationFlag="Enabled" TransmitFlag"#,
        r#"ObjectSize="5 Bytes" TransmitFlag"#,
        "size",
    );
    refuse(
        r#"Offset="0" MaxEntries="8""#,
        r#"Offset="4" MaxEntries="8""#,
        "AddressTable",
    );
}

#[test]
fn links_name_the_interface_type_of_the_product() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let style = r#" LoadProcedureStyle="ProductProcedure""#;
    let plain = archive_with_program(style, &format!(r#"{style} PeiType="1""#));
    let plain = ProjectFile::from_bytes(plain).unwrap();
    let [old, new] = link_jobs(&plain, &plain, false);
    let before = old.read(&mut tunnel).unwrap();
    let already_sent = tunnel.recording().len();
    new.program(&mut tunnel, &before, &mut false).unwrap();
    let written = written(&tunnel.recording()[already_sent..]);
    for (object, table) in [(1, "40 00"), (2, "42 01")] {
        let name = format!(
            "PropertyWrite object {object} property 5 start 1 count 1 03 02 {table} 01 00 FA AF 02 01"
        );
        assert!(written.contains(&name), "{written:?}");
    }
}

/// The jobs from `old` to `new`, as the app and the MCP server make them.
fn both_jobs(old: &ProjectFile, new: &ProjectFile) -> (Job, Job) {
    let state = |project: &ProjectFile| {
        let device = project.device(BUTTON, "en").unwrap();
        (device, project.device_image(BUTTON).unwrap())
    };
    let ((new, new_image), (old, old_image)) = (state(new), state(old));
    jobs((&new, &new_image), (&old, &old_image)).unwrap()
}

#[test]
fn keeps_hidden_settings_of_the_device() {
    let simulator = button();
    // The lock value, which is hidden.
    let hidden = START + 5;
    lock(&simulator).device.memory[hidden] = 7;
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut blue = open();
    blue.set_parameter(BUTTON, "P-3_R-3", "2", "en").unwrap();
    let (job, old_job) = both_jobs(&open(), &blue);
    let before = job.read(&mut tunnel).unwrap();
    assert_eq!(old_job.unexpected(&before), []);
    let kept = job.kept(&before);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].address, hidden as u32);
    assert_eq!((kept[0].device, kept[0].project), (7, 5));
    assert_eq!(kept[0].settings, ["P-5"]);
    assert_eq!(job.changes(&before).len(), 1);

    // The device changes it again before it is programmed.
    lock(&simulator).device.memory[hidden] = 6;
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(job.changes(&after), []);
    let mut expected = LOADED_MEMORY;
    expected[3] = 0x29;
    expected[5] = 6;
    assert_eq!(lock(&simulator).device.memory[START..START + 16], expected);

    // As soon as it is visible, the project decides, also when it gets hidden.
    let mut shown = open();
    shown.set_parameter(BUTTON, "P-4_R-4", "1", "en").unwrap();
    let (job, old_job) = both_jobs(&open(), &shown);
    let before = job.read(&mut tunnel).unwrap();
    assert!(job.kept(&before).is_empty());
    let unexpected = old_job.unexpected(&before);
    assert!(unexpected.iter().all(|c| c.address != hidden as u32));
    let written = |job: &Job| {
        let changes = job.changes(&before);
        let change = changes.iter().find(|c| c.address == hidden as u32);
        change.map(|change| change.after)
    };
    assert_eq!(written(&job), Some(77));
    let (job, old_job) = both_jobs(&shown, &open());
    assert_eq!(written(&job), Some(5));
    let unexpected = old_job.unexpected(&before);
    assert!(unexpected.iter().any(|c| c.address == hidden as u32));
}

#[test]
fn keeps_settings_that_are_never_shown_unless_they_are_calculated_anew() {
    // The colour is in use, but not shown. It shares a byte with the brightness.
    let id = r#"_P-3_R-3" RefId"#;
    let never_shown = (id, r#"_P-3_R-3" Access="None" RefId"#);
    let project =
        |changes: &[(&str, &str)]| ProjectFile::from_bytes(archive_with_changes(changes)).unwrap();
    let old = project(&[never_shown]);
    let mut memory = LOADED_MEMORY.to_vec();
    memory[3] = 0x19;
    let memory = [Block {
        address: START as u32,
        data: memory,
    }];

    let mut darker = project(&[never_shown]);
    darker.set_parameter(BUTTON, "P-2_R-2", "8", "en").unwrap();
    let (mut job, old_job) = both_jobs(&old, &darker);
    assert_eq!(old_job.unexpected(&memory), []);
    assert_eq!(job.result(&memory)[0].data[3], 0x18);
    let kept = &job.kept(&memory)[0];
    assert_eq!((kept.device, kept.project), (0x19, 0x09));
    job.keep_only_unused();
    assert_eq!(job.result(&memory)[0].data[3], 0x08);
    assert_eq!(job.kept(&memory), []);

    // All bits of a new value are written, also those that were the same before.
    let colour = r#"PT-Colour" Value="0""#;
    let blue = project(&[never_shown, (colour, r#"PT-Colour" Value="2""#)]);
    let (job, _) = both_jobs(&old, &blue);
    assert_eq!(job.result(&memory)[0].data[3], 0x29);
}

#[test]
fn refuses_unexpected_memory() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = blue();
    let before = job.read(&mut tunnel).unwrap();
    // Somebody else programs the device in the meantime.
    lock(&simulator).device.memory[START + 1] = 9;
    let changed = START as u32 + 1;
    assert!(matches!(
        job.program(&mut tunnel, &before, &mut false),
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
    let after = job.program(&mut tunnel, &before, &mut false).unwrap();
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

/// Loses the connection after so many datagrams, and repeats the job with a new
/// connection. Returns the error of the first attempt.
fn repeat_after_cut(limit: usize) -> Option<Error> {
    let [old, new] = link_jobs(&open(), &linked(), true);
    let simulator = button();
    let direct = serve(&simulator);
    let before = old.read(&mut Tunnel::connect(direct).unwrap()).unwrap();
    let mut started = false;
    let error = {
        let mut tunnel = Tunnel::connect(serve_cut(&simulator, limit).address).unwrap();
        new.program(&mut tunnel, &before, &mut started).err()
    };
    let mut tunnel = Tunnel::connect(direct).unwrap();
    let after = new.program(&mut tunnel, &before, &mut started);
    let after = after.unwrap_or_else(|again| panic!("{limit}: {error:?}, then {again:?}"));
    assert_eq!(new.changes(&after), [], "{limit}");
    assert_eq!(lock(&simulator).device.load_states[..3], [LOADED; 3]);
    error
}

/// The number of datagrams until the connection is lost at three places.
fn places_to_cut() -> [usize; 3] {
    let [old, new] = link_jobs(&open(), &linked(), true);
    let simulator = button();
    let before = old
        .read(&mut Tunnel::connect(serve(&simulator)).unwrap())
        .unwrap();
    let cut = serve_cut(&simulator, usize::MAX);
    let mut tunnel = Tunnel::connect(cut.address).unwrap();
    new.program(&mut tunnel, &before, &mut false).unwrap();
    drop(tunnel);
    let states = cut.states.lock().unwrap();
    let first = |test: &dyn Fn(&common::State) -> bool| states.iter().position(test).unwrap();
    // The new tables are loaded, but the application is still the old one.
    let tables = first(&|(loaded, addresses, ..)| {
        loaded[..3] == [LOADED; 3] && *addresses == new.writes()[0].data[0]
    });
    // Everything is loaded, but the restart is not confirmed.
    let restart = first(&|(.., restarts)| *restarts == 1);
    // The device has restarted and is being read again.
    let end = states.len() - 20;
    assert!(tables < restart && restart < end);
    [tables, restart, end]
}

#[test]
fn a_lost_connection_can_be_repeated_everywhere() {
    let [tables, restart, end] = places_to_cut();
    let cuts = [tables, restart, end].map(|limit| thread::spawn(move || repeat_after_cut(limit)));
    let errors = cuts.map(|cut| cut.join().unwrap());
    assert!(
        matches!(
            errors,
            [
                Some(Error::Incomplete(_)),
                Some(Error::Incomplete(_)),
                Some(Error::NotChecked(_))
            ]
        ),
        "{errors:?}"
    );
}

#[test]
fn a_repeated_job_still_refuses_other_content() {
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let job = blue();
    let before = job.read(&mut tunnel).unwrap();
    lock(&simulator).device.memory[START + 1] = 9;
    let result = job.program(&mut tunnel, &before, &mut true);
    assert!(matches!(result, Err(Error::MemoryChanged(_))), "{result:?}");
}

#[test]
fn compares_the_hardware_with_a_setting_of_the_product() {
    let id = "M-00FA_A-AF02-01-0000";
    let add = |property: u8| {
        let parameter = format!(
            r#"<Parameters><Parameter Id="{id}_P-9" Name="Hardware" Text="" ParameterType="{id}_PT-Byte" Value="7"><Property ObjectIndex="0" PropertyId="{property}" /></Parameter>"#
        );
        let step =
            r#"<LdCtrlCompareProp ObjIdx="0" PropId="78" InlineData="000000000A0100000000" />"#;
        let changes = [("<Parameters>", parameter.as_str()), (step, "")];
        let project = ProjectFile::from_bytes(archive_with_changes(&changes)).unwrap();
        Job::new(&project.device_image(BUTTON).unwrap())
    };
    let simulator = button();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let result = add(78).unwrap().read(&mut tunnel);
    assert!(
        matches!(result, Err(Error::WrongDevice { .. })),
        "{result:?}"
    );
    // How ETS writes other settings outside the memory is not known.
    assert!(matches!(add(79), Err(Error::Unsupported(_))));
}
