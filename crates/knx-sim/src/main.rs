//! Records what ETS or KnxCraft sends to a device, without any real device.

use std::fs::File;
use std::io::Write;
use std::net::UdpSocket;
use std::process::ExitCode;
use std::time::Instant;

use knx_sim::{SimulatedDevice, Simulator, lock};

const USAGE: &str = "\
knx-sim <device address> <mask version> <log file> [<object>/<property>=<hex>]...

Simulates a KNXnet/IP interface at 127.0.0.1:3671 with one device behind it and
writes every telegram to the log file. With `new` as the address, the device is
empty and waits for its individual address with the programming button pressed.
With `mem/<address>=<hex>`, the memory has this content from the start.
For a coupler, `second/<address>=<hex>` does the same for its second bus coupling unit.
The mask version `0912-old` stands for a coupler 0912 with its settings in the memory.

Example: knx-sim 1.1.2 0705 log.txt 0/78=000000000A01";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((device, log)) = options(&arguments) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(device, &log) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn options(arguments: &[String]) -> Option<(SimulatedDevice, String)> {
    let [address, mask, log, properties @ ..] = arguments else {
        return None;
    };
    let (mask, is_old_coupler) = match mask.strip_suffix("-old") {
        Some(mask) => (mask, true),
        None => (mask.as_str(), false),
    };
    let mask = u16::from_str_radix(mask, 16).ok()?;
    let mut device = if address == "new" {
        SimulatedDevice::empty(mask)
    } else {
        SimulatedDevice::new(knx_ip::parse_address(address)?, mask)
    };
    device.is_old_coupler |= is_old_coupler;
    for property in properties {
        let (key, value) = property.split_once('=')?;
        let (object, id) = key.split_once('/')?;
        let value = (0..value.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(value.get(i..i + 2)?, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        if object == "mem" || object == "second" {
            let start = usize::from_str_radix(id, 16).ok()?;
            let memory = match object {
                "mem" => &mut device.memory,
                _ => &mut device.second_memory,
            };
            let target = memory.get_mut(start..start + value.len())?;
            target.copy_from_slice(&value);
            continue;
        }
        device
            .properties
            .insert((object.parse().ok()?, id.parse().ok()?), value);
    }
    Some((device, log.clone()))
}

fn run(device: SimulatedDevice, log: &str) -> std::io::Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:3671")?;
    let mut log = File::create(log)?;
    let simulator = Simulator::new(device);
    let start = Instant::now();
    lock(&simulator).recorder = Some(Box::new(move |is_sent, cemi| {
        let time = start.elapsed().as_secs_f32();
        let direction = if is_sent { ">" } else { "<" };
        let hex: String = cemi.iter().map(|b| format!("{b:02X}")).collect();
        let text = knx_ip::describe(cemi);
        // A full disk must not stop the interface.
        let _ = writeln!(log, "{time:9.3} {direction} {text}  [{hex}]");
    }));
    println!("127.0.0.1:3671");
    knx_sim::serve_udp(&simulator, &socket)
}
