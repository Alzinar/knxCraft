//! Watches the simulated bus in the window for diagnostics.

#[allow(dead_code)]
mod common;
mod window;

use std::net::UdpSocket;
use std::sync::Arc;
use std::thread;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use knx_app::{App, Language};
use knx_ip::FoundInterface;
use knx_sim::{Shared, SimulatedDevice, Simulator, lock};
use window::{File, click, count, fill, labels, open, right_click, start, wait_for};

const KITCHEN: u16 = 0x110A;
const LIVING_ROOM: u16 = 0x1114;
/// 1/1/1 and 1/1/11
const KITCHEN_LIGHT: u16 = 0x0901;
const LIVING_ROOM_LIGHT: u16 = 0x090B;

fn bus() -> (Shared, u16) {
    let simulator = Simulator::new(SimulatedDevice::new(0x1105, 0x0705));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let shared = simulator.clone();
    thread::spawn(move || knx_sim::serve_udp(&shared, &socket));
    (simulator, port)
}

fn open_monitor(app: &mut Harness<App>) {
    click(app, "View");
    click(app, "Diagnostics view");
    assert_eq!(count(app, "Not recording"), 1, "{}", labels(app));
}

fn send(simulator: &Shared, source: u16, group: u16, value: u8) {
    lock(simulator).send_to_group(source, group, &[0, 0x80 | value]);
}

#[test]
fn records_filters_pauses_and_clears() {
    let file = File::with("monitor", &common::project(false));
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_for(&mut app, "Musterhaus");
    let (simulator, port) = bus();
    open_monitor(&mut app);

    // Without a search, the user types the address.
    click(&mut app, "Start");
    let place = |app: &Harness<App>| app.get_by_label("Cancel").rect();
    let before = place(&app);
    app.run_steps(10);
    assert_eq!(place(&app), before, "the dialog changes its size");
    fill(&mut app, "Port", &port.to_string());
    fill(&mut app, "KNX IP interface", "127.0.0.1");
    app.query_all_by_label("Start").last().unwrap().click();
    wait_for(&mut app, "Recording");
    send(&simulator, KITCHEN, KITCHEN_LIGHT, 1);
    send(&simulator, LIVING_ROOM, LIVING_ROOM_LIGHT, 0);
    wait_for(&mut app, "2 Telegrams");
    assert_eq!(count(&app, "Aktor Küche"), 1, "{}", labels(&app));
    assert_eq!((count(&app, "On"), count(&app, "Off")), (1, 1));

    // By a value, from the menu of a cell
    right_click(&mut app, "On");
    click(&mut app, "Filter by this value");
    assert_eq!(count(&app, "1 / 2 Telegrams"), 1, "{}", labels(&app));
    assert_eq!((count(&app, "On"), count(&app, "Off")), (1, 0));
    click(&mut app, "Reset filter");
    // By a text in a column
    fill(&mut app, "Source name", "wohnz");
    assert_eq!((count(&app, "On"), count(&app, "Off")), (0, 1));
    click(&mut app, "Reset filter");
    assert_eq!(count(&app, "2 Telegrams"), 1);
    // By a main group and by a location, with everything inside them
    for entry in ["1 Licht", "Musterhaus"] {
        app.query_all_by_label(entry).last().unwrap().click();
        app.run_ok();
        assert_eq!(count(&app, "Reset filter"), 1, "{entry}");
        assert_eq!(count(&app, "2 Telegrams"), 1);
    }
    click(&mut app, "Reset filter");

    click(&mut app, "Pause");
    send(&simulator, KITCHEN, KITCHEN_LIGHT, 0);
    thread::sleep(std::time::Duration::from_millis(500));
    click(&mut app, "Resume");
    send(&simulator, KITCHEN, KITCHEN_LIGHT, 1);
    wait_for(&mut app, "3 Telegrams");
    assert_eq!((count(&app, "On"), count(&app, "Off")), (2, 1));

    click(&mut app, "Clear");
    assert_eq!(count(&app, "0 Telegrams"), 1);
    send(&simulator, KITCHEN, KITCHEN_LIGHT, 1);
    wait_for(&mut app, "1 Telegrams");
    click(&mut app, "Stop");
    wait_for(&mut app, "Not recording");
    assert!(!lock(&simulator).has_tunnel());
    // What was recorded stays.
    assert_eq!(count(&app, "On"), 1);
}

#[test]
fn uses_the_only_interface_and_works_without_a_project() {
    let (simulator, port) = bus();
    let mut app = start(Language::English);
    let found = FoundInterface {
        address: format!("127.0.0.1:{port}").parse().unwrap(),
        individual_address: "1.1.28".to_owned(),
        name: "Interface".to_owned(),
        needs_secure: Some(false),
    };
    app.state_mut()
        .find_interfaces_with(Arc::new(move |report| report(std::slice::from_ref(&found))));
    open_monitor(&mut app);
    click(&mut app, "Start");
    wait_for(&mut app, "Recording");
    send(&simulator, KITCHEN, KITCHEN_LIGHT, 1);
    wait_for(&mut app, "1 Telegrams");
    assert_eq!(count(&app, "1/1/1"), 1);
    // The interface is free again when the app has ended.
    drop(app);
    assert!(!lock(&simulator).has_tunnel());
}

#[test]
fn asks_every_time_if_there_are_several_interfaces() {
    let (simulator, port) = bus();
    let mut app = start(Language::English);
    let found = [("127.0.0.1", port, "Cellar"), ("127.0.0.2", 3671, "Attic")];
    let found = found.map(|(host, port, name)| FoundInterface {
        address: format!("{host}:{port}").parse().unwrap(),
        individual_address: "1.1.28".to_owned(),
        name: name.to_owned(),
        needs_secure: Some(false),
    });
    app.state_mut()
        .find_interfaces_with(Arc::new(move |report| report(&found)));
    open_monitor(&mut app);
    let question = "Several KNX IP interfaces were found. Which one should KnxCraft use?";
    click(&mut app, "Start");
    wait_for(&mut app, question);
    click(&mut app, "1.1.28 Cellar");
    // The next time, the last one is chosen already.
    for _ in 0..2 {
        app.query_all_by_label("Start").last().unwrap().click();
        wait_for(&mut app, "Recording");
        assert_eq!(count(&app, "Interface: 1.1.28 Cellar (127.0.0.1)"), 1);
        click(&mut app, "Stop");
        wait_for(&mut app, "Not recording");
        assert!(!lock(&simulator).has_tunnel());
        click(&mut app, "Start");
        wait_for(&mut app, question);
    }
}
