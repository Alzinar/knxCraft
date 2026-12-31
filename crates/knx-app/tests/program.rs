//! Programs a made-up push button on the simulated bus from the app.

#[path = "../../knx-load/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;
mod window;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{LOADED_MEMORY, START, button, project_archive, serve, serve_cut};
use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use knx_app::{App, Language};
use knx_ip::{FoundInterface, search_at};
use knx_project::ProjectFile;
use knx_sim::{LOADED, LOADING, Shared, SimulatedDevice, lock};
use window::{
    File, click, count, enter, field, fill, labels, marks, open, press, right_click, start,
    wait_for, wait_until_idle,
};

const BUTTON: &str = "1.1.5 Button";
const CHANGED: &str = "Changed, programming needed";
const INTERRUPTED: &str = "Interrupted, has to be programmed again";

fn memory(simulator: &Shared) -> Vec<u8> {
    lock(simulator).device.memory[START..START + 16].to_vec()
}

/// The project with another startup time.
fn changed(file: &File) -> Harness<'static, App> {
    let mut app = start(Language::English);
    open(&mut app, file);
    wait_until_idle(&mut app);
    click(&mut app, "Topology");
    click(&mut app, BUTTON);
    enter(&mut app, "Startup time", "30");
    // The device, its line and the area
    assert_eq!(marks(&app, CHANGED), 3);
    app
}

/// Up to the list of what will change.
fn check(app: &mut Harness<App>, entry: &str, command: &str, interface: SocketAddr) {
    right_click(app, entry);
    click(app, command);
    fill(app, "Port", &interface.port().to_string());
    fill(app, "KNX IP interface", "127.0.0.1");
    click(app, "Connect and check");
    wait_until_idle(app);
}

fn wait_for_the_end(app: &mut Harness<App>) {
    let end = Instant::now() + Duration::from_secs(100);
    while app.state().is_busy() {
        assert!(Instant::now() < end, "programming does not finish");
        std::thread::sleep(Duration::from_millis(20));
        app.step();
    }
    app.step();
    app.run_ok();
}

/// Closes the dialog with the result.
fn close_result(app: &mut Harness<App>, title: &str) {
    assert_eq!(count(app, title), 1, "{}", labels(app));
    click(app, "Close");
}

/// How far the steps on the left of the dialog are, from top to bottom.
fn steps(app: &Harness<App>) -> String {
    let names = [
        "Searching interface",
        "Reading devices",
        "Confirm changes",
        "Waiting for programming mode",
        "Programming devices",
    ];
    let icons = app.query_all_by_role(Role::Image);
    let texts = icons.filter_map(|node| node.accesskit_node().label());
    let texts: Vec<_> = texts.collect();
    let marks = names.iter().filter_map(|name| {
        let mut marks = texts.iter();
        marks.find_map(|text| text.strip_prefix(name)?.strip_prefix(": "))
    });
    marks.collect::<Vec<_>>().join(" ")
}

const FINISHED: &str = "Programming finished";

#[test]
fn programs_a_device_after_the_user_has_agreed() {
    let file = File::with("program", &project_archive());
    let simulator = button();
    let mut app = changed(&file);
    let interface = serve(&simulator);

    check(&mut app, BUTTON, "Program…", interface);
    assert_eq!((count(&app, "20"), count(&app, "30")), (1, 1));
    assert_eq!(steps(&app), "done done waits for you to do");
    // Up to here, the device was only read.
    click(&mut app, "Cancel");
    assert_eq!(memory(&simulator), LOADED_MEMORY);
    assert_eq!(lock(&simulator).device.restarts, 0);

    check(&mut app, "1.1 Line", "Program all…", interface);
    // The simulator does not answer for now, so that programming is still going on.
    let paused = lock(&simulator);
    app.query_all_by_label("Program 1 device")
        .next()
        .unwrap()
        .click();
    wait_for(&mut app, "Restart and compare the content");
    let going_on = marks(&app, "Queued for programming") + marks(&app, "Programming");
    assert_eq!(going_on, 3, "{}", labels(&app));
    assert_eq!(count(&app, "Programming devices"), 1);
    assert_eq!(count(&app, "Restart and compare the content"), 1);
    assert_eq!(steps(&app), "done done done in progress");
    drop(paused);
    wait_for_the_end(&mut app);
    assert_eq!(steps(&app), "done done done done");
    let text = "Programmed. The device now has what the project has.";
    assert_eq!(count(&app, text), 1);
    close_result(&mut app, FINISHED);
    let mut expected = LOADED_MEMORY;
    expected[1] = 30;
    assert_eq!(memory(&simulator), expected);
    assert_eq!(lock(&simulator).device.restarts, 1);
    assert_eq!(marks(&app, CHANGED), 0);
    assert_eq!(count(&app, "Devices programmed: 1 / 1"), 1);

    // The file says that the device is up to date.
    let copy = File::with("programmed", b"");
    app.state_mut().save_as(copy.0.clone());
    let saved = ProjectFile::open(&copy.0).unwrap();
    let id = saved.device_id("1.1.5").unwrap();
    let loaded = saved.device_details(&id).unwrap().loaded;
    assert!(loaded.parameters && loaded.group_objects);

    // Without the edit, the device is the one that is ahead.
    press(&mut app, Modifiers::COMMAND, Key::Z);
    assert_eq!(marks(&app, CHANGED), 3);
}

#[test]
fn shows_what_else_is_different_in_the_device() {
    let file = File::with("foreign", &project_archive());
    let simulator = button();
    // Someone else has made the LED blue. The other byte is no setting.
    lock(&simulator).device.memory[START + 3] = 0x29;
    let mut app = changed(&file);
    let interface = serve(&simulator);
    check(&mut app, BUTTON, "Program…", interface);
    assert_eq!(count(&app, "Also different in the device"), 1);
    assert_eq!((count(&app, "Blue"), count(&app, "20")), (1, 1));
    click(&mut app, "Cancel");
    assert_eq!(memory(&simulator)[3], 0x29);
    assert_eq!(lock(&simulator).device.restarts, 0);

    // The device follows the project only after the user has agreed.
    check(&mut app, BUTTON, "Program…", interface);
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    let mut expected = LOADED_MEMORY;
    expected[1] = 30;
    assert_eq!(memory(&simulator), expected);
    assert_eq!(marks(&app, CHANGED), 0);
}

#[test]
fn keeps_hidden_settings_of_the_device() {
    let file = File::with("hidden", &project_archive());
    let simulator = button();
    lock(&simulator).device.memory[START + 5] = 7;
    let mut app = changed(&file);
    let interface = serve(&simulator);
    check(&mut app, BUTTON, "Program…", interface);
    let kept = "Lock value (0x5009): 07 in the device, 05 in the project";
    assert_eq!(count(&app, kept), 1, "{}", labels(&app));
    assert_eq!(count(&app, "Also different in the device"), 0);
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    let mut expected = LOADED_MEMORY;
    expected[1] = 30;
    expected[5] = 7;
    assert_eq!(memory(&simulator), expected);
}

#[test]
fn needs_no_programming_only_for_hidden_settings() {
    let file = File::with("hidden-only", &project_archive());
    let simulator = button();
    // The visible setting is as in the project already.
    lock(&simulator).device.memory[START + 1] = 30;
    lock(&simulator).device.memory[START + 5] = 7;
    let mut app = changed(&file);
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    let kept = "Lock value (0x5009): 07 in the device, 05 in the project";
    assert_eq!(count(&app, kept), 1, "{}", labels(&app));
    click(&mut app, "OK");
    assert_eq!(marks(&app, CHANGED), 0);
    assert_eq!(lock(&simulator).device.restarts, 0);
}

#[test]
fn writes_nothing_if_the_device_changes_after_the_check() {
    let file = File::with("late", &project_archive());
    let simulator = button();
    let mut app = changed(&file);
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    lock(&simulator).device.memory[START + 3] = 0x29;
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, "Not all devices were programmed");
    assert_eq!(lock(&simulator).device.restarts, 0);
    assert_eq!(memory(&simulator)[1], LOADED_MEMORY[1]);
    assert_eq!(marks(&app, CHANGED), 3);
}

#[test]
fn programs_a_project_that_was_saved_with_changes() {
    let file = File::with("saved", &project_archive());
    let mut app = changed(&file);
    app.state_mut().save_as(file.0.clone());
    drop(app);

    let simulator = button();
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_until_idle(&mut app);
    assert!(marks(&app, CHANGED) > 0);
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    assert_eq!(memory(&simulator)[1], 30);
    assert_eq!(marks(&app, CHANGED), 0);
}

#[test]
fn notices_that_a_device_is_up_to_date() {
    let file = File::with("current", &project_archive());
    let simulator = button();
    lock(&simulator).device.memory[START + 1] = 30;
    // As if ETS had not told the project about its download.
    let mut project = ProjectFile::open(&file.0).unwrap();
    let id = project.device_id("1.1.5").unwrap();
    project.set_parameter(&id, "P-1_R-1", "30", "en").unwrap();
    project.save(&file.0).unwrap();
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_until_idle(&mut app);
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    click(&mut app, "OK");
    assert_eq!(marks(&app, CHANGED), 0);
    assert_eq!(lock(&simulator).device.restarts, 0);
}

#[test]
fn repeats_an_interrupted_attempt() {
    let file = File::with("interrupted", &project_archive());
    let program = |simulator: &Shared, limit| {
        let mut app = changed(&file);
        let cut = serve_cut(simulator, limit);
        check(&mut app, BUTTON, "Program…", cut.address);
        click(&mut app, "Program 1 device");
        wait_for_the_end(&mut app);
        (app, cut)
    };
    // Without a limit, to see when the device is being written.
    let (_, cut) = program(&button(), usize::MAX);
    let states = cut.states.lock().unwrap();
    let writing = states.iter().position(|(load, ..)| load[2] == LOADING);
    let limit = writing.expect("the device was not written") + 4;

    let simulator = button();
    let (mut app, _) = program(&simulator, limit);
    close_result(&mut app, "Not all devices were programmed");
    assert_eq!(marks(&app, INTERRUPTED), 3);
    let interface = serve(&simulator);

    press(&mut app, Modifiers::COMMAND, Key::Q);
    assert_eq!(count(&app, "A device is not programmed completely"), 1);
    click(&mut app, "Cancel");

    check(&mut app, BUTTON, "Program…", interface);
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    assert_eq!(memory(&simulator)[1], 30);
    assert_eq!(marks(&app, INTERRUPTED) + marks(&app, CHANGED), 0);
}

#[test]
fn asks_again_without_a_connection() {
    let file = File::with("nowhere", &project_archive());
    let mut app = changed(&file);
    check(&mut app, BUTTON, "Program…", "127.0.0.1:9".parse().unwrap());
    wait_for(&mut app, "Connect and check");
    click(&mut app, "Cancel");
    assert_eq!(marks(&app, CHANGED), 3);
}

fn found(last: u8, individual: &str, needs_secure: Option<bool>) -> FoundInterface {
    FoundInterface {
        address: format!("192.0.2.{last}:3671").parse().unwrap(),
        individual_address: individual.into(),
        name: format!("Model {last}"),
        needs_secure,
    }
}

/// Opens the dialog and waits until the search has ended.
fn search(app: &mut Harness<App>, interfaces: Vec<FoundInterface>) {
    app.state_mut()
        .find_interfaces_with(Arc::new(move |report| report(&interfaces)));
    right_click(app, BUTTON);
    click(app, "Program…");
    wait_for(app, "Search again");
}

#[test]
fn uses_the_only_interface_without_a_question() {
    let file = File::with("search", &project_archive());
    let simulator = button();
    let mut app = changed(&file);
    let interface = serve(&simulator);
    // The search waits until the test has seen it.
    let is_seen = Arc::new(AtomicBool::new(false));
    let may_search = Arc::clone(&is_seen);
    app.state_mut()
        .find_interfaces_with(Arc::new(move |report| {
            while !may_search.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            search_at(interface, Duration::from_millis(300), report).unwrap();
        }));
    right_click(&mut app, BUTTON);
    click(&mut app, "Program…");
    assert_eq!(count(&app, "Searching for KNX IP interfaces…"), 1);
    assert_eq!(steps(&app), "in progress to do to do to do");
    is_seen.store(true, Ordering::Relaxed);
    wait_for(&mut app, "Program 1 device");
    let text = "Interface: 15.15.250 KnxCraft Simulator (127.0.0.1)";
    assert_eq!(count(&app, text), 1);
    // The device was only read.
    assert_eq!(memory(&simulator), LOADED_MEMORY);
    assert_eq!(lock(&simulator).device.restarts, 0);
}

#[test]
fn lets_the_user_choose_between_interfaces() {
    let file = File::with("choice", &project_archive());
    let mut app = changed(&file);
    let interfaces = vec![
        found(1, "1.1.6", Some(false)),
        found(2, "1.1.7", Some(true)),
    ];
    search(&mut app, interfaces);
    // One has a name in the project, the other one only its own.
    assert_eq!(count(&app, "Model 1, 192.0.2.1"), 1);
    assert_eq!(count(&app, "192.0.2.2, KNX IP Secure"), 1);
    let text = "The project has no keys for this interface.";
    assert_eq!(count(&app, text), 1);
    // Nothing happens before there is a choice.
    click(&mut app, "Connect and check");
    assert!(!app.state().is_busy());
    click(&mut app, "1.1.7 Model 2");
    click(&mut app, "Enter address");
    let host = field(&app, "KNX IP interface").value();
    assert_eq!(host.as_deref(), Some("192.0.2.2"));
}

#[test]
fn says_that_no_interface_was_found() {
    let file = File::with("none", &project_archive());
    let mut app = changed(&file);
    search(&mut app, Vec::new());
    let text = "No KNX IP interface was found. Search again, or enter the address.";
    assert_eq!(count(&app, text), 1);
    field(&app, "KNX IP interface");
}

#[test]
fn needs_no_programming_after_setting_a_value_back() {
    let file = File::with("back", &project_archive());
    let mut app = changed(&file);
    enter(&mut app, "Startup time", "20");
    assert_eq!(marks(&app, CHANGED), 0);
    let copy = File::with("back-saved", b"");
    app.state_mut().save_as(copy.0.clone());
    let saved = ProjectFile::open(&copy.0).unwrap();
    let id = saved.device_id("1.1.5").unwrap();
    assert!(saved.device_details(&id).unwrap().loaded.parameters);

    // The same after the device was programmed.
    let simulator = button();
    enter(&mut app, "Startup time", "30");
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    enter(&mut app, "Startup time", "40");
    assert_eq!(marks(&app, CHANGED), 3);
    enter(&mut app, "Startup time", "30");
    assert_eq!(marks(&app, CHANGED), 0);
}

#[test]
fn lists_the_devices_while_it_reads_them() {
    let file = File::with("reading", &project_archive());
    let simulator = button();
    let mut app = changed(&file);
    let interface = serve(&simulator);
    let paused = lock(&simulator);
    right_click(&mut app, BUTTON);
    click(&mut app, "Program…");
    fill(&mut app, "Port", &interface.port().to_string());
    fill(&mut app, "KNX IP interface", "127.0.0.1");
    app.query_all_by_label("Connect and check")
        .next()
        .unwrap()
        .click();
    wait_for(&mut app, "Still to be read");
    assert_eq!(marks(&app, "Still to be read"), 1);
    drop(paused);
    wait_for(&mut app, "Program 1 device");
}

const NEW: &str = "1.1.1 Second";

/// A device that nobody has loaded yet. Its button is not pressed.
fn new_device() -> Shared {
    let simulator = button();
    let device = &mut lock(&simulator).device;
    let mut empty = SimulatedDevice::empty(0x0705);
    for (key, value) in &device.properties {
        if key != &(3, 13) {
            empty.properties.insert(*key, value.clone());
        }
    }
    empty.programming_mode = false;
    *device = empty;
    Arc::clone(&simulator)
}

/// Adds another push button to the project.
fn with_new_device(file: &File) -> Harness<'static, App> {
    let mut app = start(Language::English);
    open(&mut app, file);
    wait_until_idle(&mut app);
    // The empty part of the building view
    app.get_by_label("Without a room").click();
    app.run_ok();
    let place = app.get_by_label("Without a room").rect().center();
    app.hover_at(place + eframe::egui::vec2(0.0, 300.0));
    for pressed in [true, false] {
        app.event(eframe::egui::Event::PointerButton {
            pos: place + eframe::egui::vec2(0.0, 300.0),
            button: eframe::egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    app.run_ok();
    click(&mut app, "Add device…");
    wait_until_idle(&mut app);
    click(
        &mut app,
        "PB-1 · Push button · Sample Company · Push button V0.1",
    );
    fill(&mut app, "Name", "Second");
    click(&mut app, "Add");
    wait_until_idle(&mut app);
    assert_eq!(marks(&app, CHANGED), 2, "{}", labels(&app));
    app
}

#[test]
fn waits_for_the_button_of_a_new_device() {
    let file = File::with("new", &project_archive());
    let simulator = new_device();
    let mut app = with_new_device(&file);
    let interface = serve(&simulator);
    check(&mut app, NEW, "Program…", interface);
    assert_eq!(steps(&app), "done done waits for you to do to do");

    // Without the button, nothing happens, and the user can stop.
    app.get_by_label("Program 1 device").click();
    wait_for(&mut app, "No device is in programming mode yet…");
    assert_eq!(steps(&app), "done done done in progress to do");
    // The other one is in the status bar.
    let cancel = app.query_all_by_label("Cancel").last();
    cancel.unwrap().click();
    wait_for_the_end(&mut app);
    assert_eq!(steps(&app), "done done done failed to do");
    close_result(&mut app, "Not all devices were programmed");
    assert_eq!(lock(&simulator).device.address, knx_ip::NO_ADDRESS);

    // An old device is left alone.
    lock(&simulator).device.address = 0x1109;
    lock(&simulator).device.programming_mode = true;
    check(&mut app, NEW, "Program…", interface);
    app.get_by_label("Program 1 device").click();
    let text = "The device in programming mode is not new, it already has the address 1.1.9.";
    wait_for(&mut app, text);
    // Now the right one.
    lock(&simulator).device.address = knx_ip::NO_ADDRESS;
    wait_for(&mut app, "Restart and compare the content");
    assert_eq!(steps(&app), "done done done done in progress");
    wait_for_the_end(&mut app);
    assert_eq!(steps(&app), "done done done done done");
    close_result(&mut app, FINISHED);
    {
        let device = &lock(&simulator).device;
        assert_eq!((device.address, device.programming_mode), (0x1101, false));
        assert_eq!(device.load_states[..3], [LOADED; 3]);
    }
    assert_eq!(marks(&app, CHANGED), 0);

    // The file says that everything is loaded.
    let copy = File::with("new-saved", b"");
    app.state_mut().save_as(copy.0.clone());
    let saved = ProjectFile::open(&copy.0).unwrap();
    let id = saved.device_id("1.1.1").unwrap();
    let loaded = saved.device_details(&id).unwrap().loaded;
    assert!(loaded.address && loaded.application && loaded.parameters && loaded.group_objects);

    // From now on, only changes are written.
    enter(&mut app, "Startup time", "30");
    assert_eq!(marks(&app, CHANGED), 2);
    check(&mut app, NEW, "Program…", interface);
    assert_eq!(steps(&app), "done done waits for you to do");
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    assert_eq!(memory(&simulator)[1], 30);
}

#[test]
fn a_new_device_does_not_replace_another_one() {
    let file = File::with("occupied", &project_archive());
    let simulator = button();
    lock(&simulator).device.address = 0x1101;
    lock(&simulator).device.memory[START + 1] = 99;
    let mut app = with_new_device(&file);
    check(&mut app, NEW, "Program…", serve(&simulator));
    assert_eq!(count(&app, "Program 1 device"), 0);
    let text = labels(&app);
    assert!(text.contains("A loaded device already answers"), "{text}");
    click(&mut app, "OK");
    assert_eq!(lock(&simulator).device.restarts, 0);
}

#[test]
fn a_new_device_that_was_interrupted_can_be_loaded_later() {
    let file = File::with("half", &project_archive());
    let simulator = new_device();
    lock(&simulator).device.address = 0x1101;
    lock(&simulator).device.load_states = [LOADED, LOADING, 0, 0, 0];
    let mut app = with_new_device(&file);
    // It has its address, so nobody has to press the button.
    check(&mut app, NEW, "Program…", serve(&simulator));
    assert_eq!(steps(&app), "done done waits for you to do");
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
    close_result(&mut app, FINISHED);
    assert_eq!(lock(&simulator).device.load_states[..3], [LOADED; 3]);
}
