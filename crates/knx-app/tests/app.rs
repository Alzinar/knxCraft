//! Uses the app like a person would, without a window.

mod common;
mod window;

use std::fs;

use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use knx_app::{App, Language};
use knx_project::{Device, Group, GroupAddressStyle, ProjectFile};
use window::{
    File, click, count, enter, field, fill, marks, open, press, right_click, start, wait_for,
    wait_until_idle,
};

fn demo(name: &str, is_protected: bool) -> File {
    File::with(name, &common::project(is_protected))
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
    let copy = demo(name, false);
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
    let file = demo("trees", false);
    let mut app = start(Language::German);
    assert_eq!(count(&app, "Es ist kein Projekt geöffnet."), 1);
    let column = position(&app, Role::Label, "Gruppenadressen");
    assert!(column.x > 250.0, "the column before it has shrunk");
    open(&mut app, &file);
    wait_for(&mut app, "Erdgeschoss");
    assert_eq!(position(&app, Role::Label, "Gruppenadressen"), column);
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
    // The devices are on its page, not in the tree.
    app.key_press(Key::ArrowRight);
    app.run_ok();
    let label = "1.1.20 Aktor Wohnzimmer";
    assert_eq!(
        app.query_all_by_role_and_label(Role::TreeItem, label)
            .count(),
        0
    );
    click(&mut app, label);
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
    let file = demo("password", true);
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
    let file = demo("language", false);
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
fn shows_the_version() {
    let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
    for (language, menu, about) in [
        (Language::German, "Hilfe", "Über KnxCraft"),
        (Language::English, "Help", "About KnxCraft"),
    ] {
        let mut app = start(language);
        click(&mut app, menu);
        click(&mut app, about);
        assert_eq!(count(&app, about), 1);
        assert_eq!(count(&app, &version), 1);
        click(&mut app, "OK");
        assert_eq!(count(&app, &version), 0);
    }
}

#[test]
fn saves_without_losing_changes_of_others() {
    let file = demo("save", false);
    let copy = demo("copy", false);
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
    let file = demo("broken", false);
    fs::write(&file.0, "no archive").unwrap();
    let mut app = start(Language::German);
    open(&mut app, &file);
    wait_for(&mut app, "Das Projekt konnte nicht geöffnet werden");
    click(&mut app, "OK");
    assert_eq!(count(&app, "Es ist kein Projekt geöffnet."), 1);
}

#[test]
fn asks_before_replacing_a_file_whose_extension_was_left_out() {
    let file = demo("source", false);
    let other = demo("other", false);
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
    let file = demo("setting", false);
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
    let file = demo("groups", false);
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

/// The middle of the first entry with this text and role.
fn position(app: &Harness<App>, role: Role, label: &str) -> Pos2 {
    let mut found = app.query_all_by_role_and_label(role, label);
    let node = found.next().unwrap_or_else(|| panic!("{label} is missing"));
    node.rect().center()
}

/// Opens main and middle groups in the tree.
fn expand(app: &mut Harness<App>, labels: &[&str]) {
    for label in labels {
        let at = position(app, Role::TreeItem, label);
        for is_pressed in [true, false] {
            app.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed: is_pressed,
                modifiers: Modifiers::NONE,
            });
        }
        app.run_ok();
        app.key_press(Key::ArrowRight);
        app.run_ok();
    }
}

fn drag(app: &mut Harness<App>, from: Pos2, to: Pos2) {
    app.drag_at(from);
    app.run_ok();
    app.hover_at(from + vec2(-20.0, 5.0));
    app.run_ok();
    app.hover_at(to);
    app.run_ok();
}

#[test]
fn links_an_object_by_dragging_it() {
    let file = demo("links", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    expand(&mut app, &["1 Licht", "1/1 EG"]);
    click(&mut app, "1.1.10 Aktor Küche");
    click(&mut app, "Group objects");
    // The page of the device has no other way to change links.
    assert_eq!(count(&app, "+") + count(&app, "…"), 0);
    let before = kitchen(&saved(&mut app, "links-0"));
    let linked = |device: &Device| device.objects.iter().map(|o| o.links.len()).sum::<usize>();
    // The first object is the one for the alarm, which has no link.
    assert!(before.objects[0].links.is_empty());
    let object = position(&app, Role::Label, &before.objects[0].name);

    // Not on a middle group
    let folder = position(&app, Role::TreeItem, "1/1 EG");
    drag(&mut app, object, folder);
    app.drop_at(folder);
    wait_until_idle(&mut app);
    assert_eq!(linked(&kitchen(&saved(&mut app, "links-1"))), 4);

    let group = position(&app, Role::TreeItem, "1/1/21 Flur Wandlicht");
    drag(&mut app, object, group);
    app.drop_at(group);
    wait_until_idle(&mut app);
    let device = kitchen(&saved(&mut app, "links-2"));
    assert_eq!(linked(&device), 5);
    assert_eq!(device.objects[0].links[0].name, "Flur Wandlicht");

    // Not a second time
    drag(&mut app, object, group);
    assert_eq!(count(&app, "Already linked"), 1);
    app.drop_at(group);
    wait_until_idle(&mut app);
    assert_eq!(linked(&kitchen(&saved(&mut app, "links-3"))), 5);

    // Links are removed on the page of the group address.
    click(&mut app, "1/1/21 Flur Wandlicht");
    click(&mut app, "…");
    click(&mut app, "Remove link");
    wait_until_idle(&mut app);
    let used = saved(&mut app, "links-4").devices("en-US").unwrap();
    let before = ProjectFile::open(&file.0)
        .unwrap()
        .devices("en-US")
        .unwrap();
    let count = |devices: &[Device]| devices.iter().map(linked).sum::<usize>();
    assert_eq!(count(&used), count(&before));
}

#[test]
fn opens_groups_while_something_is_held_above_them() {
    let file = demo("hold", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    click(&mut app, "Group objects");
    let device = kitchen(&ProjectFile::open(&file.0).unwrap());
    let object = position(&app, Role::Label, &device.objects[0].name);
    let group = position(&app, Role::TreeItem, "1 Licht");
    drag(&mut app, object, group);
    for _ in 0..10 {
        app.step();
    }
    assert_eq!(count(&app, "1/1 EG"), 1);
    app.drop_at(group);
    app.run_ok();
}

#[test]
fn shows_only_context_menus_with_entries() {
    let file = demo("menus", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    for row in ["Küche", "1.1.10 Aktor Küche", "1 Licht"] {
        right_click(&mut app, row);
        for entry in ["Open…", "Save", "Save as…"] {
            assert_eq!(count(&app, entry), 0, "{entry}");
        }
        let has_menu = row == "1 Licht";
        assert_eq!(count(&app, "New group address…"), usize::from(has_menu));
        app.key_press(Key::Escape);
        app.run_ok();
    }
}

#[test]
fn asks_before_changes_get_lost() {
    let file = demo("unsaved", false);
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
    let file = demo("twice", true);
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
    let file = demo("original", false);
    let original = fs::read(&file.0).unwrap();
    let copy = demo("same", false);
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

#[test]
fn marks_changed_devices_in_every_tree() {
    let status = "Changed, programming needed";
    let file = demo("marks", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    assert_eq!(marks(&app, status), 0);
    click(&mut app, "Function");
    enter(&mut app, "Name", "Herd");
    // The device, its room, the floor, the building, and the main group
    assert_eq!(marks(&app, status), 4 + 1);
    // Topology: the device, its line and the area
    click(&mut app, "Topology");
    assert_eq!(marks(&app, status), 3 + 1);
    // Groups: the main group already, then the middle groups with the lights and
    // with the central address
    click(&mut app, "1 Licht");
    app.key_press(Key::ArrowRight);
    app.run_ok();
    assert_eq!(marks(&app, status), 3 + 3);

    right_click(&mut app, "1.1 Hauptlinie");
    assert_eq!(count(&app, "Program all…"), 1);
    app.key_press(Key::Escape);
    app.run_ok();
    right_click(&mut app, "1/2 OG");
    assert_eq!(count(&app, "Program all…"), 0);
    app.key_press(Key::Escape);
    app.run_ok();

    press(&mut app, Modifiers::COMMAND, Key::Z);
    assert_eq!(marks(&app, status), 0);
}

#[test]
fn changes_the_properties_of_devices_and_rooms() {
    let file = demo("properties", false);
    let mut app = start(Language::English);
    open_kitchen(&mut app, &file);
    click(&mut app, "Properties");
    enter(&mut app, "Name", "Dimmer");
    // The trees and the heading show the new name.
    assert!(count(&app, "1.1.10 Dimmer") > 1);
    fill(&mut app, "Comment", "Line 1");
    app.key_press(Key::Enter);
    app.run_ok();
    field(&app, "Comment").type_text("Line 2");
    app.run_ok();
    field(&app, "Description").focus();
    wait_until_idle(&mut app);
    // None of this is in the memory of the device.
    assert_eq!(marks(&app, "Changed, programming needed"), 0);

    click(&mut app, "Küche");
    enter(&mut app, "Name", "Wohnküche");
    enter(&mut app, "Number", "0.2");
    click(&mut app, "1.1.10 Dimmer");
    let location = app.query_all_by_label_contains("Wohnküche").count();
    assert!(location > 1);

    let project = saved(&mut app, "properties-saved");
    let id = project.device_id("1.1.10").unwrap();
    let device = project.device(&id, "en-US").unwrap();
    assert_eq!(device.name, "Dimmer");
    assert_eq!(device.location.last().unwrap(), "Wohnküche");
    let comment = project.device_details(&id).unwrap().comment;
    assert_eq!(comment, "Line 1\nLine 2");

    for _ in 0..4 {
        press(&mut app, Modifiers::COMMAND, Key::Z);
    }
    assert!(count(&app, "1.1.10 Aktor Küche") > 1);
    assert!(!app.state().is_busy());
}

#[test]
fn adds_a_device_to_a_room() {
    let file = demo("device", false);
    let mut app = start(Language::German);
    open(&mut app, &file);
    wait_until_idle(&mut app);
    right_click(&mut app, "Küche");
    click(&mut app, "Gerät hinzufügen…");
    wait_until_idle(&mut app);
    assert_eq!(count(&app, "Ort: Küche"), 1);
    let address = field(&app, "Physikalische Adresse").value();
    let address = address.unwrap();
    // Nothing happens without a product.
    app.get_by_label("Hinzufügen").click();
    app.run_ok();
    assert!(!app.state().is_busy());
    let product = "SW-2 · Schaltaktor · Muster & Söhne · Switching V1.0";
    fill(&mut app, "Suchen", "schalt muster");
    click(&mut app, product);
    // An address that is in use is refused, and the form stays.
    fill(&mut app, "Physikalische Adresse", "1.1.10");
    click(&mut app, "Hinzufügen");
    wait_until_idle(&mut app);
    let text = "Diese physikalische Adresse gibt es im Projekt schon: 1.1.10";
    assert_eq!(count(&app, text), 1);
    fill(&mut app, "Physikalische Adresse", &address);
    fill(&mut app, "Name", "Neuer Aktor");
    click(&mut app, "Hinzufügen");
    wait_until_idle(&mut app);

    // It is selected, and can be changed at once.
    let label = format!("{address} Neuer Aktor");
    assert!(count(&app, &label) > 0);
    assert_eq!(count(&app, "Allgemein"), 1);
    let id = |file: &ProjectFile| file.device_id(&address).ok();
    let project = saved(&mut app, "device-added");
    let device = project.device(&id(&project).unwrap(), "de").unwrap();
    assert_eq!(device.location.last().map(String::as_str), Some("Küche"));

    press(&mut app, Modifiers::COMMAND, Key::Z);
    assert_eq!(count(&app, &label), 0);
    assert!(id(&saved(&mut app, "device-undone")).is_none());
    press(&mut app, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert!(count(&app, &label) > 0);
}

#[test]
fn adds_a_device_from_a_product_file() {
    let file = demo("device-file", false);
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_until_idle(&mut app);
    right_click(&mut app, "Küche");
    click(&mut app, "Add device…");
    wait_until_idle(&mut app);
    let ctx = app.ctx.clone();
    // This one has no products.
    let wrong = File::with("empty-products", &common::products(None));
    app.state_mut().load_products(&ctx, wrong.0.clone());
    wait_until_idle(&mut app);
    let text = "the file does not contain products";
    assert_eq!(count(&app, text), 1, "{}", window::labels(&app));
    let products = File::with("products", &common::products(Some("M-00FB")));
    app.state_mut().load_products(&ctx, products.0.clone());
    wait_until_idle(&mut app);
    assert_eq!(count(&app, text), 0);
    // The only product is chosen already.
    click(&mut app, "Add");
    wait_until_idle(&mut app);
    let project = saved(&mut app, "device-imported");
    let products = project.products("en").unwrap();
    let makers: Vec<_> = products.iter().map(|p| p.manufacturer.as_str()).collect();
    assert_eq!(makers, ["Muster & Söhne", "Neu & Söhne"]);
    let devices = project.devices("en").unwrap();
    let device = devices.iter().find(|d| d.manufacturer == "Neu & Söhne");
    let device = device.unwrap();
    assert!(device.has_product_data && !device.parameters.is_empty());
    assert_eq!(device.location.last().map(String::as_str), Some("Küche"));

    // Undoing removes the product data again.
    press(&mut app, Modifiers::COMMAND, Key::Z);
    let project = saved(&mut app, "device-gone");
    assert_eq!(project.products("en").unwrap().len(), 1);
}

#[test]
fn creates_a_project() {
    let mut app = start(Language::English);
    click(&mut app, "New…");
    assert_eq!(count(&app, "New project"), 1);
    fill(&mut app, "Name", "My house");
    app.key_press(Key::Enter);
    app.run_ok();
    wait_until_idle(&mut app);
    assert_eq!(count(&app, "New project"), 0);
    assert!(count(&app, "not saved yet") > 0);

    // Devices come from a product file, and group addresses can be added.
    app.query_all_by_role_and_label(Role::TreeItem, "My house")
        .next()
        .unwrap()
        .click_secondary();
    app.run_ok();
    click(&mut app, "Add device…");
    wait_until_idle(&mut app);
    let products = File::with("first-products", &common::products(Some("M-00FB")));
    let ctx = app.ctx.clone();
    app.state_mut().load_products(&ctx, products.0.clone());
    wait_until_idle(&mut app);
    click(&mut app, "Add");
    wait_until_idle(&mut app);
    assert!(count(&app, "1.1.1 Switch actuator") + count(&app, "1.1.1 Schaltaktor") > 0);

    // Another one asks what to do with the changes. Cancelling keeps them.
    press(&mut app, Modifiers::COMMAND, Key::N);
    click(&mut app, "Cancel");
    assert_eq!(count(&app, "New project"), 0);
    let project = saved(&mut app, "created");
    assert_eq!(project.name(), "My house");
    assert_eq!(project.devices("en").unwrap().len(), 1);
    assert_eq!(count(&app, "not saved yet"), 0);

    // Now everything is saved, so there is no question.
    press(&mut app, Modifiers::COMMAND, Key::N);
    assert_eq!(count(&app, "New project"), 1);
}

#[test]
fn adds_locations() {
    let file = demo("locations", false);
    let mut app = start(Language::English);
    open(&mut app, &file);
    wait_until_idle(&mut app);
    right_click(&mut app, "Erdgeschoss");
    click(&mut app, "Add location…");
    assert_eq!(count(&app, "Location: Erdgeschoss"), 1);
    fill(&mut app, "Name", "Pantry");
    click(&mut app, "Add");
    wait_until_idle(&mut app);
    assert_eq!(count(&app, "Location: Erdgeschoss"), 0);
    assert!(count(&app, "Pantry") > 0);

    // The type can be chosen.
    right_click(&mut app, "Küche");
    click(&mut app, "Add location…");
    fill(&mut app, "Name", "Fuse box");
    app.key_press(Key::Enter);
    app.run_ok();
    wait_until_idle(&mut app);
    // Nothing fits into a distribution board, except for devices.
    app.query_all_by_role_and_label(Role::TreeItem, "Fuse box")
        .next()
        .unwrap()
        .click_secondary();
    app.run_ok();
    assert_eq!(count(&app, "Add location…"), 0);
    click(&mut app, "Add device…");
    wait_until_idle(&mut app);
    click(&mut app, "Cancel");

    press(&mut app, Modifiers::COMMAND, Key::Z);
    wait_until_idle(&mut app);
    assert_eq!(count(&app, "Fuse box"), 0);
    let project = saved(&mut app, "locations-saved");
    let floor = &project.buildings()[0].places[0];
    let pantry = floor.places.iter().find(|p| p.name == "Pantry").unwrap();
    assert_eq!(
        pantry.kind,
        knx_project::PlaceKind::Space("Room".to_owned())
    );
}
