//! The window: menu, the two trees and the editor.
//!
//! Reading a project can take seconds, so it happens in the background. The
//! results come back through a channel.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use egui::{
    CentralPanel, Context, Id, Key, KeyboardShortcut, MenuBar, Modal, Modifiers, Panel, Sense,
    TextEdit, Ui, ViewportCommand, vec2,
};
use knx_project::{Error, ProjectFile};

use crate::editor::Editor;
use crate::model::{Model, Selection, fingerprint};
use crate::texts::{Language, Texts};
use crate::tree::{Icon, Tree, paint_icon};

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const LANGUAGE_KEY: &str = "language";

/// Which of the two views the left column shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceView {
    Buildings,
    Topology,
}

struct Open {
    file: Arc<ProjectFile>,
    path: PathBuf,
    /// Of the file on disk when it was opened or saved.
    fingerprint: u64,
    model: Model,
    buildings: Tree,
    topology: Tree,
    groups: Tree,
    selection: Selection,
}

/// What a thread in the background has finished.
enum Done {
    OpenChosen(Option<PathBuf>),
    SaveChosen(Option<PathBuf>),
    Opened {
        path: PathBuf,
        result: Result<Box<(ProjectFile, u64, Model)>, Error>,
    },
    Reread {
        language: Language,
        result: Result<Model, Error>,
    },
}

/// Only one thing can run at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    /// The dialog of the operating system for choosing a file.
    Dialog,
    Opening,
    Reading,
}

enum Dialog {
    Password {
        path: PathBuf,
        input: String,
        is_wrong: bool,
    },
    Message {
        title: String,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Open,
    Save,
    SaveAs,
    Language(Language),
}

pub struct App {
    language: Language,
    open: Option<Open>,
    view: DeviceView,
    editor: Editor,
    busy: Option<Busy>,
    dialog: Option<Dialog>,
    status: String,
    window_title: String,
    done: Receiver<Done>,
    sender: Sender<Done>,
}

impl App {
    pub fn new(language: Language) -> Self {
        let (sender, done) = channel();
        Self {
            language,
            open: None,
            view: DeviceView::Buildings,
            editor: Editor::new(),
            busy: None,
            dialog: None,
            status: String::new(),
            window_title: String::new(),
            done,
            sender,
        }
    }

    /// Uses the language of the last time, or that of the operating system.
    pub fn restored(storage: Option<&dyn eframe::Storage>) -> Self {
        let language = storage
            .and_then(|storage| storage.get_string(LANGUAGE_KEY))
            .or_else(sys_locale::get_locale)
            .unwrap_or_default();
        Self::new(Language::from_code(&language))
    }

    fn run(&mut self, ctx: &Context, busy: Busy, job: impl FnOnce() -> Done + Send + 'static) {
        self.busy = Some(busy);
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            // Fails only if the window is closed already.
            let _ = sender.send(job());
            ctx.request_repaint();
        });
    }

    /// Opens a project. The one that is open now stays until this has worked.
    pub fn open_project(&mut self, ctx: &Context, path: PathBuf, password: Option<String>) {
        let language = self.language;
        self.status.clear();
        self.run(ctx, Busy::Opening, move || {
            let result = read_project(&path, password.as_deref(), language);
            Done::Opened { path, result }
        });
    }

    fn change_language(&mut self, ctx: &Context, language: Language) {
        self.status.clear();
        let Some(open) = &self.open else {
            self.language = language;
            return;
        };
        let file = Arc::clone(&open.file);
        self.run(ctx, Busy::Reading, move || Done::Reread {
            language,
            result: Model::read(&file, language.code()),
        });
    }

    fn command(&mut self, command: Command, ctx: &Context, frame: &eframe::Frame) {
        if self.busy.is_some() || self.dialog.is_some() {
            return;
        }
        let t = self.language.texts();
        match command {
            Command::Language(language) => self.change_language(ctx, language),
            Command::Open => {
                // macOS needs the dialog to be created in the main thread.
                let choice = rfd::AsyncFileDialog::new()
                    .set_parent(frame)
                    .add_filter(t.ets_project, &["knxproj"])
                    .pick_file();
                self.run(ctx, Busy::Dialog, move || {
                    let file = pollster::block_on(choice);
                    Done::OpenChosen(file.map(|file| file.path().to_owned()))
                });
            }
            Command::Save => self.save(),
            Command::SaveAs => {
                let Some(open) = &self.open else { return };
                let name = open.path.file_name().unwrap_or_default();
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_parent(frame)
                    .add_filter(t.ets_project, &["knxproj"])
                    .set_file_name(name.to_string_lossy());
                if let Some(folder) = open.path.parent() {
                    dialog = dialog.set_directory(folder);
                }
                let choice = dialog.save_file();
                self.run(ctx, Busy::Dialog, move || {
                    let file = pollster::block_on(choice);
                    Done::SaveChosen(file.map(|file| file.path().to_owned()))
                });
            }
        }
    }

    /// Saves to the file that was opened, unless another program has changed it.
    pub fn save(&mut self) {
        let Some(open) = &self.open else { return };
        let is_changed = match fs::read(&open.path) {
            Ok(content) => fingerprint(&content) != open.fingerprint,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return self.not_saved(&Error::Io(error.to_string())),
        };
        if is_changed {
            let t = self.language.texts();
            self.dialog = Some(Dialog::Message {
                title: t.not_saved.to_owned(),
                text: t.changed_outside.to_owned(),
            });
            return;
        }
        let path = open.path.clone();
        self.save_as(path);
    }

    pub fn save_as(&mut self, mut path: PathBuf) {
        let Some(open) = &mut self.open else { return };
        if path.extension().is_none() {
            path.set_extension("knxproj");
            // The dialog has asked only about the name without the extension.
            if path.exists() {
                let t = self.language.texts();
                self.dialog = Some(Dialog::Message {
                    title: t.not_saved.to_owned(),
                    text: format!("{} {}", t.file_exists, path.display()),
                });
                return;
            }
        }
        let result = open.file.save(&path).and_then(|()| open.file.to_bytes());
        match result {
            Ok(content) => {
                open.fingerprint = fingerprint(&content);
                self.status = format!("{} {}", self.language.texts().saved, path.display());
                open.path = path;
            }
            Err(error) => self.not_saved(&error),
        }
    }

    fn not_saved(&mut self, error: &Error) {
        let t = self.language.texts();
        self.dialog = Some(Dialog::Message {
            title: t.not_saved.to_owned(),
            text: t.error(error),
        });
    }

    fn finish(&mut self, ctx: &Context, done: Done) {
        self.busy = None;
        match done {
            Done::OpenChosen(Some(path)) => self.open_project(ctx, path, None),
            Done::SaveChosen(Some(path)) => self.save_as(path),
            Done::OpenChosen(None) | Done::SaveChosen(None) => {}
            Done::Opened { path, result } => match result {
                Ok(content) => {
                    let (file, fingerprint, model) = *content;
                    self.open = Some(Open {
                        file: Arc::new(file),
                        path,
                        fingerprint,
                        model,
                        buildings: Tree::default(),
                        topology: Tree::default(),
                        groups: Tree::default(),
                        selection: Selection::Project,
                    });
                    self.fill_trees();
                    self.open_first_levels();
                }
                Err(error @ (Error::PasswordProtected | Error::WrongPassword)) => {
                    self.dialog = Some(Dialog::Password {
                        path,
                        input: String::new(),
                        is_wrong: error == Error::WrongPassword,
                    });
                }
                Err(error) => self.not_opened(&error),
            },
            Done::Reread { language, result } => match result {
                Ok(model) => {
                    self.language = language;
                    if let Some(open) = &mut self.open {
                        open.model = model;
                    }
                    self.fill_trees();
                }
                Err(error) => self.not_opened(&error),
            },
        }
    }

    fn not_opened(&mut self, error: &Error) {
        let t = self.language.texts();
        self.dialog = Some(Dialog::Message {
            title: t.not_opened.to_owned(),
            text: t.error(error),
        });
    }

    fn fill_trees(&mut self) {
        let t = self.language.texts();
        let Some(open) = &mut self.open else { return };
        let model = &open.model;
        open.buildings.nodes = model.place_tree(&model.buildings, t, t.no_location);
        open.topology.nodes = model.place_tree(&model.topology, t, t.no_line);
        open.groups.nodes = model.group_tree();
        self.editor.load(&open.file, model, &open.selection, t);
    }

    fn open_first_levels(&mut self) {
        let Some(open) = &mut self.open else { return };
        for tree in [&mut open.buildings, &mut open.topology] {
            let mut keys = Vec::new();
            for node in &tree.nodes {
                keys.push(node.key.clone());
                keys.extend(node.children.iter().map(|child| child.key.clone()));
            }
            for key in keys {
                tree.open(&key);
            }
        }
    }

    /// Shows an entry in the editor and finds it in the trees.
    fn select(&mut self, selection: Selection) {
        let t = self.language.texts();
        let Some(open) = &mut self.open else { return };
        if open.selection == selection || !open.model.contains(&selection) {
            return;
        }
        match selection {
            Selection::Group(_) | Selection::Range(_) => open.groups.reveal(&selection),
            _ => {
                open.buildings.reveal(&selection);
                open.topology.reveal(&selection);
            }
        }
        self.editor.load(&open.file, &open.model, &selection, t);
        open.selection = selection;
    }

    fn menu_bar(&mut self, ui: &mut Ui, command: &mut Option<Command>) {
        let t = self.language.texts();
        let is_open = self.open.is_some();
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t.project, |ui| project_menu(ui, t, is_open, command));
            ui.menu_button(t.language, |ui| {
                for language in Language::ALL {
                    let is_current = language == self.language;
                    if ui.radio(is_current, language.name()).clicked() {
                        if !is_current {
                            *command = Some(Command::Language(language));
                        }
                        ui.close();
                    }
                }
            });
        });
    }

    fn device_column(&mut self, ui: &mut Ui, command: &mut Option<Command>) -> Option<Selection> {
        let t = self.language.texts();
        ui.horizontal(|ui| {
            for (view, icon, name) in [
                (DeviceView::Buildings, Icon::Building, t.buildings),
                (DeviceView::Topology, Icon::Line, t.topology),
            ] {
                if icon_button(ui, icon, name, self.view == view) {
                    self.view = view;
                }
            }
            let name = match self.view {
                DeviceView::Buildings => t.buildings,
                DeviceView::Topology => t.topology,
            };
            ui.strong(name);
        });
        ui.separator();
        let (tree, salt) = match (&mut self.open, self.view) {
            (Some(open), DeviceView::Buildings) => {
                (Some((&mut open.buildings, &open.selection)), "buildings")
            }
            (Some(open), DeviceView::Topology) => {
                (Some((&mut open.topology, &open.selection)), "topology")
            }
            (None, _) => (None, "empty"),
        };
        show_tree(ui, t, tree, salt, command)
    }

    fn group_column(&mut self, ui: &mut Ui, command: &mut Option<Command>) -> Option<Selection> {
        let t = self.language.texts();
        ui.horizontal(|ui| {
            // As high as the column with the buttons.
            ui.set_min_height(BUTTON);
            ui.strong(t.groups);
        });
        ui.separator();
        let open = self.open.as_mut();
        let tree = open.map(|open| (&mut open.groups, &open.selection));
        show_tree(ui, t, tree, "groups", command)
    }

    fn editor(&mut self, ui: &mut Ui, command: &mut Option<Command>) -> Option<Selection> {
        let t = self.language.texts();
        let Some(open) = &self.open else {
            let response = ui.interact(ui.max_rect(), Id::unique("welcome"), Sense::click());
            response.context_menu(|ui| project_menu(ui, t, false, command));
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                if self.busy == Some(Busy::Opening) {
                    ui.spinner();
                    ui.label(t.opening);
                    return;
                }
                ui.label(t.welcome);
                ui.add_space(8.0);
                if ui.button(t.open).clicked() {
                    *command = Some(Command::Open);
                }
            });
            return None;
        };
        let path = open.path.display().to_string();
        self.editor
            .show(ui, t, &open.file, &path, &open.model, &open.selection)
    }

    fn status_bar(&self, ui: &mut Ui) {
        let t = self.language.texts();
        ui.horizontal(|ui| match self.busy {
            Some(Busy::Opening) => {
                ui.spinner();
                ui.label(t.opening);
            }
            Some(Busy::Reading) => {
                ui.spinner();
                ui.label(t.reading);
            }
            _ => {
                ui.label(&self.status);
            }
        });
    }

    fn dialog(&mut self, ctx: &Context) {
        let t = self.language.texts();
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let mut is_confirmed = false;
        let mut is_closed = false;
        // A click next to it would lose what the user has typed.
        let is_password = matches!(dialog, Dialog::Password { .. });
        let response = Modal::new(Id::unique("dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            match dialog {
                Dialog::Message { title, text } => {
                    ui.heading(&*title);
                    ui.add_space(6.0);
                    ui.label(&*text);
                    ui.add_space(10.0);
                    is_closed = ui.button(t.ok).clicked();
                }
                Dialog::Password {
                    path,
                    input,
                    is_wrong,
                } => {
                    ui.heading(t.password_title);
                    ui.add_space(6.0);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    ui.label(format!("{} {name}", t.password_needed));
                    ui.add_space(6.0);
                    let label = ui.label(t.password);
                    let field = TextEdit::singleline(input)
                        .password(true)
                        .desired_width(f32::INFINITY);
                    let field = ui.add(field).labelled_by(label.id);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if !field.has_focus() && ui.memory(|memory| memory.focused().is_none()) {
                        field.request_focus();
                    }
                    if *is_wrong {
                        ui.colored_label(ui.visuals().error_fg_color, t.wrong_password);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let is_filled = !input.is_empty();
                        let ok = ui.add_enabled(is_filled, egui::Button::new(t.ok));
                        is_confirmed = is_filled && (ok.clicked() || enter);
                        is_closed = ui.button(t.cancel).clicked();
                    });
                }
            }
        });
        if is_confirmed {
            if let Some(Dialog::Password { path, input, .. }) = self.dialog.take() {
                self.open_project(ctx, path, Some(input));
            }
        } else if is_closed
            || (response.should_close() && !is_password)
            || ctx.input(|input| input.key_pressed(Key::Escape))
        {
            self.dialog = None;
        }
    }

    fn update_title(&mut self, ctx: &Context) {
        let title = match &self.open {
            Some(open) => format!("{} – KnxCraft", open.file.name()),
            None => "KnxCraft".to_owned(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        while let Ok(done) = self.done.try_recv() {
            self.finish(ctx, done);
        }
        self.update_title(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut command = None;
        for (shortcut, shortcut_command) in [
            // The one with more keys has to come first.
            (SAVE_AS, Command::SaveAs),
            (SAVE, Command::Save),
            (OPEN, Command::Open),
        ] {
            if ctx.input_mut(|input| input.consume_shortcut(&shortcut)) {
                command = Some(shortcut_command);
            }
        }

        let mut selection = None;
        Panel::top("menu").show(ui, |ui| self.menu_bar(ui, &mut command));
        Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        Panel::left("devices")
            .default_size(230.0)
            .size_range(140.0..=500.0)
            .show(ui, |ui| {
                selection = self.device_column(ui, &mut command);
            });
        Panel::left("groups")
            .default_size(250.0)
            .size_range(140.0..=500.0)
            .show(ui, |ui| {
                selection = self.group_column(ui, &mut command).or(selection.take());
            });
        CentralPanel::default_margins().show(ui, |ui| {
            selection = self.editor(ui, &mut command).or(selection.take());
        });
        self.dialog(&ctx);

        if let Some(selection) = selection {
            self.select(selection);
            ctx.request_repaint();
        }
        if let Some(command) = command {
            self.command(command, &ctx, frame);
            ctx.request_repaint();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(LANGUAGE_KEY, self.language.code().to_owned());
    }
}

fn read_project(
    path: &Path,
    password: Option<&str>,
    language: Language,
) -> Result<Box<(ProjectFile, u64, Model)>, Error> {
    let content = fs::read(path).map_err(|error| Error::Io(error.to_string()))?;
    let fingerprint = fingerprint(&content);
    let file = match password {
        Some(password) => ProjectFile::from_bytes_with_password(content, password)?,
        None => ProjectFile::from_bytes(content)?,
    };
    let model = Model::read(&file, language.code())?;
    Ok(Box::new((file, fingerprint, model)))
}

fn project_menu(ui: &mut Ui, t: &Texts, is_open: bool, command: &mut Option<Command>) {
    for (name, shortcut, is_enabled, entry) in [
        (t.open, OPEN, true, Command::Open),
        (t.save, SAVE, is_open, Command::Save),
        (t.save_as, SAVE_AS, is_open, Command::SaveAs),
    ] {
        let button = egui::Button::new(name).shortcut_text(ui.ctx().format_shortcut(&shortcut));
        if ui.add_enabled(is_enabled, button).clicked() {
            *command = Some(entry);
            ui.close();
        }
    }
}

fn show_tree(
    ui: &mut Ui,
    t: &Texts,
    tree: Option<(&mut Tree, &Selection)>,
    salt: &str,
    command: &mut Option<Command>,
) -> Option<Selection> {
    let is_open = tree.is_some();
    let mut nothing = (Tree::default(), Selection::Project);
    let (tree, selection) = match tree {
        Some((tree, selection)) => (tree, selection),
        None => (&mut nothing.0, &nothing.1),
    };
    if is_open && tree.nodes.is_empty() {
        ui.weak(t.nothing_here);
    }
    tree.show(ui, salt, selection, &mut |ui| {
        project_menu(ui, t, is_open, command);
    })
}

const BUTTON: f32 = 24.0;

fn icon_button(ui: &mut Ui, icon: Icon, name: &str, is_selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::Tab, true, is_selected, name)
    });
    let visuals = ui.style().interact_selectable(&response, is_selected);
    ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
    paint_icon(ui.painter(), rect.shrink(5.0), icon, visuals.text_color());
    response.on_hover_text(name).clicked()
}
