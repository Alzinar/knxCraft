//! For trying the diagnostics view without a real bus: writes a made-up house,
//! and plays a KNX IP interface on whose bus its devices send telegrams.
//!
//! `cargo run -p knx-app --example simulated_bus -- <new.knxproj>`

#[path = "../tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use std::io::Write;
use std::net::UdpSocket;
use std::thread;
use std::time::Duration;

use knx_sim::{SimulatedDevice, Simulator, lock};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("give the path of the new file")?;
    std::fs::File::create_new(&path)?.write_all(&common::project(false))?;
    let socket = UdpSocket::bind("127.0.0.1:3671")?;
    println!("{path}: the bus is reachable through the interface 127.0.0.1");
    let simulator = Simulator::new(SimulatedDevice::new(0x1163, 0x0705));
    let bus = simulator.clone();
    thread::spawn(move || {
        for count in 0..=u16::MAX {
            // One of the five actuators, and one of its two channels
            let (room, channel) = (count % 5, count / 5 % 2);
            let floor = room / 3;
            let group = 0x0901 + floor * 256 + (room - floor * 3) * 10 + channel;
            let source = 0x1100 + (room + 1) * 10;
            let value = (count / 10 % 2) as u8;
            let service = if count % 7 == 6 { 0 } else { 0x80 | value };
            lock(&bus).send_to_group(source, group, &[0, service]);
            thread::sleep(Duration::from_millis(700));
        }
    });
    knx_sim::serve_udp(&simulator, &socket)?;
    Ok(())
}
