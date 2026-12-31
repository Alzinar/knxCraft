//! The menu in the menu bar of macOS.
//!
//! macOS takes the shortcuts of the menu away from the window. So an entry with
//! a shortcut hands the app the keys, as if there was no menu. That way they do
//! the same as before, for example undo typing in a text field.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use egui::{Context, Event, Key, KeyboardShortcut, ViewportCommand, ViewportId};
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{
    AboutMetadata, CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem,
    Result, Submenu,
};

use crate::app::{DeviceView, NEW, OPEN, QUIT, REDO, SAVE, SAVE_AS, UNDO};
use crate::texts::Language;

const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::A);

/// What the menu depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub language: Language,
    pub view: DeviceView,
    pub is_open: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The dialog of macOS for choosing a file is open. It handles the shortcuts
    /// for editing by itself.
    pub is_choosing_file: bool,
}

/// What the user has chosen in the menu, unless it was a shortcut.
pub enum Choice {
    View(DeviceView),
    Monitor,
    Comparison,
    Language(Language),
}

pub struct NativeMenu {
    menu: Menu,
    state: Option<State>,
    chosen: Receiver<String>,
    /// For the next frame of a window.
    keys: Vec<(ViewportId, Event)>,
}

/// The window that the user is working in.
pub fn focused_window(ctx: &Context) -> ViewportId {
    ctx.input(|input| {
        let mut windows = input.raw.viewports.iter();
        let focused = windows.find(|(_, window)| window.focused == Some(true));
        focused.map_or(ViewportId::ROOT, |(id, _)| *id)
    })
}

impl NativeMenu {
    /// Only once, in the main thread, and after the window exists.
    pub fn new(ctx: &Context) -> Self {
        let (sender, chosen) = channel();
        let ctx = ctx.clone();
        let handler = move |event: MenuEvent| {
            let _ = sender.send(event.id().as_ref().to_owned());
            ctx.request_repaint();
        };
        MenuEvent::set_event_handler(Some(Arc::new(handler)));
        Self {
            menu: Menu::new(),
            state: None,
            chosen,
            keys: Vec::new(),
        }
    }

    pub fn update(&mut self, state: State) {
        if self.state == Some(state) {
            return;
        }
        self.state = Some(state);
        match build(state) {
            Ok((menu, windows)) => {
                menu.init_for_nsapp();
                windows.set_as_windows_menu_for_nsapp();
                // The old one goes only now, so that there is always a menu.
                self.menu = menu;
            }
            Err(error) => eprintln!("menu: {error}"),
        }
    }

    /// The keys that this window gets.
    pub fn take_keys(&mut self, window: ViewportId) -> impl Iterator<Item = Event> {
        let keys = self
            .keys
            .extract_if(.., move |(target, _)| *target == window);
        keys.map(|(_, key)| key)
    }

    pub fn choices(&mut self, ctx: &Context) -> Vec<Choice> {
        let mut choices = Vec::new();
        let focused = focused_window(ctx);
        while let Ok(id) = self.chosen.try_recv() {
            let is_choosing_file = self.state.is_some_and(|state| state.is_choosing_file);
            let shortcut = match id.as_str() {
                _ if is_choosing_file => continue,
                "new" => NEW,
                "open" => OPEN,
                "save" => SAVE,
                "save as" => SAVE_AS,
                "quit" => QUIT,
                "undo" => UNDO,
                "redo" => REDO,
                "select all" => SELECT_ALL,
                "cut" => {
                    ctx.send_viewport_cmd_to(focused, ViewportCommand::RequestCut);
                    continue;
                }
                "copy" => {
                    ctx.send_viewport_cmd_to(focused, ViewportCommand::RequestCopy);
                    continue;
                }
                "paste" => {
                    ctx.send_viewport_cmd_to(focused, ViewportCommand::RequestPaste);
                    continue;
                }
                "buildings" => {
                    choices.push(Choice::View(DeviceView::Buildings));
                    continue;
                }
                "topology" => {
                    choices.push(Choice::View(DeviceView::Topology));
                    continue;
                }
                "monitor" => {
                    choices.push(Choice::Monitor);
                    continue;
                }
                "comparison" => {
                    choices.push(Choice::Comparison);
                    continue;
                }
                code => {
                    let mut all = Language::ALL.into_iter();
                    let language = all.find(|language| language.code() == code);
                    choices.extend(language.map(Choice::Language));
                    continue;
                }
            };
            // Everything else is about the project, which has the main window.
            let target = match id.as_str() {
                "undo" | "redo" | "select all" => focused,
                _ => ViewportId::ROOT,
            };
            for pressed in [true, false] {
                let key = Event::Key {
                    key: shortcut.logical_key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: shortcut.modifiers | egui::Modifiers::MAC_CMD,
                };
                self.keys.push((target, key));
            }
            ctx.request_repaint_of(target);
        }
        choices
    }
}

fn build(state: State) -> Result<(Menu, Submenu)> {
    let t = state.language.texts();
    let entry = |id: &str, text: &str, is_enabled, modifiers, code: Option<Code>| {
        let accelerator = code.map(|code| Accelerator::new(modifiers, code));
        MenuItem::with_id(id, text, is_enabled, accelerator)
    };
    let command = Modifiers::META;
    let shift = Modifiers::META | Modifiers::SHIFT;
    let is_free = !state.is_choosing_file;
    let line = PredefinedMenuItem::separator;

    let about = AboutMetadata {
        name: Some("KnxCraft".to_owned()),
        version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        ..Default::default()
    };
    let app = Submenu::with_items(
        "KnxCraft",
        true,
        &[
            &PredefinedMenuItem::about(Some(t.about), Some(about)),
            &line(),
            &PredefinedMenuItem::services(Some(t.services)),
            &line(),
            &PredefinedMenuItem::hide(Some(t.hide)),
            &PredefinedMenuItem::hide_others(Some(t.hide_others)),
            &PredefinedMenuItem::show_all(Some(t.show_all)),
            &line(),
            // The entry of macOS ends the app without asking about changes.
            &entry("quit", t.quit_app, is_free, command, Some(Code::KeyQ)),
        ],
    )?;

    let can_save = is_free && state.is_open;
    let project = Submenu::with_items(
        t.project,
        true,
        &[
            &entry("new", t.new_project, is_free, command, Some(Code::KeyN)),
            &entry("open", t.open, is_free, command, Some(Code::KeyO)),
            &line(),
            &entry("save", t.save, can_save, command, Some(Code::KeyS)),
            &entry("save as", t.save_as, can_save, shift, Some(Code::KeyS)),
        ],
    )?;

    let edit = Submenu::new(t.edit, true);
    edit.append_items(&[
        &entry("undo", t.undo, state.can_undo, command, Some(Code::KeyZ)),
        &entry("redo", t.redo, state.can_redo, shift, Some(Code::KeyZ)),
        &line(),
    ])?;
    if is_free {
        for (id, text, code) in [
            ("cut", t.cut, Code::KeyX),
            ("copy", t.copy, Code::KeyC),
            ("paste", t.paste, Code::KeyV),
            ("select all", t.select_all, Code::KeyA),
        ] {
            edit.append(&entry(id, text, true, command, Some(code)))?;
        }
    } else {
        edit.append_items(&[
            &PredefinedMenuItem::cut(Some(t.cut)),
            &PredefinedMenuItem::copy(Some(t.copy)),
            &PredefinedMenuItem::paste(Some(t.paste)),
            &PredefinedMenuItem::select_all(Some(t.select_all)),
        ])?;
    }

    let choice = |id: &str, text: &str, is_checked| {
        CheckMenuItem::with_id(id, text, is_free, is_checked, None)
    };
    let languages = Language::ALL.map(|language| {
        let is_current = language == state.language;
        choice(language.code(), language.name(), is_current)
    });
    let languages: Vec<_> = languages
        .iter()
        .map(|item| item as &dyn IsMenuItem)
        .collect();
    let is_topology = state.view == DeviceView::Topology;
    let view = Submenu::with_items(
        t.view,
        true,
        &[
            &choice("buildings", t.buildings, !is_topology),
            &choice("topology", t.topology, is_topology),
            &line(),
            &entry("monitor", t.monitor, true, command, None),
            &entry("comparison", t.compare_projects, true, command, None),
            &line(),
            &Submenu::with_items(t.language, true, &languages)?,
        ],
    )?;

    let window = Submenu::with_items(
        t.window,
        true,
        &[
            &PredefinedMenuItem::minimize(Some(t.minimize)),
            &PredefinedMenuItem::maximize(Some(t.zoom)),
            &PredefinedMenuItem::fullscreen(Some(t.full_screen)),
        ],
    )?;
    let menu = Menu::with_items(&[&app, &project, &edit, &view, &window])?;
    Ok((menu, window))
}
