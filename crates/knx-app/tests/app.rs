//! Uses the app like a person would, without a window.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, Node};
use knx_app::{App, Language};
use knx_project::{Device, Group, GroupAddressStyle, ProjectFile};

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

/// The text field with this label. A dialog comes after what is behind it.
fn field<'a>(app: &'a Harness<App>, label: &'a str) -> Node<'a> {
    app.query_all_by_role_and_label(Role::TextInput, label)
        .last()
        .unwrap_or_else(|| panic!("{label} is missing"))
}

/// Replaces the text of a field and confirms it.
fn enter(app: &mut Harness<App>, label: &str, text: &str) {
    field(app, label).focus();
    app.run_ok();
    app.key_press_modifiers(Modifiers::COMMAND, Key::A);
    app.run_ok();
    field(app, label).type_text(text);
    app.run_ok();
    app.key_press(Key::Enter);
    app.run_ok();
    wait_until_idle(app);
}

/// Waits until all edits are made.
fn wait_until_idle(app: &mut Harness<App>) {
    let end = Instant::now() + Duration::from_secs(60);
    app.run_ok();
    while app.state().is_busy() {
        assert!(Instant::now() < end, "the edit does not finish");
        std::thread::sleep(Duration::from_millis(10));
        app.step();
    }
    app.run_ok();
}

fn press(app: &mut Harness<App>, modifiers: Modifiers, key: Key) {
    app.key_press_modifiers(modifiers, key);
    wait_until_idle(app);
}

fn open_kitchen(app: &mut Harness<App>, file: &File) {
    open(app, file);
    wait_until_idle(app);
    click(app, "Küche");
    app.key_press(Key::ArrowRight);
    app.run_ok();
    click(app, "1.1.10 Aktor Küche");
}

/// Saves a copy and reads it.
fn saved(app: &mut Harness<App>, name: &str) -> ProjectFile {
    let copy = File::new(name, false);
    app.state_mut().save_as(copy.0.clone());
    app.run_ok();
    ProjectFile::open(&copy.0).unwrap()
}

fn all_groups(file: &ProjectFile) -> Vec<Group> {
    let mut ranges = file.groups().ranges().unwrap();
    let mut groups = Vec::new();
    while let Some(range) = ranges.pop() {
        groups.extend(range.groups);
        ranges.extend(range.ranges);
    }
    groups
}

fn kitchen(file: &ProjectFile) -> Device {
    let mut devices = file.devices("en-US").unwrap();
    let index = devices.iter().position(|d| d.name == "Aktor Küche");
    devices.swap_remove(index.unwrap())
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
    let name = field(&app, "Name").value();
    assert_eq!(name.as_deref(), Some("Deckenlicht"));

    // Group addresses with the devices that use them
    for label in ["1 Licht", "1/1 EG"] {
        app.get_by_label(label).focus();
        app.get_by_label(label).click();
        app.run_ok();
        app.key_press(Key::ArrowRight);
        app.run_ok();
    }
    click(&mut app, "1/1/11 Wohnzimmer Deckenlicht");
    let datapoint_type = field(&app, "Datenpunkttyp").value();
    assert_eq!(datapoint_type.as_deref(), Some("1.001"));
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

#[test]
fn asks_before_a_setting_deletes_links() {
    let file = File::new("setting", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);

    enter(&mut app, "Channels", "3");
    assert_eq!(count(&app, "Allowed: 0 – 2"), 1);

    enter(&mut app, "Channels", "1");
    assert_eq!(count(&app, "Delete links?"), 1);
    app.key_press(Key::Escape);
    app.run_ok();
    assert_eq!(count(&app, "Delete links?"), 0);
    let device = kitchen(&saved(&mut app, "setting-1"));
    assert_eq!(
        device
            .objects
            .iter()
            .filter(|o| !o.links.is_empty())
            .count(),
        2
    );

    enter(&mut app, "Channels", "1");
    click(&mut app, "Delete");
    wait_until_idle(&mut app);
    let device = kitchen(&saved(&mut app, "setting-2"));
    assert_eq!(
        device
            .objects
            .iter()
            .filter(|o| !o.links.is_empty())
            .count(),
        1
    );

    press(&mut app, Modifiers::COMMAND, Key::Z);
    let device = kitchen(&saved(&mut app, "setting-3"));
    assert_eq!(
        device
            .objects
            .iter()
            .filter(|o| !o.links.is_empty())
            .count(),
        2
    );

    press(&mut app, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    let device = kitchen(&saved(&mut app, "setting-4"));
    assert_eq!(
        device
            .objects
            .iter()
            .filter(|o| !o.links.is_empty())
            .count(),
        1
    );
}

#[test]
fn edits_group_addresses() {
    let file = File::new("groups", false);
    let mut app = start(Language::German);
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");
    click(&mut app, "1 Licht");
    app.key_press(Key::ArrowRight);
    app.run_ok();
    click(&mut app, "1/0 Zentral");
    click(&mut app, "Neue Gruppenadresse…");
    // An address that is in use leaves the form open.
    enter(&mut app, "Adresse", "1/0/1");
    assert_eq!(count(&app, "Hinzufügen"), 1);
    enter(&mut app, "Name", "Alles");
    assert_eq!(count(&app, "Hinzufügen"), 1);
    enter(&mut app, "Adresse", "1/0/9");
    assert_eq!(count(&app, "Hinzufügen"), 0);

    // The new address is selected.
    enter(&mut app, "Name", "Alles an");
    enter(&mut app, "Beschreibung", "Für Feste");
    enter(&mut app, "Datenpunkttyp", "1.001");
    enter(&mut app, "Adresse", "1/0/2");
    let read = saved(&mut app, "groups-1");
    let groups = all_groups(&read);
    let group = groups.iter().find(|g| g.name == "Alles an").unwrap();
    assert_eq!(group.address.format(GroupAddressStyle::ThreeLevel), "1/0/2");
    assert_eq!(group.datapoint_type.as_deref(), Some("DPST-1-1"));
    let details = read.group_details(&group.id).unwrap();
    assert_eq!(details.description, "Für Feste");

    // Nothing uses it, so it goes without a question.
    click(&mut app, "Löschen");
    wait_until_idle(&mut app);
    let left = all_groups(&saved(&mut app, "groups-2"));
    assert_eq!(left.len(), groups.len() - 1);
}

#[test]
fn edits_links() {
    let file = File::new("links", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    click(&mut app, "Group objects");
    // The first object is the one for the alarm, which has no link.
    click(&mut app, "+");
    enter(&mut app, "Search", "flur wand");
    click(&mut app, "1/1/21 Flur Wandlicht");
    wait_until_idle(&mut app);
    let device = kitchen(&saved(&mut app, "links-1"));
    let linked = |device: &Device| device.objects.iter().map(|o| o.links.len()).sum::<usize>();
    assert_eq!(linked(&device), 5);
    assert_eq!(device.objects[0].links[0].name, "Flur Wandlicht");

    click(&mut app, "…");
    click(&mut app, "Remove link");
    wait_until_idle(&mut app);
    let device = kitchen(&saved(&mut app, "links-2"));
    assert_eq!(linked(&device), 4);
    assert!(device.objects[0].links.is_empty());
}

#[test]
fn asks_before_changes_get_lost() {
    let file = File::new("unsaved", false);
    let original = fs::read(&file.0).unwrap();
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    enter(&mut app, "Channels", "2");
    field(&app, "Channels").focus();
    app.run_ok();
    click(&mut app, "Function");
    enter(&mut app, "Name", "Herd");
    press(&mut app, Modifiers::COMMAND, Key::Q);
    assert_eq!(count(&app, "Save the changes?"), 1);
    click(&mut app, "Cancel");

    // The file that ETS has written is not replaced without a question.
    press(&mut app, Modifiers::COMMAND, Key::S);
    assert_eq!(count(&app, "Replace the file from ETS?"), 1);
    click(&mut app, "Cancel");
    assert_eq!(fs::read(&file.0).unwrap(), original);
    press(&mut app, Modifiers::COMMAND, Key::S);
    click(&mut app, "Replace");
    assert_ne!(fs::read(&file.0).unwrap(), original);

    // Now it is a file of KnxCraft.
    enter(&mut app, "Name", "Ofen");
    press(&mut app, Modifiers::COMMAND, Key::S);
    assert_eq!(count(&app, "Replace the file from ETS?"), 0);
    let read = ProjectFile::open(&file.0).unwrap();
    let device = kitchen(&read);
    assert!(device.parameters.iter().any(|p| p.value_text() == "Ofen"));
}

#[test]
fn saves_a_protected_project_twice() {
    let file = File::new("twice", true);
    let mut app = start(Language::English);
    let ctx = app.ctx.clone();
    let password = Some(common::PASSWORD.to_owned());
    app.state_mut().open_project(&ctx, file.0.clone(), password);
    wait_for(&mut app, "Erdgeschoss");
    for _ in 0..2 {
        app.state_mut().save_as(file.0.clone());
        press(&mut app, Modifiers::COMMAND, Key::S);
        assert_eq!(count(&app, "The project could not be saved"), 0);
    }
}

#[test]
fn asks_about_the_original_even_after_saving_the_same_content() {
    let file = File::new("original", false);
    let original = fs::read(&file.0).unwrap();
    let copy = File::new("same", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    click(&mut app, "Function");
    enter(&mut app, "Name", "Herd");
    app.state_mut().save_as(copy.0.clone());
    press(&mut app, Modifiers::COMMAND, Key::Z);
    press(&mut app, Modifiers::COMMAND, Key::S);
    assert_eq!(fs::read(&copy.0).unwrap(), original);

    open_kitchen(&mut app, &file);
    click(&mut app, "Function");
    enter(&mut app, "Name", "Ofen");
    press(&mut app, Modifiers::COMMAND, Key::S);
    assert_eq!(count(&app, "Replace the file from ETS?"), 1);
    assert_eq!(fs::read(&file.0).unwrap(), original);
}
