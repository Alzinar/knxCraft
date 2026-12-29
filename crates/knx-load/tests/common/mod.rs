//! A made-up push button, in a project and on the simulated bus.

use std::io::{Cursor, Write};
use std::net::{SocketAddr, UdpSocket};
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use knx_ip::crypto;
use knx_sim::{Shared, SimulatedDevice, Simulator};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const DEVICE: u16 = 0x1105;
/// Start of the memory with the settings.
pub const START: usize = 0x5004;
/// The memory of the button after a download by ETS: startup time 20 s,
/// brightness 9, colour off, no lock. The value of the hidden setting at offset
/// 5 is not in it, and unused memory has its fixed content.
pub const LOADED_MEMORY: [u8; 16] = [
    0x00, 0x14, 0x02, 0x09, 0x00, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
];

/// The tables without links, as a full download by ETS leaves them: address and
/// content. The object 1 is hidden.
pub const LOADED_TABLES: [(usize, &[u8]); 3] = [
    (0x4000, &[1, 0x11, 0x05]),
    (0x4201, &[0]),
    (
        0x4400,
        &[
            3, 7, 0, 7, 0x10, 0x43, 0, 7, 0x11, 0xDB, 0, 7, 0x12, 0xDB, 0, 0,
        ],
    ),
];

pub fn project_archive() -> Vec<u8> {
    archive_with_code(Some(&STANDARD.encode(crypto::device_key("device"))))
}

/// `code` is what the project stores for the identity of the interface.
pub fn archive_with_code(code: Option<&str>) -> Vec<u8> {
    archive(code, include_str!("../fixtures/program.xml"))
}

/// The project with a change in the product data.
#[allow(dead_code)]
pub fn archive_with_program(from: &str, to: &str) -> Vec<u8> {
    let program = include_str!("../fixtures/program.xml");
    assert!(program.contains(from), "{from}");
    archive(None, &program.replace(from, to))
}

fn archive(code: Option<&str>, program: &str) -> Vec<u8> {
    let attribute = r#" LoadedDeviceAuthenticationCodeHash="@DEVICE@""#;
    let code = code.map(|code| attribute.replace("@DEVICE@", code));
    let installation = include_str!("../fixtures/0.xml")
        .replace("@USER@", &STANDARD.encode(crypto::user_key("tunnel")))
        .replace(attribute, &code.unwrap_or_default());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        ("knx_master.xml", include_str!("../fixtures/master.xml")),
        (
            "M-00FA/Hardware.xml",
            include_str!("../fixtures/hardware.xml"),
        ),
        ("M-00FA/M-00FA_A-AF02-01-0000.xml", program),
        (
            "P-0002/project.xml",
            include_str!("../fixtures/project.xml"),
        ),
        ("P-0002/0.xml", &installation),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub fn button() -> Shared {
    let mut device = SimulatedDevice::new(DEVICE, 0x0705);
    device.memory[START..START + 16].copy_from_slice(&LOADED_MEMORY);
    for (address, table) in LOADED_TABLES {
        device.memory[address..address + table.len()].copy_from_slice(table);
    }
    device
        .properties
        .insert((0, 78), vec![0, 0, 0, 0, 0x0A, 0x01]);
    device.properties.insert((0, 12), vec![0x00, 0xFA]);
    device
        .properties
        .insert((3, 13), vec![0x00, 0xFA, 0xAF, 0x02, 0x01]);
    Simulator::new(device)
}

pub fn serve(simulator: &Shared) -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let simulator = simulator.clone();
    thread::spawn(move || knx_sim::serve_udp(&simulator, &socket));
    address
}
