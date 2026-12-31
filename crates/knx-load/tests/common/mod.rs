//! A made-up push button, in a project and on the simulated bus.

use std::io::{Cursor, Write};
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use knx_ip::crypto;
use knx_sim::{Shared, SimulatedDevice, Simulator, lock};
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
        &[3, 7, 0, 7, 0x10, 0x43, 0, 7, 0x11, 0xDB, 0, 0, 0, 0, 0, 0],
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
    archive_with_changes(&[(from, to)])
}

/// The project with several changes in the product data.
#[allow(dead_code)]
pub fn archive_with_changes(changes: &[(&str, &str)]) -> Vec<u8> {
    let mut program = include_str!("../fixtures/program.xml").to_owned();
    for (from, to) in changes {
        assert!(program.contains(from), "{from}");
        program = program.replace(from, to);
    }
    archive(None, &program)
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

/// A connection to the simulator that breaks down.
#[allow(dead_code)]
pub struct Cut {
    pub address: SocketAddr,
    /// The device after each datagram: load states, first byte of the address
    /// table, and restarts.
    pub states: Arc<Mutex<Vec<State>>>,
}

pub type State = ([u8; 4], u8, usize);

/// Passes on this many datagrams, counted in both directions, and loses all
/// that follow.
#[allow(dead_code)]
pub fn serve_cut(simulator: &Shared, limit: usize) -> Cut {
    let front = UdpSocket::bind("127.0.0.1:0").unwrap();
    let back = UdpSocket::bind("127.0.0.1:0").unwrap();
    back.connect(serve(simulator)).unwrap();
    let address = front.local_addr().unwrap();
    let states = Arc::new(Mutex::new(Vec::new()));
    let client = Arc::new(Mutex::new(None));
    let may_pass = {
        let (simulator, states) = (simulator.clone(), states.clone());
        move || {
            let device = &lock(&simulator).device;
            let mut states = states.lock().unwrap();
            states.push((device.load_states, device.memory[0x4000], device.restarts));
            states.len() <= limit
        }
    };
    let (front2, back2) = (front.try_clone().unwrap(), back.try_clone().unwrap());
    let (client2, may_pass2) = (client.clone(), may_pass.clone());
    thread::spawn(move || {
        let mut buffer = [0; 2048];
        while let Ok((length, sender)) = front.recv_from(&mut buffer) {
            *client.lock().unwrap() = Some(sender);
            if may_pass() {
                back.send(&buffer[..length]).unwrap();
            }
        }
    });
    thread::spawn(move || {
        let mut buffer = [0; 2048];
        while let Ok(length) = back2.recv(&mut buffer) {
            if may_pass2() {
                let client = client2.lock().unwrap().expect("the client asks first");
                front2.send_to(&buffer[..length], client).unwrap();
            }
        }
    });
    Cut { address, states }
}
