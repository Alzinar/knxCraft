//! Compares the telegrams of KnxCraft with a recording of ETS.
//!
//! `cargo run -p knx-load --example compare_recording -- <log of knx-sim> <device address>
//! <project>@<first line>-<last line>... [<object>/<property>=<hex>]...`
//!
//! Each project was exported after the download in these lines. The first
//! download loads everything, the others only what has changed. Nothing is sent
//! to a real device: the other side is a simulated one.

use std::error::Error;
use std::net::UdpSocket;
use std::thread;

use knx_ip::{Direction, Telegram, Tunnel, describe, parse_address};
use knx_load::{FullDownload, jobs};
use knx_project::{Device, DeviceImage, ProjectFile};
use knx_sim::{SimulatedDevice, Simulator};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "give a log, an address, and <project>@<first line>-<last line>...";

fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let log = std::fs::read_to_string(arguments.next().ok_or(USAGE)?)?;
    let log: Vec<&str> = log.lines().collect();
    let address = arguments.next().ok_or(USAGE)?;
    let number = parse_address(&address).ok_or(USAGE)?;
    let mut simulated = SimulatedDevice::new(number, 0x0705);
    simulated.load_states = [0; 5];
    let mut steps = Vec::new();
    for argument in arguments {
        if let Some((path, lines)) = argument.rsplit_once('@') {
            let (first, last) = lines.split_once('-').ok_or(USAGE)?;
            let lines = first.parse::<usize>()? - 1..last.parse()?;
            steps.push((state(path, &address)?, log.get(lines).ok_or(USAGE)?));
        } else {
            let (key, value) = argument.split_once('=').ok_or(USAGE)?;
            let (object, id) = key.split_once('/').ok_or(USAGE)?;
            let value = (0..value.len() / 2).map(|i| u8::from_str_radix(&value[2 * i..][..2], 16));
            let value = value.collect::<std::result::Result<Vec<_>, _>>()?;
            let key = (object.parse()?, id.parse()?);
            simulated.properties.insert(key, value);
        }
    }

    let simulator = Simulator::new(simulated);
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let interface = socket.local_addr()?;
    thread::spawn(move || knx_sim::serve_udp(&simulator, &socket));
    let mut tunnel = Tunnel::connect(interface)?;
    let mut is_same = true;
    for (index, ((device, image), lines)) in steps.iter().enumerate() {
        let start = tunnel.recording().len();
        if index == 0 {
            FullDownload::new(image)?.program(&mut tunnel)?;
        } else {
            let (old_device, old_image) = &steps[index - 1].0;
            let (new, old) = jobs((device, image), (old_device, old_image))?;
            let before = old.read(&mut tunnel)?;
            new.program(&mut tunnel, &before, &mut false)?;
        }
        let ours = changes(sent(&tunnel.recording()[start..]));
        let theirs = lines.iter().filter_map(|line| {
            let text = line.split_once("> ")?.1;
            Some(text.rsplit_once("  [")?.0.trim_end().to_owned())
        });
        let theirs = changes(theirs);
        let first = ours.iter().zip(&theirs).position(|(a, b)| a != b);
        println!(
            "{}: KnxCraft {}, ETS {} telegrams that change the device",
            index + 1,
            ours.len(),
            theirs.len()
        );
        if ours != theirs {
            is_same = false;
            let first = first.unwrap_or(ours.len().min(theirs.len()));
            println!("  first difference at {first}");
            for (name, list) in [("KnxCraft", &ours), ("ETS", &theirs)] {
                for text in list.iter().skip(first.saturating_sub(1)).take(4) {
                    println!("  {name}: {text}");
                }
            }
        }
    }
    println!("{}", if is_same { "the same" } else { "different" });
    Ok(())
}

fn state(path: &str, address: &str) -> Result<(Device, DeviceImage)> {
    let project = ProjectFile::open(path)?;
    let devices = project.devices("en")?;
    let mut devices = devices.into_iter();
    let device = devices.find(|d| d.address == address);
    let device = device.ok_or("the project does not have the device")?;
    let image = project.device_image(&device.id)?;
    Ok((device, image))
}

fn sent(recording: &[Telegram]) -> impl Iterator<Item = String> {
    recording
        .iter()
        .filter(|telegram| telegram.direction == Direction::Sent)
        .map(|telegram| describe(&telegram.cemi))
}

/// Everything that is written, and the restart.
fn changes(texts: impl Iterator<Item = String>) -> Vec<String> {
    texts
        .filter(|text| text.contains("Write") || text.ends_with(" Restart"))
        .collect()
}
