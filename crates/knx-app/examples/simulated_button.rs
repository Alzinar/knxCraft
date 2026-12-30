//! For trying to program without a real device: writes a project with a push
//! button, and plays the button and its KNX IP interface on this computer.
//!
//! `cargo run -p knx-app --example simulated_button -- <new.knxproj>`

#[path = "../../knx-load/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use std::io::Write;
use std::net::UdpSocket;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("give the path of the new file")?;
    std::fs::File::create_new(&path)?.write_all(&common::project_archive())?;
    let socket = UdpSocket::bind("127.0.0.1:3671")?;
    println!("{path}: the button is reachable through the interface 127.0.0.1");
    knx_sim::serve_udp(&common::button(), &socket)?;
    Ok(())
}
