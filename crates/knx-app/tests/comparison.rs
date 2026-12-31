//! Compares two projects in the window for that.

#[allow(dead_code)]
mod common;
mod window;

use std::fs;

use eframe::egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use knx_app::{App, Export, Language};
use knx_project::{GroupAddress, GroupAddressStyle, ProjectFile, Side};
use window::{File, click, count, enter, labels, open, start, wait_for};

/// The demo project with a new group address and without a name of another one.
fn newer() -> Vec<u8> {
    let mut project = ProjectFile::from_bytes(common::project(false)).unwrap();
    let groups = project.groups_mut();
    let address = GroupAddress::parse("1/1/99", GroupAddressStyle::ThreeLevel).unwrap();
    groups.add_group(address, "Markise", None).unwrap();
    groups.rename("P-0001-0_GA-2", "Küche Insel").unwrap();
    project.to_bytes().unwrap()
}

fn compare_with(app: &mut Harness<App>, side: Side, file: &File) {
    let ctx = app.ctx.clone();
    app.state().compare_with(&ctx, side, file.0.clone());
}

#[test]
fn shows_and_exports_the_differences_to_the_open_project() {
    let old = File::with("old", &common::project(false));
    let new = File::with("new", &newer());
    let mut app = start(Language::English);
    open(&mut app, &old);
    wait_for(&mut app, "Musterhaus");
    click(&mut app, "View");
    click(&mut app, "Compare projects");
    // The open project is the first one.
    assert_eq!(count(&app, "open now"), 1, "{}", labels(&app));
    assert_eq!(count(&app, "Choose project…"), 1);
    compare_with(&mut app, Side::Second, &new);
    wait_for(&mut app, "Groups (2)");
    assert_eq!(count(&app, "Devices (0)"), 1, "{}", labels(&app));
    assert_eq!(count(&app, "1/1/99 Markise"), 1);
    assert_eq!((count(&app, "missing"), count(&app, "present")), (1, 1));
    assert_eq!(count(&app, "Küche Deckenlicht"), 1);
    assert_eq!(count(&app, "Küche Insel"), 1);
    click(&mut app, "Collapse all");
    assert_eq!(count(&app, "Küche Insel"), 0);
    click(&mut app, "1/1/1 Küche Insel");
    assert_eq!(count(&app, "Küche Insel"), 1);

    let ctx = app.ctx.clone();
    for (export, extension, expected, unexpected) in [
        (Export::Report, "html", "Küche Insel", "Arbeitsplatte"),
        (
            Export::Groups(Side::Second),
            "xml",
            "Markise",
            "Arbeitsplatte",
        ),
        (
            Export::Groups(Side::First),
            "xml",
            "Küche Deckenlicht",
            "Markise",
        ),
    ] {
        let path = new.0.with_extension(extension);
        app.state().export_comparison(&ctx, export, path.clone());
        app.run_ok();
        let content = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(content.contains(expected), "{content}");
        assert!(!content.contains(unexpected), "{content}");
    }

    // The same file on both sides, instead of the open project
    compare_with(&mut app, Side::First, &new);
    wait_for(&mut app, "Groups (0)");
    click(&mut app, "Use the open project");
    wait_for(&mut app, "Groups (2)");
}

#[test]
fn works_without_an_open_project_and_asks_for_the_password() {
    let first = File::with("first", &common::project(false));
    let second = File::with("second", &common::project(true));
    let mut app = start(Language::German);
    click(&mut app, "Darstellung");
    click(&mut app, "Projekte vergleichen");
    assert_eq!(count(&app, "Projekt auswählen…"), 2, "{}", labels(&app));
    compare_with(&mut app, Side::First, &first);
    wait_for(&mut app, "Anderes Projekt…");
    compare_with(&mut app, Side::Second, &second);
    wait_for(&mut app, "Passwort eingeben");
    for (password, expected) in [
        ("falsch", "Das Passwort ist falsch."),
        (common::PASSWORD, "Geräte (0)"),
    ] {
        app.get_by_label("Passwort").focus();
        app.run_ok();
        app.get_by_label("Passwort").type_text(password);
        app.run_ok();
        app.key_press(Key::Enter);
        app.run_ok();
        wait_for(&mut app, expected);
    }
    assert_eq!(count(&app, "Keine Unterschiede"), 2, "{}", labels(&app));
}

#[test]
fn follows_the_edits_of_the_open_project() {
    let old = File::with("edited", &common::project(false));
    let mut app = start(Language::English);
    open(&mut app, &old);
    wait_for(&mut app, "Musterhaus");
    click(&mut app, "1 Licht");
    click(&mut app, "View");
    click(&mut app, "Compare projects");
    compare_with(&mut app, Side::Second, &old);
    wait_for(&mut app, "Groups (0)");
    enter(&mut app, "Name", "Beleuchtung");
    wait_for(&mut app, "Groups (1)");
    assert_eq!(count(&app, "changed"), 2, "{}", labels(&app));
}
