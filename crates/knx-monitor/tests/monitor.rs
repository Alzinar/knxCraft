//! Listens to the simulated bus, with the made-up house of the app.

#[path = "../../knx-app/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use knx_ip::Interface;
use knx_monitor::{Column, Filter, Language, Names, Recorder, Row, State, Telegram};
use knx_project::ProjectFile;
use knx_sim::{Shared, SimulatedDevice, Simulator, lock};

const KITCHEN: u16 = 0x110A;
const LIVING_ROOM: u16 = 0x1114;
/// 1/0/1, 1/1/1 and 1/1/11
const ALL_OFF: u16 = 0x0801;
const KITCHEN_LIGHT: u16 = 0x0901;
const LIVING_ROOM_LIGHT: u16 = 0x090B;

fn start() -> (Shared, Recorder, Arc<AtomicUsize>) {
    let simulator = Simulator::new(SimulatedDevice::new(0x1105, 0x0705));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let interface = Interface {
        host: "127.0.0.1".to_owned(),
        port: socket.local_addr().unwrap().port(),
        user: None,
    };
    let shared = simulator.clone();
    thread::spawn(move || knx_sim::serve_udp(&shared, &socket));
    let news = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&news);
    let recorder = Recorder::start(interface, move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    wait(|| matches!(recorder.state(), State::Connected));
    (simulator, recorder, news)
}

fn wait(mut is_ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is_ready() {
        assert!(Instant::now() < end, "it does not happen");
        thread::sleep(Duration::from_millis(5));
    }
}

fn receive(recorder: &Recorder, count: usize) -> Vec<Telegram> {
    let mut found = Vec::new();
    wait(|| {
        found.extend(recorder.take());
        found.len() >= count
    });
    assert_eq!(found.len(), count);
    found
}

fn names() -> (ProjectFile, Names) {
    let file = ProjectFile::from_bytes(common::project(false)).unwrap();
    let devices = file.devices("de").unwrap();
    let groups = file.groups();
    let names = Names::new(
        groups.style(),
        &groups.ranges().unwrap(),
        &file.buildings(),
        &devices,
    );
    (file, names)
}

fn without_time(row: &Row) -> Vec<&str> {
    row.0[1..].iter().map(String::as_str).collect()
}

#[test]
fn shows_telegrams_with_the_names_of_the_project() {
    let (simulator, recorder, news) = start();
    {
        let mut bus = lock(&simulator);
        bus.send_to_group(KITCHEN, KITCHEN_LIGHT, &[0, 0x81]);
        bus.send_to_group(LIVING_ROOM, ALL_OFF, &[0, 0]);
        bus.send_to_group(0x1163, 0x2805, &[0, 0x40, 0x0C, 0x65]);
        bus.send_to_group(KITCHEN, 0, &[0x01, 0x40]);
    }
    let telegrams = receive(&recorder, 4);
    assert!(news.load(Ordering::Relaxed) >= 5);
    let numbers: Vec<_> = telegrams.iter().map(|t| t.number).collect();
    assert_eq!(numbers, [1, 2, 3, 4]);
    let (_, names) = names();
    let rows = telegrams.iter().map(|t| names.row(t, Language::German));
    let rows: Vec<_> = rows.collect();
    let expected = [
        [
            "1/1/1",
            "Küche Deckenlicht",
            "1.1.10",
            "Aktor Küche",
            "Write",
            "Ein",
        ],
        [
            "1/0/1",
            "Alles aus",
            "1.1.20",
            "Aktor Wohnzimmer",
            "Read",
            "",
        ],
        // The project knows neither of them.
        ["5/0/5", "", "1.1.99", "", "Response", "0x 0C 65"],
        [
            "0/0/0",
            "Alle Geräte",
            "1.1.10",
            "Aktor Küche",
            "AddressResponse",
            "",
        ],
    ];
    for (row, expected) in rows.iter().zip(expected) {
        assert_eq!(without_time(row), expected);
    }
    assert_eq!(telegrams[2].raw(), "0C 65");
    // Without a project, only the names are missing.
    let row = Names::default().row(&telegrams[0], Language::English);
    assert_eq!(
        without_time(&row),
        ["1/1/1", "", "1.1.10", "", "Write", "1"]
    );
}

#[test]
fn filters_by_columns_groups_and_places() {
    let (simulator, recorder, _) = start();
    {
        let mut bus = lock(&simulator);
        bus.send_to_group(KITCHEN, KITCHEN_LIGHT, &[0, 0x81]);
        bus.send_to_group(LIVING_ROOM, LIVING_ROOM_LIGHT, &[0, 0x80]);
        bus.send_to_group(0x1163, KITCHEN_LIGHT, &[0, 0]);
        bus.send_to_group(0x1163, ALL_OFF, &[0, 0x80]);
        bus.send_to_group(KITCHEN, 0x2805, &[0, 0x80]);
    }
    let telegrams = receive(&recorder, 5);
    let (file, names) = names();
    let shown = |filter: &Filter| -> Vec<u64> {
        let matcher = filter.matcher(&names);
        let fitting = telegrams
            .iter()
            .filter(|t| matcher.accepts(t, &names.row(t, Language::English)));
        fitting.map(|t| t.number).collect()
    };
    let by = |column: Column, text: &str| {
        let mut filter = Filter::default();
        filter.columns[column as usize] = text.to_owned();
        filter
    };
    assert_eq!(shown(&Filter::default()), [1, 2, 3, 4, 5]);
    assert_eq!(shown(&by(Column::DestinationName, "KÜCHE")), [1, 3]);
    // Also finds 1/1/11, unless it has to be the whole text.
    assert_eq!(shown(&by(Column::Destination, "1/1/1")), [1, 2, 3]);
    assert_eq!(shown(&by(Column::Destination, "=1/1/1")), [1, 3]);
    assert_eq!(shown(&by(Column::SourceName, "=")), [3, 4]);
    assert_eq!(shown(&by(Column::Service, "read")), [3]);

    let groups = Filter {
        groups: [KITCHEN_LIGHT, ALL_OFF].into(),
        ..by(Column::Service, "write")
    };
    assert_eq!(shown(&groups), [1, 4]);

    // What a device in the kitchen has sent or listens to.
    let building = file.buildings().remove(0);
    let kitchen = &building.places[0].places[0];
    assert_eq!(kitchen.name, "Küche");
    let places = Filter {
        places: [kitchen.id.clone()].into(),
        ..Filter::default()
    };
    assert_eq!(shown(&places), [1, 3, 4, 5]);
}

#[test]
fn pauses_and_stops() {
    let (simulator, recorder, _) = start();
    let send = |value: u8| {
        lock(&simulator).send_to_group(KITCHEN, KITCHEN_LIGHT, &[0, 0x80 | value]);
    };
    send(1);
    receive(&recorder, 1);
    recorder.set_paused(true);
    send(0);
    // Long enough for the telegram to arrive.
    thread::sleep(Duration::from_millis(500));
    recorder.set_paused(false);
    send(1);
    let telegrams = receive(&recorder, 1);
    assert_eq!(telegrams[0].data(), Some((vec![1], true)));
    recorder.stop();
    wait(|| recorder.has_ended());
    assert!(matches!(recorder.state(), State::Ended(None)));
    // The interface has the tunnel back.
    assert!(!lock(&simulator).has_tunnel());
}

#[test]
fn connects_again_after_the_connection_is_lost() {
    let (simulator, recorder, _) = start();
    lock(&simulator).hang_up();
    wait(|| matches!(recorder.state(), State::Reconnecting(_)));
    wait(|| matches!(recorder.state(), State::Connected));
    assert_eq!(recorder.connections_lost(), 1);
    lock(&simulator).send_to_group(KITCHEN, KITCHEN_LIGHT, &[0, 0x81]);
    receive(&recorder, 1);
    drop(recorder);
    assert!(!lock(&simulator).has_tunnel());
}

#[test]
fn a_wrong_address_ends_the_recording() {
    let interface = Interface {
        host: "not an address".to_owned(),
        port: 3671,
        user: None,
    };
    let recorder = Recorder::start(interface, || {});
    wait(|| recorder.has_ended());
    assert!(matches!(recorder.state(), State::Ended(Some(_))));
}
