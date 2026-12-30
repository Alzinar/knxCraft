//! Programs a made-up push button on the simulated bus from the app.

#[path = "../../knx-load/tests/common/mod.rs"]
mod common;
mod window;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::{LOADED_MEMORY, START, button, project_archive, serve, serve_cut};
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use knx_app::{App, Language};
use knx_project::ProjectFile;
use knx_sim::{LOADING, Shared, lock};
use window::{
    File, click, count, enter, fill, marks, open, press, right_click, start, wait_for,
    wait_until_idle,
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

#[test]
fn programs_a_device_after_the_user_has_agreed() {
    let file = File::with("program", &project_archive());
    let simulator = button();
    let mut app = changed(&file);
    let interface = serve(&simulator);

    check(&mut app, BUTTON, "Program…", interface);
    assert_eq!((count(&app, "20"), count(&app, "30")), (1, 1));
    assert_eq!(count(&app, "1 byte of the memory changes"), 1);
    // Up to here, the device was only read.
    click(&mut app, "Cancel");
    assert_eq!(memory(&simulator), LOADED_MEMORY);
    assert_eq!(lock(&simulator).device.restarts, 0);

    check(&mut app, "1.1 Line", "Program all…", interface);
    click(&mut app, "Program 1 device");
    app.step();
    assert_eq!(
        marks(&app, "Queued for programming") + marks(&app, "Programming"),
        3
    );
    wait_for_the_end(&mut app);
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
fn leaves_a_device_alone_that_someone_else_has_changed() {
    let file = File::with("foreign", &project_archive());
    let simulator = button();
    lock(&simulator).device.memory[START + 3] = 0x05;
    let mut app = changed(&file);
    check(&mut app, BUTTON, "Program…", serve(&simulator));
    assert_eq!(count(&app, "KnxCraft writes nothing to these devices."), 1);
    click(&mut app, "OK");
    assert_eq!(lock(&simulator).device.restarts, 0);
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
    assert_eq!(count(&app, "1 byte of the memory changes"), 1);
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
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
    assert_eq!(count(&app, "Not all devices were programmed"), 1);
    click(&mut app, "OK");
    assert_eq!(marks(&app, INTERRUPTED), 3);
    let interface = serve(&simulator);

    press(&mut app, Modifiers::COMMAND, Key::Q);
    assert_eq!(count(&app, "A device is not programmed completely"), 1);
    click(&mut app, "Cancel");

    check(&mut app, BUTTON, "Program…", interface);
    click(&mut app, "Program 1 device");
    wait_for_the_end(&mut app);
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
