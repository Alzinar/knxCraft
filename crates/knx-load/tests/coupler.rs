//! Loads a made-up line coupler on the simulated bus. The expected order of the
//! telegrams comes from recordings of ETS 6.4.1 with another product, which is
//! not part of this repository.

// Not every test uses all of it.
#[allow(dead_code)]
mod common;

use std::io::{Cursor, Write};

use common::serve;
use knx_ip::{Direction, Tunnel, describe, parse_address};
use knx_load::{Error, FullDownload, Job, format_place, jobs};
use knx_project::ProjectFile;
use knx_sim::{LOADED, LOADING, Shared, SimulatedDevice, Simulator, UNLOADED, lock};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const LINE_COUPLER: &str = "P-0002-0_DI-1";
const AREA_COUPLER: &str = "P-0002-0_DI-2";
const BELOW: &str = "P-0002-0_DI-3";
const OTHER_LINE: &str = "P-0002-0_DI-4";
const OTHER_AREA: &str = "P-0002-0_DI-5";
const SWITCH: &str = "O-0_R-0";
const ROUTING: &str = "P-1_R-1";

const COUPLER: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23"><ManufacturerData><Manufacturer RefId="M-00FA"><ApplicationPrograms>
<ApplicationProgram Id="M-00FA_A-AF12-01-0000" ApplicationNumber="44818" ApplicationVersion="1" MaskVersion="MV-0912" LoadProcedureStyle="MergedProcedure" PeiType="0" Name="Coupler" DefaultLanguage="en-US" MinEtsVersion="5.0">
  <Static><Code />
    <ParameterTypes>
      <ParameterType Id="M-00FA_A-AF12-01-0000_PT-R" Name="R"><TypeRestriction Base="Value" SizeInBit="2">
        <Enumeration Id="M-00FA_A-AF12-01-0000_PT-R_EN-2" Text="Block" Value="2" />
        <Enumeration Id="M-00FA_A-AF12-01-0000_PT-R_EN-3" Text="Filter" Value="3" />
      </TypeRestriction></ParameterType>
      <ParameterType Id="M-00FA_A-AF12-01-0000_PT-S" Name="S"><TypeRestriction Base="Value" SizeInBit="1">
        <Enumeration Id="M-00FA_A-AF12-01-0000_PT-S_EN-0" Text="Off" Value="0" />
        <Enumeration Id="M-00FA_A-AF12-01-0000_PT-S_EN-1" Text="On" Value="1" />
      </TypeRestriction></ParameterType>
    </ParameterTypes>
    <Parameters>
      <Parameter Id="M-00FA_A-AF12-01-0000_P-1" Name="Main" ParameterType="M-00FA_A-AF12-01-0000_PT-R" Text="Routing" Value="3"><Property ObjectType="6" PropertyId="54" Offset="0" BitOffset="6" /></Parameter>
      <Parameter Id="M-00FA_A-AF12-01-0000_P-2" Name="Repeat" ParameterType="M-00FA_A-AF12-01-0000_PT-S" Text="Repeat" Value="0"><Property ObjectType="6" PropertyId="54" Offset="0" BitOffset="3" /></Parameter>
      <Parameter Id="M-00FA_A-AF12-01-0000_P-3" Name="Extra" ParameterType="M-00FA_A-AF12-01-0000_PT-S" Text="Extra" Value="1"><Property ObjectType="6" PropertyId="201" Offset="0" BitOffset="7" /></Parameter>
    </Parameters>
    <ParameterRefs>
      <ParameterRef Id="M-00FA_A-AF12-01-0000_P-1_R-1" RefId="M-00FA_A-AF12-01-0000_P-1" />
      <ParameterRef Id="M-00FA_A-AF12-01-0000_P-2_R-2" RefId="M-00FA_A-AF12-01-0000_P-2" />
      <ParameterRef Id="M-00FA_A-AF12-01-0000_P-3_R-3" RefId="M-00FA_A-AF12-01-0000_P-3" />
    </ParameterRefs>
    <LoadProcedures>
      <LoadProcedure MergeId="3"><LdCtrlWriteProp AppliesTo="all" ObjType="6" PropId="201" Verify="true" /></LoadProcedure>
      <LoadProcedure MergeId="1"><LdCtrlCompareProp InlineData="00FA" ObjIdx="0" PropId="12" /></LoadProcedure>
    </LoadProcedures>
    <Options LineCoupler0912NewProgrammingStyle="true" DownloadInvisibleParameters="Background" />
  </Static>
  <Dynamic><ChannelIndependentBlock><ParameterBlock Id="M-00FA_A-AF12-01-0000_PB-1" Name="General" Text="General">
    <ParameterRefRef RefId="M-00FA_A-AF12-01-0000_P-1_R-1" />
    <ParameterRefRef RefId="M-00FA_A-AF12-01-0000_P-2_R-2" />
    <ParameterRefRef RefId="M-00FA_A-AF12-01-0000_P-3_R-3" />
  </ParameterBlock></ChannelIndependentBlock></Dynamic>
</ApplicationProgram></ApplicationPrograms></Manufacturer></ManufacturerData></KNX>"#;

const HARDWARE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23"><ManufacturerData><Manufacturer RefId="M-00FA"><Hardware>
  <Hardware Id="M-00FA_H-2-1" Name="Button"><Products><Product Id="M-00FA_H-2-1_P-PB1" Text="Push button" OrderNumber="PB-1" /></Products>
    <Hardware2Programs><Hardware2Program Id="M-00FA_H-2-1_HP-AF02-01-0000"><ApplicationProgramRef RefId="M-00FA_A-AF02-01-0000" /></Hardware2Program></Hardware2Programs></Hardware>
  <Hardware Id="M-00FA_H-3-1" Name="Coupler"><Products><Product Id="M-00FA_H-3-1_P-LC1" Text="Coupler" OrderNumber="LC-1" /></Products>
    <Hardware2Programs><Hardware2Program Id="M-00FA_H-3-1_HP-AF12-01-0000"><ApplicationProgramRef RefId="M-00FA_A-AF12-01-0000" /></Hardware2Program></Hardware2Programs></Hardware>
</Hardware></Manufacturer></ManufacturerData></KNX>"#;

/// Groups: 1/2/3 to 1/2/5, and 5/0/1, which is let through without a filter.
const INSTALLATION: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<KNX xmlns="http://knx.org/xml/project/23"><Project Id="P-0002"><Installations><Installation Name="" BCUKey="4294967295"><Topology>
<Area Id="P-0002-0_A-1" Address="1">
  <Line Id="P-0002-0_L-0" Address="0"><Segment Id="P-0002-0_S-0" Number="0">@COUPLER2@</Segment></Line>
  <Line Id="P-0002-0_L-1" Address="1"><Segment Id="P-0002-0_S-1" Number="0">@COUPLER1@@BUTTON3@</Segment></Line>
  <Line Id="P-0002-0_L-2" Address="2"><Segment Id="P-0002-0_S-2" Number="0">@BUTTON4@</Segment></Line>
</Area>
<Area Id="P-0002-0_A-2" Address="2">
  <Line Id="P-0002-0_L-3" Address="1"><Segment Id="P-0002-0_S-3" Number="0">@BUTTON5@</Segment></Line>
</Area></Topology>
<GroupAddresses><GroupRanges>
  <GroupRange Id="P-0002-0_GR-1" RangeStart="2048" RangeEnd="4095" Name="Lights"><GroupRange Id="P-0002-0_GR-2" RangeStart="2560" RangeEnd="2815" Name="Up">
    <GroupAddress Id="P-0002-0_GA-3" Address="2563" Name="a" /><GroupAddress Id="P-0002-0_GA-4" Address="2564" Name="b" /><GroupAddress Id="P-0002-0_GA-5" Address="2565" Name="c" />
  </GroupRange></GroupRange>
  <GroupRange Id="P-0002-0_GR-3" RangeStart="10240" RangeEnd="12287" Name="All" Unfiltered="true"><GroupRange Id="P-0002-0_GR-4" RangeStart="10240" RangeEnd="10495" Name="All">
    <GroupAddress Id="P-0002-0_GA-6" Address="10241" Name="d" />
  </GroupRange></GroupRange>
</GroupRanges></GroupAddresses>
</Installation></Installations></Project></KNX>"#;

fn project_with(change: impl Fn(String) -> String) -> ProjectFile {
    let device = |number: u8, address: u8, product: &str, program: &str| {
        format!(
            r#"<DeviceInstance Id="P-0002-0_DI-{number}" Address="{address}" Name="" ProductRefId="M-00FA_{product}" Hardware2ProgramRefId="M-00FA_{program}" />"#
        )
    };
    let coupler = |number| device(number, 0, "H-3-1_P-LC1", "H-3-1_HP-AF12-01-0000");
    let button = |number| device(number, 5, "H-2-1_P-PB1", "H-2-1_HP-AF02-01-0000");
    let installation = INSTALLATION
        .replace("@COUPLER1@", &coupler(1))
        .replace("@COUPLER2@", &coupler(2))
        .replace("@BUTTON3@", &button(3))
        .replace("@BUTTON4@", &button(4))
        .replace("@BUTTON5@", &button(5));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("knx_master.xml", include_str!("fixtures/master.xml")),
        ("M-00FA/Hardware.xml", HARDWARE),
        (
            "M-00FA/M-00FA_A-AF02-01-0000.xml",
            include_str!("fixtures/program.xml"),
        ),
        ("M-00FA/M-00FA_A-AF12-01-0000.xml", COUPLER),
        ("P-0002/project.xml", include_str!("fixtures/project.xml")),
        ("P-0002/0.xml", &installation),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(change(content.to_owned()).as_bytes())
            .unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

fn project() -> ProjectFile {
    project_with(|content| content)
}

fn group(number: u8) -> String {
    format!("P-0002-0_GA-{number}")
}

fn passing(project: &ProjectFile, coupler: &str) -> Vec<String> {
    let style = project.groups().style();
    let table = project.filter_table(coupler).unwrap().unwrap();
    table.iter().map(|address| address.format(style)).collect()
}

fn empty() -> Shared {
    let mut device = SimulatedDevice::new(parse_address("1.1.0").unwrap(), 0x0912);
    device.load_states = [UNLOADED; 5];
    device.properties.insert((0, 12), vec![0x00, 0xFA]);
    // What another project has left.
    device.memory[0x0300] = 0xFF;
    Simulator::new(device)
}

fn job(new: &ProjectFile, old: &ProjectFile) -> Job {
    let state = |project: &ProjectFile| {
        let device = project.device(LINE_COUPLER, "en").unwrap();
        (device, project.device_image(LINE_COUPLER).unwrap())
    };
    let (new, old) = (state(new), state(old));
    jobs((&new.0, &new.1), (&old.0, &old.1)).unwrap().0
}

fn full(project: &ProjectFile) -> Result<FullDownload, Error> {
    FullDownload::new(&project.device_image(LINE_COUPLER).unwrap())
}

/// All that changes the device, without what comes before it.
fn sent(tunnel: &Tunnel, start: usize) -> Vec<String> {
    let sent = tunnel.recording()[start..].iter();
    let sent = sent.filter(|telegram| telegram.direction == Direction::Sent);
    let sent = sent.map(|telegram| describe(&telegram.cemi).replacen("1.1.0 ", "", 1));
    let services = ["Write", "0x2C7", "0x3C0", "0x3C3", "Restart"];
    sent.filter(|text| services.iter().any(|name| text.contains(name)))
        .map(|text| {
            text.replace(" start 1 count 1", "")
                .replace(" 00 00 00 00 00 00 00 00 00", "")
        })
        .collect()
}

#[test]
fn addresses_that_are_used_on_both_sides_go_through() {
    let mut project = project();
    assert_eq!(passing(&project, LINE_COUPLER), ["5/0/1"]);
    project.add_link(BELOW, SWITCH, &group(3)).unwrap();
    // Nobody on the other side needs it.
    assert_eq!(passing(&project, LINE_COUPLER), ["5/0/1"]);
    project.add_link(OTHER_LINE, SWITCH, &group(3)).unwrap();
    assert_eq!(passing(&project, LINE_COUPLER), ["1/2/3", "5/0/1"]);
    // Both lines are in the same area.
    assert_eq!(passing(&project, AREA_COUPLER), ["5/0/1"]);
    project.add_link(OTHER_AREA, SWITCH, &group(4)).unwrap();
    project.add_link(OTHER_LINE, SWITCH, &group(4)).unwrap();
    assert_eq!(passing(&project, LINE_COUPLER), ["1/2/3", "5/0/1"]);
    assert_eq!(passing(&project, AREA_COUPLER), ["1/2/4", "5/0/1"]);
    assert!(project.device(BELOW, "en").unwrap().filter_table.is_none());
}

#[test]
fn unclear_filter_tables_are_refused() {
    let by_hand = project_with(|content| {
        content.replace(
            "</Segment></Line>",
            "<AdditionalGroupAddresses><GroupAddress Address=\"2563\" /></AdditionalGroupAddresses></Segment></Line>",
        )
    });
    // In a line, ETS uses a coupler as a repeater without a filter table.
    let repeater =
        project_with(|content| content.replace("DI-1\" Address=\"0\"", "DI-1\" Address=\"9\""));
    for project in [by_hand, repeater] {
        assert!(project.filter_table(LINE_COUPLER).unwrap().is_err());
        let result = full(&project);
        assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
    }
}

#[test]
fn loads_a_coupler_like_ets() {
    let simulator = empty();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut project = project();
    for device in [BELOW, OTHER_LINE] {
        project.add_link(device, SWITCH, &group(3)).unwrap();
    }
    full(&project).unwrap().program(&mut tunnel).unwrap();
    assert_eq!(
        sent(&tunnel, 0),
        [
            "PropertyWrite object 1 property 5 04",
            "PropertyWrite object 1 property 5 01",
            "PropertyWrite object 1 property 52 77",
            "PropertyWrite object 1 property 53 77",
            "PropertyWrite object 1 property 54 07",
            "PropertyWrite object 1 property 55 17",
            "PropertyWrite object 1 property 201 01",
            "0x2C7 01 38 00 01",
            "PropertyWrite object 0 property 14 04",
            "0x3C0",
            "0x3C3 01 03 40 08",
            "0x3C3 01 07 00 02",
            "PropertyWrite object 1 property 5 02",
        ]
    );
    assert_eq!(lock(&simulator).device.memory[0x0300], 0);

    // Only a setting.
    let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    project
        .set_parameter(LINE_COUPLER, ROUTING, "2", "en")
        .unwrap();
    let change = job(&project, &old);
    assert!(!change.writes_links());
    let before = change.read(&mut tunnel).unwrap();
    let changes = change.changes(&before);
    let places: Vec<_> = changes.iter().map(|c| format_place(c.address)).collect();
    assert_eq!(places, ["6:0x0036"]);
    let start = tunnel.recording().len();
    change.program(&mut tunnel, &before, &mut false).unwrap();
    assert_eq!(
        sent(&tunnel, start),
        [
            "PropertyWrite object 1 property 5 01",
            "PropertyWrite object 1 property 52 77",
            "PropertyWrite object 1 property 53 77",
            "PropertyWrite object 1 property 54 06",
            "PropertyWrite object 1 property 55 17",
            "PropertyWrite object 1 property 201 01",
            "PropertyWrite object 1 property 5 02",
        ]
    );
}

#[test]
fn a_link_of_another_device_changes_the_filter_table() {
    let simulator = empty();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let mut project = project();
    for device in [BELOW, OTHER_LINE] {
        project.add_link(device, SWITCH, &group(3)).unwrap();
    }
    full(&project).unwrap().program(&mut tunnel).unwrap();
    let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    for device in [BELOW, OTHER_LINE] {
        project
            .groups_mut()
            .remove_link(device, SWITCH, &group(3))
            .unwrap();
        project.add_link(device, SWITCH, &group(5)).unwrap();
    }
    let change = job(&project, &old);
    assert!(change.writes_links());
    let before = change.read(&mut tunnel).unwrap();
    assert_eq!(before.len(), 2);

    // The same after an interruption: the table is clear, and nothing else is.
    {
        let device = &mut lock(&simulator).device;
        device.load_states[0] = LOADING;
        device.memory[0x0200..0x2200].fill(0);
    }
    let start = tunnel.recording().len();
    change.program(&mut tunnel, &before, &mut true).unwrap();
    assert_eq!(
        sent(&tunnel, start),
        [
            "PropertyWrite object 1 property 5 01",
            "0x2C7 01 38 00 01",
            // The verify mode is still on.
            "0x3C0",
            "0x3C3 01 03 40 20",
            "0x3C3 01 07 00 02",
            "PropertyWrite object 1 property 5 02",
        ]
    );
    let device = &lock(&simulator).device;
    assert_eq!(device.load_states[0], LOADED);
    assert_eq!((device.memory[0x0340], device.memory[0x0700]), (0x20, 2));
}

#[test]
fn another_device_is_refused() {
    let simulator = empty();
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let download = full(&project()).unwrap();
    let wrong = vec![0x00, 0x01];
    lock(&simulator).device.properties.insert((0, 12), wrong);
    let result = download.program(&mut tunnel);
    assert!(
        matches!(result, Err(Error::WrongDevice { .. })),
        "{result:?}"
    );
    assert_eq!(lock(&simulator).device.load_states[0], UNLOADED);
}

/// The same coupler with its settings in the memory of two bus coupling units.
fn old_project(mask: &str) -> ProjectFile {
    project_with(|content| {
        if !content.contains("MV-0912\" LoadProcedureStyle") {
            return content;
        }
        let steps = content.find("<LoadProcedures>").unwrap();
        let end = content.find("<Options").unwrap();
        let memory = |offset, bit| {
            format!(
                r#"<Memory CodeSegment="M-00FA_A-AF12-01-0000_AS-0100" Offset="{offset}" BitOffset="{bit}" />"#
            )
        };
        let property = |id, bit| {
            format!(r#"<Property ObjectType="6" PropertyId="{id}" Offset="0" BitOffset="{bit}" />"#)
        };
        format!("{}{}", &content[..steps], &content[end..])
            .replace("MV-0912", mask)
            .replace("MergedProcedure", "DefaultProcedure")
            .replace(r#"LineCoupler0912NewProgrammingStyle="true""#, "")
            .replace(
                "<Code />",
                r#"<Code><AbsoluteSegment Id="M-00FA_A-AF12-01-0000_AS-0100" Address="256" Size="256" /></Code>"#,
            )
            .replace(&property(54, 6), &memory(28, 6))
            .replace(&property(54, 3), &memory(27, 3))
            .replace(&property(201, 7), &memory(18, 7))
    })
}

fn old_coupler(mask: u16) -> Shared {
    let mut device = SimulatedDevice::new(parse_address("1.1.0").unwrap(), mask);
    device.is_old_coupler = true;
    // What another project has left.
    device.memory[0x0119] = 0xFF;
    device.memory[0x0300] = 0xFF;
    device.memory[0x0FFF] = 0xFF;
    Simulator::new(device)
}

/// Loads the coupler, then changes a setting and the links of other devices.
#[test]
fn loads_both_units_of_an_old_coupler() {
    for (mask, name) in [(0x0911, "MV-0911"), (0x0912, "MV-0912")] {
        let simulator = old_coupler(mask);
        let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
        let mut project = old_project(name);
        for device in [BELOW, OTHER_LINE] {
            project.add_link(device, SWITCH, &group(3)).unwrap();
        }
        full(&project).unwrap().program(&mut tunnel).unwrap();
        {
            let device = &lock(&simulator).device;
            for unit in [&device.memory, &device.second_memory] {
                assert_eq!(unit[0x0112], 1);
                assert_eq!(unit[0x011A..0x011D], [0xFF, 0x00, 0xFF]);
                assert_eq!(unit[0x010D], 0xFF);
            }
            // It did not clear the table by itself.
            let table = &device.memory[0x0200..0x1000];
            let used = (0x0200..).zip(table).filter(|(_, byte)| **byte != 0);
            let used: Vec<(usize, u8)> = used.map(|(at, byte)| (at, *byte)).collect();
            assert_eq!(used, [(0x0340, 0x08), (0x0700, 0x02)]);
            assert_eq!((device.memory[0x0119], device.restarts), (0xFE, 1));
        }

        let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
        project
            .set_parameter(LINE_COUPLER, ROUTING, "2", "en")
            .unwrap();
        let change = job(&project, &old);
        let before = change.read(&mut tunnel).unwrap();
        let changes = change.changes(&before);
        let places: Vec<_> = changes.iter().map(|c| format_place(c.address)).collect();
        assert_eq!(places, ["0x011C", "2:0x011C"]);
        change.program(&mut tunnel, &before, &mut false).unwrap();
        {
            let device = &lock(&simulator).device;
            let found = (device.memory[0x011C], device.second_memory[0x011C]);
            assert_eq!((found, device.restarts), ((0xFE, 0xFE), 1));
        }

        // A coupler that clears its table gets the other addresses again too.
        lock(&simulator).device.clears_filter_table = true;
        let old = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
        for device in [BELOW, OTHER_LINE] {
            project.add_link(device, SWITCH, &group(5)).unwrap();
        }
        let change = job(&project, &old);
        let before = change.read(&mut tunnel).unwrap();
        change.program(&mut tunnel, &before, &mut false).unwrap();
        let device = &lock(&simulator).device;
        assert_eq!(device.memory[0x0700], 2);
        assert_ne!(device.memory[0x0340], 0);
        assert_eq!((device.memory[0x011C], device.restarts), (0xFE, 2));
    }
}

#[test]
fn an_old_coupler_of_another_type_is_refused() {
    let simulator = old_coupler(0x0911);
    let mut tunnel = Tunnel::connect(serve(&simulator)).unwrap();
    let result = full(&old_project("MV-0910")).unwrap().program(&mut tunnel);
    assert!(
        matches!(result, Err(Error::WrongDevice { .. })),
        "{result:?}"
    );
    assert_eq!(lock(&simulator).device.restarts, 0);
    let unknown = full(&old_project("MV-0900"));
    assert!(matches!(unknown, Err(Error::Unsupported(_))));
}
