//! Uses the app like a person would, without a window.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use knx_app::{App, Language};

/// A project file that is removed after the test.
struct File(PathBuf);

impl File {
    fn new(name: &str, is_protected: bool) -> Self {
        let name = format!("knx-app-{}-{name}.knxproj", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, common::project(is_protected)).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn start(language: Language) -> Harness<'static, App> {
    let builder = Harness::builder().with_size([1400.0, 900.0]);
    builder.build_eframe(|_| App::new(language))
}

fn open(app: &mut Harness<App>, file: &File) {
    let ctx = app.ctx.clone();
    app.state_mut().open_project(&ctx, file.0.clone(), None);
}

/// Waits for the thread in the background.
fn wait_for(app: &mut Harness<App>, label: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    while app.query_all_by_label(label).next().is_none() {
        assert!(Instant::now() < end, "{label} does not appear");
        std::thread::sleep(Duration::from_millis(10));
        app.step();
    }
    app.run_ok();
}

fn click(app: &mut Harness<App>, label: &str) {
    app.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("{label} is missing"))
        .click();
    app.run_ok();
}

fn count(app: &Harness<App>, label: &str) -> usize {
    app.query_all_by_label(label).count()
}

#[test]
fn shows_a_device_from_every_tree() {
    let file = File::new("trees", false);
    let mut app = start(Language::German);
    assert_eq!(count(&app, "Es ist kein Projekt geöffnet."), 1);
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");
    // The device with neither room nor line follows at the end.
    assert_eq!(count(&app, "Ohne Raum"), 1);

    // Building
    click(&mut app, "Küche");
    assert_eq!(count(&app, "Raum"), 1);
    app.key_press(Key::ArrowRight);
    app.run_ok();
    click(&mut app, "1.1.10 Aktor Küche");
    assert_eq!(count(&app, "Allgemein"), 1);
    click(&mut app, "Function");
    assert_eq!(count(&app, "Deckenlicht"), 1);

    // Group addresses with the devices that use them
    for label in ["1 Licht", "1/1 EG"] {
        app.get_by_label(label).focus();
        app.get_by_label(label).click();
        app.run_ok();
        app.key_press(Key::ArrowRight);
        app.run_ok();
    }
    click(&mut app, "1/1/11 Wohnzimmer Deckenlicht");
    assert_eq!(count(&app, "1.001"), 1);
    app.key_press(Key::ArrowRight);
    app.run_ok();
    app.key_press(Key::ArrowDown);
    app.run_ok();
    click(&mut app, "Kommunikationsobjekte");
    assert!(count(&app, "Kanal 2: Stehlampe") > 0);
    // Follow the link back to the group address.
    click(&mut app, "1/0/1 Alles aus");
    assert_eq!(count(&app, "Zentral"), 1);

    // Topology
    click(&mut app, "Topologie");
    click(&mut app, "1.1 Hauptlinie");
    assert_eq!(count(&app, "TP"), 1);
    assert_eq!(count(&app, "Ohne Linie"), 1);
}

#[test]
fn asks_for_the_password() {
    let file = File::new("password", true);
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_for(&mut app, "Enter password");
    for (password, expected) in [
        ("wrong", "The password is wrong."),
        (common::PASSWORD, "Erdgeschoss"),
    ] {
        app.get_by_label("Password").focus();
        app.run_ok();
        app.get_by_label("Password").type_text(password);
        app.run_ok();
        app.key_press(Key::Enter);
        app.run_ok();
        wait_for(&mut app, expected);
    }
    assert_eq!(count(&app, "Enter password"), 0);
}

#[test]
fn changes_the_language() {
    let file = File::new("language", false);
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");
    click(&mut app, "Küche");
    app.key_press(Key::ArrowRight);
    app.run_ok();
    click(&mut app, "1.1.10 Aktor Küche");
    assert_eq!(count(&app, "General"), 1);
    click(&mut app, "Language");
    click(&mut app, "Deutsch");
    // The product texts change as well, and the selection stays.
    wait_for(&mut app, "Allgemein");
    assert_eq!(count(&app, "Projekt"), 1);
}

#[test]
fn saves_without_losing_changes_of_others() {
    let file = File::new("save", false);
    let copy = File::new("copy", false);
    fs::remove_file(&copy.0).unwrap();
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");

    app.state_mut().save_as(copy.0.clone());
    assert_eq!(fs::read(&copy.0).unwrap(), fs::read(&file.0).unwrap());

    // Now the copy is the open file.
    fs::write(&copy.0, "changed").unwrap();
    app.key_press_modifiers(Modifiers::COMMAND, Key::S);
    app.run_ok();
    assert_eq!(count(&app, "The project could not be saved"), 1);
    assert_eq!(fs::read(&copy.0).unwrap(), b"changed");
}

#[test]
fn reports_files_that_are_not_projects() {
    let file = File::new("broken", false);
    fs::write(&file.0, "no archive").unwrap();
    let mut app = start(Language::German);
    open(&mut app, &file);
    wait_for(&mut app, "Das Projekt konnte nicht geöffnet werden");
    click(&mut app, "OK");
    assert_eq!(count(&app, "Es ist kein Projekt geöffnet."), 1);
}

#[test]
fn asks_before_replacing_a_file_whose_extension_was_left_out() {
    let file = File::new("source", false);
    let other = File::new("other", false);
    fs::write(&other.0, "other").unwrap();
    let mut app = start(Language::German);
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");
    app.state_mut().save_as(other.0.with_extension(""));
    app.run_ok();
    assert_eq!(
        count(&app, "Das Projekt konnte nicht gespeichert werden"),
        1
    );
    assert_eq!(fs::read(&other.0).unwrap(), b"other");
}
