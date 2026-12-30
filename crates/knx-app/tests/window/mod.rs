//! Uses the app like a person would, without a window.

#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use knx_app::{App, Language};

/// A project file that is removed after the test.
pub struct File(pub PathBuf);

impl File {
    pub fn with(name: &str, content: &[u8]) -> Self {
        let name = format!("knx-app-{}-{name}.knxproj", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, content).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn start(language: Language) -> Harness<'static, App> {
    // A dialog that grows is drawn several times until it is in its place. A click
    // before that would miss its buttons.
    let builder = Harness::builder()
        .with_size([1400.0, 900.0])
        .with_max_steps(20);
    builder.build_eframe(|_| App::new(language))
}

pub fn open(app: &mut Harness<App>, file: &File) {
    let ctx = app.ctx.clone();
    app.state_mut().open_project(&ctx, file.0.clone(), None);
}

/// Waits for the thread in the background.
pub fn wait_for(app: &mut Harness<App>, label: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    while app.query_all_by_label(label).next().is_none() {
        assert!(Instant::now() < end, "{label} does not appear");
        std::thread::sleep(Duration::from_millis(10));
        app.step();
    }
    app.run_ok();
}

pub fn click(app: &mut Harness<App>, label: &str) {
    app.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("{label} is missing"))
        .click();
    app.run_ok();
}

pub fn count(app: &Harness<App>, label: &str) -> usize {
    app.query_all_by_label(label).count()
}

/// The text field with this label. A dialog comes after what is behind it.
pub fn field<'a>(app: &'a Harness<App>, label: &'a str) -> Node<'a> {
    let is_field = |role| matches!(role, Role::TextInput | Role::MultilineTextInput);
    app.query_all_by_label(label)
        .rfind(|node| is_field(node.accesskit_node().role()))
        .unwrap_or_else(|| panic!("{label} is missing"))
}

/// Replaces the text of a field and confirms it.
pub fn enter(app: &mut Harness<App>, label: &str, text: &str) {
    fill(app, label, text);
    app.key_press(Key::Enter);
    app.run_ok();
    wait_until_idle(app);
}

/// Replaces the text of a field.
pub fn fill(app: &mut Harness<App>, label: &str, text: &str) {
    field(app, label).focus();
    app.run_ok();
    app.key_press_modifiers(Modifiers::COMMAND, Key::A);
    app.run_ok();
    field(app, label).type_text(text);
    app.run_ok();
}

/// Waits until all edits are made.
pub fn wait_until_idle(app: &mut Harness<App>) {
    let end = Instant::now() + Duration::from_secs(60);
    app.run_ok();
    while app.state().is_busy() {
        assert!(Instant::now() < end, "the edit does not finish");
        std::thread::sleep(Duration::from_millis(10));
        app.step();
    }
    app.run_ok();
}

pub fn press(app: &mut Harness<App>, modifiers: Modifiers, key: Key) {
    app.key_press_modifiers(modifiers, key);
    wait_until_idle(app);
}

/// Opens the context menu.
pub fn right_click(app: &mut Harness<App>, label: &str) {
    app.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("{label} is missing"))
        .click_secondary();
    app.run_ok();
}

/// How many entries have an icon with this meaning.
pub fn marks(app: &Harness<App>, status: &str) -> usize {
    app.query_all_by_role_and_label(Role::Image, status).count()
}

/// All texts on the screen, for the message of a failed test.
pub fn labels(app: &Harness<App>) -> String {
    let texts = app.query_all_by(|node| node.role() == Role::Label || node.role() == Role::Button);
    let texts = texts.filter_map(|node| {
        let node = node.accesskit_node();
        node.value().or_else(|| node.label())
    });
    texts.collect::<Vec<_>>().join(" | ")
}
