//! A made-up house for tests and for trying the app without a real project.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::SimpleFileOptions;
use zip::{AesMode, ZipWriter};

macro_rules! sample {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../knx-project/tests/fixtures/sample/",
            $name
        ))
    };
}

pub const PASSWORD: &str = "KnxCraft-Tëst 1!";
/// The form in which ETS 6 uses the password for the ZIP file.
const DERIVED: &str = "CBWAMzXRkTnN5TuDogfeRYpps8Zg8KX3BEgNWvlRnnw=";

const PROGRAM: &str = "M-00FA_A-AF01-10-0000";
const HEADER: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
    <KNX xmlns=\"http://knx.org/xml/project/23\"><Project Id=\"P-0001\"><Installations><Installation Name=\"\">\n";

struct Room {
    name: &'static str,
    /// Names of the two channels of its actuator.
    channels: [&'static str; 2],
}

const FLOORS: [(&str, &str, &[Room]); 2] = [
    (
        "Erdgeschoss",
        "EG",
        &[
            Room {
                name: "Küche",
                channels: ["Deckenlicht", "Arbeitsplatte"],
            },
            Room {
                name: "Wohnzimmer",
                channels: ["Deckenlicht", "Stehlampe"],
            },
            Room {
                name: "Flur",
                channels: ["Wandlicht", "Garderobe"],
            },
        ],
    ),
    (
        "Obergeschoss",
        "OG",
        &[
            Room {
                name: "Bad",
                channels: ["Spiegel", "Deckenlicht"],
            },
            Room {
                name: "Schlafzimmer",
                channels: ["Deckenlicht", "Leselampe"],
            },
        ],
    ),
];

/// Two floors with five rooms, seven devices and eleven group addresses.
fn installation() -> String {
    let (mut devices, mut spaces, mut groups) = (String::new(), String::new(), String::new());
    let (mut device, mut group) = (0, 1);
    for (floor, (name, short, rooms)) in FLOORS.iter().enumerate() {
        let start = 2048 + 256 * (floor + 1);
        let _ = write!(
            spaces,
            "<Space Type=\"Floor\" Id=\"P-0001-0_BP-{}\" Name=\"{name}\">",
            floor + 10
        );
        let _ = write!(
            groups,
            "<GroupRange Id=\"P-0001-0_GR-{}\" RangeStart=\"{start}\" RangeEnd=\"{}\" Name=\"{short}\">",
            floor + 10,
            start + 255
        );
        for (index, room) in rooms.iter().enumerate() {
            device += 1;
            let mut settings = String::new();
            let mut objects = String::new();
            for (channel, light) in room.channels.iter().enumerate() {
                group += 1;
                let instance = format!("MD-1_M-1_MI-{}", channel + 1);
                let _ = write!(
                    groups,
                    "<GroupAddress Id=\"P-0001-0_GA-{group}\" Address=\"{}\" Name=\"{} {light}\" \
                     DatapointType=\"DPST-1-1\" Description=\"Schalten\" />",
                    start + index * 10 + channel + 1,
                    room.name
                );
                let _ = write!(
                    settings,
                    "<ParameterInstanceRef RefId=\"{PROGRAM}_{instance}_P-1_R-1\" Value=\"{light}\" />\
                     <ParameterInstanceRef RefId=\"{PROGRAM}_{instance}_P-2_R-1\" Value=\"{}\" />",
                    channel
                );
                let _ = write!(
                    objects,
                    "<ComObjectInstanceRef RefId=\"{instance}_O-1-0_R-1\" Links=\"GA-{group} GA-1\" />"
                );
            }
            let _ = writeln!(
                devices,
                "<DeviceInstance Id=\"P-0001-0_DI-{device}\" Address=\"{}\" Name=\"Aktor {name}\" \
                 Description=\"\" Comment=\"{{\\rtf1 Verteiler, Reihe {device}\\par}}\" \
                 SerialNumber=\"APoAAAE{device}\" LastModified=\"2026-12-01T10:00:0{device}.123Z\" \
                 ApplicationProgramLoaded=\"true\" CommunicationPartLoaded=\"true\" ParametersLoaded=\"true\" \
                 ProductRefId=\"M-00FA_H-1-1_P-SW2\" \
                 Hardware2ProgramRefId=\"M-00FA_H-1-1_HP-AF01-10-0000\">\
                 <ParameterInstanceRefs><ParameterInstanceRef RefId=\"{PROGRAM}_P-1_R-1\" Value=\"2\" />\
                 {settings}</ParameterInstanceRefs>\
                 <ComObjectInstanceRefs>{objects}</ComObjectInstanceRefs></DeviceInstance>",
                device * 10,
                name = room.name,
            );
            let _ = write!(
                spaces,
                "<Space Type=\"Room\" Id=\"P-0001-0_BP-{}\" Name=\"{}\">\
                 <DeviceInstanceRef RefId=\"P-0001-0_DI-{device}\" /></Space>",
                device + 20,
                room.name
            );
        }
        spaces.push_str("</Space>");
        groups.push_str("</GroupRange>\n");
    }
    // One without a room, and one without a line, address and product data.
    format!(
        "{HEADER}<Topology><Area Id=\"P-0001-0_A-1\" Address=\"1\" Name=\"Haus\">\
         <Line Id=\"P-0001-0_L-1\" Address=\"1\" Name=\"Hauptlinie\">\
         <Segment Id=\"P-0001-0_S-1\" Number=\"0\" MediumTypeRefId=\"MT-0\">{devices}\
         <DeviceInstance Id=\"P-0001-0_DI-8\" Address=\"80\" Name=\"\" Description=\"Reserve\" \
         ProductRefId=\"M-00FA_H-1-1_P-SW2\" Hardware2ProgramRefId=\"M-00FA_H-1-1_HP-AF01-10-0000\" />\
         </Segment></Line></Area>\
         <UnassignedDevices><DeviceInstance Id=\"P-0001-0_DI-9\" Name=\"Neues Gerät\" \
         ProductRefId=\"M-00FB_H-9-1_P-X\" Hardware2ProgramRefId=\"\" /></UnassignedDevices></Topology>\n\
         <Locations><Space Type=\"Building\" Id=\"P-0001-0_BP-1\" Name=\"Musterhaus\">{spaces}</Space></Locations>\n\
         <GroupAddresses><GroupRanges>\
         <GroupRange Id=\"P-0001-0_GR-1\" RangeStart=\"2048\" RangeEnd=\"4095\" Name=\"Licht\">\
         <GroupRange Id=\"P-0001-0_GR-2\" RangeStart=\"2048\" RangeEnd=\"2303\" Name=\"Zentral\">\
         <GroupAddress Id=\"P-0001-0_GA-1\" Address=\"2049\" Name=\"Alles aus\" Central=\"true\" DatapointType=\"DPST-1-1\" />\
         </GroupRange>{groups}</GroupRange></GroupRanges></GroupAddresses>\n\
         </Installation></Installations></Project></KNX>"
    )
}

fn zip(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub fn project(is_protected: bool) -> Vec<u8> {
    let options = SimpleFileOptions::default();
    let installation = installation();
    let info = sample!("project.xml").replace("Haus &lt;Muster&gt;", "Musterhaus");
    let mut files = vec![
        ("knx_master.xml", sample!("master.xml").as_bytes()),
        ("M-00FA/Hardware.xml", sample!("hardware.xml").as_bytes()),
        (
            "M-00FA/M-00FA_A-AF01-10-0000.xml",
            sample!("program.xml").as_bytes(),
        ),
    ];
    let inner;
    if is_protected {
        inner = zip(
            &[
                ("project.xml", info.as_bytes()),
                ("0.xml", installation.as_bytes()),
            ],
            options.with_aes_encryption(AesMode::Aes256, DERIVED),
        );
        files.push(("P-0001.zip", &inner));
    } else {
        files.push(("P-0001/project.xml", info.as_bytes()));
        files.push(("P-0001/0.xml", installation.as_bytes()));
    }
    zip(&files, options)
}

/// A product file. Its product is from this manufacturer, if there is one.
#[allow(dead_code)]
pub fn products(manufacturer: Option<&str>) -> Vec<u8> {
    let options = SimpleFileOptions::default();
    let Some(id) = manufacturer else {
        return zip(
            &[("knx_master.xml", sample!("master.xml").as_bytes())],
            options,
        );
    };
    let master = sample!("master.xml").replace("M-00FA", id);
    let master = master.replace("Muster", "Neu");
    let hardware = sample!("hardware.xml").replace("M-00FA", id);
    let program = sample!("program.xml").replace("M-00FA", id);
    let hardware_path = format!("{id}/Hardware.xml");
    let program_path = format!("{id}/{}.xml", PROGRAM.replace("M-00FA", id));
    let files = [
        ("knx_master.xml", master.as_bytes()),
        (&hardware_path, hardware.as_bytes()),
        (&program_path, program.as_bytes()),
    ];
    zip(&files, options)
}
