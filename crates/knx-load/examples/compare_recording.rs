//! Compares the telegrams of KnxCraft with a recording of ETS.
//!
//! `cargo run -p knx-load --example compare_recording -- <log of knx-sim> <device address>
//! <project>@<first line>-<last line>... [<object>/<property>=<hex>]... [mem/<address>=<hex>]...
//! [second/<address>=<hex>]...`
//!
//! Each project was exported after the download in these lines. The first
//! download loads everything, the others only what has changed. Nothing is sent
//! to a real device: the other side is a simulated one.
//!
//! For system type 0x07B0, give `4/13=` with the application if the device had it
//! already before the first download. Then ETS loads only settings and links. It writes
//! more bytes in one telegram there. So writes that follow each other are
//! compared as one. For settings at addresses above 0xFFFF, bytes that the device
//! has already are left out: ETS repeats some of them.
//!
//! For the system types 0x0701 and 0x0012 (bus coupling unit 1), all bytes that the device has already are left out: ETS
//! reads the memory first and writes only what differs.
//!
//! An interface of system type 0x0012 has the first state from the start, and
//! only the later downloads are compared.

use std::collections::HashMap;
use std::error::Error;
use std::net::UdpSocket;
use std::thread;

use knx_ip::{Direction, Telegram, Tunnel, describe, parse_address};
use knx_load::{FullDownload, Job, jobs};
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
    let mut properties = Vec::new();
    let mut memory_content: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut second_content: Vec<(usize, Vec<u8>)> = Vec::new();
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
            if object == "second" {
                second_content.push((usize::from_str_radix(id, 16)?, value));
                continue;
            }
            if object == "mem" {
                memory_content.push((usize::from_str_radix(id, 16)?, value));
                continue;
            }
            let key = (object.parse()?, id.parse()?);
            properties.push((key, value));
        }
    }

    let mask_version = steps.first().ok_or(USAGE)?.0.1.mask_version;
    let is_system_b = mask_version == 0x07B0;
    let mut simulated = SimulatedDevice::new(number, mask_version);
    let has_application = is_system_b && properties.iter().any(|(key, _)| *key == (4, 13));
    if !has_application {
        simulated.load_states = [0; 5];
    }
    simulated.properties.extend(properties);
    for (start, value) in &memory_content {
        simulated.memory[*start..][..value.len()].copy_from_slice(value);
    }
    for (start, value) in &second_content {
        simulated.second_memory[*start..][..value.len()].copy_from_slice(value);
    }
    let first = &steps[0].0.1;
    let is_old_coupler =
        simulated.is_old_coupler || mask_version == 0x0912 && !first.has_new_coupler_style;
    simulated.is_old_coupler = is_old_coupler;
    // As in the simulator of the recordings.
    simulated.clears_filter_table = is_old_coupler;
    let is_interface = mask_version == 0x0012 && first.has_extended_memory;
    let is_bcu_1 = mask_version == 0x0012 && !is_interface;
    if is_interface {
        let image = &steps[0].0.1;
        let settings = &image.segments[0];
        let start = settings.kind.start() as usize;
        simulated.memory[start..][..settings.data.len()].copy_from_slice(&settings.data);
        let [_, manufacturer] = image.manufacturer.to_be_bytes();
        let [high, low] = image.application_number.to_be_bytes();
        let application = [manufacturer, high, low, image.application_version];
        simulated.memory[0x0104..0x0108].copy_from_slice(&application);
    }
    let simulator = Simulator::new(simulated);
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let interface = socket.local_addr()?;
    thread::spawn(move || knx_sim::serve_udp(&simulator, &socket));
    let mut tunnel = Tunnel::connect(interface)?;
    let mut is_same = true;
    let memory = || {
        let has_only_changes = mask_version == 0x0701 || is_bcu_1;
        Memory {
            has_only_changes,
            has_control: mask_version == 0x0701,
            // The simulated device starts like this.
            fill: has_only_changes.then_some(0),
            ..Memory::default()
        }
    };
    let (mut our_memory, mut their_memory) = (memory(), memory());
    for (index, ((device, image), lines)) in steps.iter().enumerate() {
        if index == 0 && is_interface {
            continue;
        }
        let start = tunnel.recording().len();
        if index == 0 && has_application {
            let job = Job::with_links(image, image, true)?;
            let before = job.read(&mut tunnel)?;
            job.program(&mut tunnel, &before, &mut false)?;
        } else if index == 0 {
            FullDownload::new(image)?.program(&mut tunnel)?;
        } else {
            let (old_device, old_image) = &steps[index - 1].0;
            let (new, old) = jobs((device, image), (old_device, old_image))?;
            let before = old.read(&mut tunnel)?;
            new.program(&mut tunnel, &before, &mut false)?;
        }
        let mut ours = changes(sent(&tunnel.recording()[start..]), &mut our_memory);
        let theirs = lines.iter().filter_map(|line| {
            let text = line.split_once("> ")?.1;
            Some(text.rsplit_once("  [")?.0.trim_end().to_owned())
        });
        let mut theirs = changes(theirs, &mut their_memory);
        if is_old_coupler {
            without_clearing(&mut ours);
            without_clearing(&mut theirs);
        }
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

/// ETS clears the filter table of an old coupler with a program of its own, between
/// two restarts. KnxCraft writes zeros instead. That leaves one restart of each.
fn without_clearing(texts: &mut Vec<String>) {
    let is_restart = |text: &String| text.ends_with(" Restart");
    if let (Some(first), Some(last)) = (
        texts.iter().position(is_restart),
        texts.iter().rposition(is_restart),
    ) {
        texts.drain(first..last);
    }
    // The byte that shows whether the table was cleared, and the services for it.
    texts.retain(|text| !text.contains(" 0x3C3 01 04 24") && !text.contains(" 0x3C0"));
}

/// The settings that a simulated device has after all writes so far.
#[derive(Default)]
struct Memory {
    /// ETS leaves out what the device has already.
    has_only_changes: bool,
    has_control: bool,
    fill: Option<u8>,
    bytes: HashMap<usize, u8>,
}

impl Memory {
    /// Whether this changes the device, as far as it is known.
    fn write(&mut self, address: usize, byte: u8) -> bool {
        let before = self.bytes.insert(address, byte).or(self.fill);
        // The start of the load control of 0x0701 is an action.
        let counts_always = match self.has_only_changes {
            true => self.has_control && (0x0104..0x010F).contains(&address),
            false => address <= 0xFFFF,
        };
        counts_always || before != Some(byte)
    }
}

/// Everything that is written, and the restart.
fn changes(texts: impl Iterator<Item = String>, memory: &mut Memory) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut end = None;
    // The last ones are for a coupler: its filter table and its second unit.
    let services = [
        "Write", " Restart", " 0x2C7 ", " 0x3C0", " 0x3C3 ", " 0x3CA ",
    ];
    for text in texts.filter(|text| services.iter().any(|name| text.contains(name))) {
        let Some((start, bytes)) = memory_write(&text) else {
            // The device fills its memory for the settings: mode 1 and the byte.
            if let Some((_, reserve)) =
                text.split_once("object 4 property 5 start 1 count 1 03 0B ")
                && let Some(["01", fill]) = reserve
                    .split(' ')
                    .skip(4)
                    .take(2)
                    .collect::<Vec<_>>()
                    .get(..)
            {
                memory.fill = u8::from_str_radix(fill, 16).ok();
                memory.bytes.clear();
            }
            end = None;
            found.push(text);
            continue;
        };
        for (address, byte) in (start..).zip(bytes.split(' ')) {
            let value = u8::from_str_radix(byte, 16).unwrap_or_default();
            if !memory.write(address, value) {
                continue;
            }
            match found.last_mut().filter(|_| end == Some(address)) {
                Some(last) => {
                    last.push(' ');
                    last.push_str(byte);
                }
                None => found.push(format!("memory 0x{address:04X}: {byte}")),
            }
            end = Some(address + 1);
        }
    }
    found
}

fn memory_write(text: &str) -> Option<(usize, &str)> {
    let (_, write) = text.split_once("MemoryWrite 0x")?;
    let (start, rest) = write.split_once(' ')?;
    let (_, bytes) = rest.split_once(") ")?;
    Some((usize::from_str_radix(start, 16).ok()?, bytes))
}
