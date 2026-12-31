//! The window: menu, the two trees and the editor.
//!
//! Reading a project can take seconds, so it happens in the background. The
//! results come back through a channel.

mod programming;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use eframe::egui;
use egui::{
    CentralPanel, Context, Frame, Id, Key, KeyboardShortcut, Label, Margin, MenuBar, Modal,
    Modifiers, Panel, ScrollArea, Sense, Ui, ViewportCommand, vec2,
};
use knx_project::{
    Error, GroupAddressStyle, Place, PlaceKind, Product, ProductFile, ProjectFile, Side,
    location_types,
};

use crate::comparison::{self, Comparison, Export, password_form};
use crate::connect::{Connection, Finder};
use crate::drag::Drop;
use crate::edit::{Change, Edit, Edited, NewKind, Version, go};
use crate::editor::{Editor, Output, new_entries};
use crate::forms::{Answer, DeviceForm, LocationForm, NewForm, Picker, ProjectForm};
use crate::icons::{Icon, paint_choice, paint_icon};
use crate::model::{Model, Selection, fingerprint};
use crate::monitor::{self, Monitor};
use crate::program::{self, ProgramForm, Progress, Status};
use crate::style;
use crate::texts::{Language, Texts};
use crate::tree::{Actions, Node, Tree};
use programming::{Devices, Running};

pub const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
pub const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
pub const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
pub const SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
pub const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
pub const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
pub const QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
const LANGUAGE_KEY: &str = "language";
const CONNECTION_KEY: &str = "connection";
/// Fingerprints of files that KnxCraft has changed.
const OWN_FILES_KEY: &str = "own_files";
const MAX_OWN_FILES: usize = 100;
/// How many edits can be undone.
const MAX_CHANGES: usize = 200;

/// Which of the two views the left column shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceView {
    Buildings,
    Topology,
}

struct Open {
    file: Arc<ProjectFile>,
    /// `None` for a new project that was never saved.
    path: Option<PathBuf>,
    /// Of the file on disk when it was opened or saved.
    fingerprint: u64,
    /// ETS cannot import this file any more, because KnxCraft has changed it.
    is_own: bool,
    /// Fingerprint of the file from ETS, if it was one when it was opened.
    original: Option<u64>,
    model: Arc<Model>,
    /// As the project was opened, which is what the devices should have.
    original_file: Arc<ProjectFile>,
    original_model: Arc<Model>,
    devices: Devices,
    /// Numbers of the version that is shown and of the one on disk.
    version: u64,
    saved_version: u64,
    last_version: u64,
    /// Edits with the numbers of the versions before and after them.
    undo: Vec<(Change, u64, u64)>,
    redo: Vec<(Change, u64, u64)>,
    buildings: Tree,
    topology: Tree,
    groups: Tree,
    selection: Selection,
}

impl Open {
    fn is_modified(&self) -> bool {
        self.version != self.saved_version || self.devices.is_unsaved()
    }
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
    Edited {
        /// Why links would be deleted.
        reason: &'static str,
        result: Result<Box<Edited>, Error>,
    },
    Moved {
        is_undo: bool,
        result: Result<Box<Version>, Error>,
    },
    ProductsChosen(Option<PathBuf>),
    /// Products for a new device: those of the project, or of a file.
    Products {
        source: Option<(String, Arc<ProductFile>)>,
        result: Result<Vec<Product>, Error>,
    },
}

/// Only one thing can run at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    /// The dialog of the operating system for choosing a file.
    Dialog,
    Opening,
    Reading,
    ReadingProducts,
    Editing,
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
    NewProject(ProjectForm),
    New(NewForm),
    NewLocation(LocationForm),
    NewDevice(Box<DeviceForm>),
    Picker(Picker),
    /// Asks whether the links may be deleted.
    LostLinks {
        edited: Box<Edited>,
        text: &'static str,
    },
    /// Asks what to do with changes before something else happens.
    Unsaved(Command),
    /// Asks whether to replace the file that ETS has exported.
    Original,
    Program(Box<ProgramForm>),
    /// Shows what is going on with the devices.
    Progress,
    Result(Progress),
    /// Asks whether to leave devices that do not work now.
    Interrupted {
        command: Command,
        devices: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    NewProject,
    Open,
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    Language(Language),
    About,
    /// Opens the window with the telegrams on the bus.
    Monitor,
    /// Opens the window with the differences between two projects.
    Comparison,
    /// Something new near the selection.
    New(NewKind, Selection),
    /// A device in a part of a building, by ID, or without a room.
    AddDevice(Option<String>),
    /// A part of a building in another one, by ID, or a building.
    AddLocation(Option<String>),
    /// A group address, or a main or middle group.
    Delete(Selection),
    LinkGroup(String),
    /// Devices, by ID.
    Program(Vec<String>),
}

pub struct App {
    language: Language,
    open: Option<Open>,
    view: DeviceView,
    editor: Editor,
    busy: Option<Busy>,
    dialog: Option<Dialog>,
    dialog_area: egui::Rect,
    /// Edits that wait for the one before them.
    edits: VecDeque<Edit>,
    /// Waits until all edits are made.
    command: Option<Command>,
    /// Follows once the project is saved.
    after_saving: Option<Command>,
    may_quit: bool,
    own_files: Vec<u64>,
    status: String,
    window_title: String,
    done: Receiver<Done>,
    sender: Sender<Done>,
    connection: Connection,
    /// Without it, the user has to type the address of the interface.
    finder: Option<Finder>,
    running: Option<Running>,
    /// What the thread for the bus reports, with the number of its run.
    events: Receiver<(u64, program::Event)>,
    events_sender: Sender<(u64, program::Event)>,
    last_run: u64,
    /// How programming went. Waits until no dialog is open.
    results: Option<Progress>,
    may_leave_interrupted: bool,
    /// Shared with its window, which is drawn on its own.
    monitor: Arc<Mutex<Monitor>>,
    comparison: Arc<Mutex<Comparison>>,
    #[cfg(target_os = "macos")]
    native_menu: Option<crate::mac::NativeMenu>,
}

impl App {
    pub fn new(language: Language) -> Self {
        let (sender, done) = channel();
        let (events_sender, events) = channel();
        Self {
            language,
            open: None,
            view: DeviceView::Buildings,
            editor: Editor::new(),
            busy: None,
            dialog: None,
            dialog_area: egui::Rect::NOTHING,
            edits: VecDeque::new(),
            command: None,
            after_saving: None,
            may_quit: false,
            own_files: Vec::new(),
            status: String::new(),
            window_title: String::new(),
            done,
            sender,
            connection: Connection::restored(""),
            finder: None,
            running: None,
            events,
            events_sender,
            last_run: 0,
            results: None,
            may_leave_interrupted: false,
            monitor: Arc::new(Mutex::new(Monitor::new(language))),
            comparison: Arc::new(Mutex::new(Comparison::new(language))),
            #[cfg(target_os = "macos")]
            native_menu: None,
        }
    }

    /// Sets up what belongs to a real window: colors, fonts, and on macOS the
    /// menu bar.
    pub fn use_window(&mut self, ctx: &Context) {
        style::apply(ctx);
        #[cfg(target_os = "macos")]
        {
            self.native_menu = Some(crate::mac::NativeMenu::new(ctx));
        }
    }

    /// Offers the interfaces that this finds when devices are programmed.
    pub fn find_interfaces_with(&mut self, finder: Finder) {
        self.monitor().find_interfaces_with(Arc::clone(&finder));
        self.finder = Some(finder);
    }

    fn monitor(&self) -> MutexGuard<'_, Monitor> {
        self.monitor.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn comparison(&self) -> MutexGuard<'_, Comparison> {
        let comparison = self.comparison.lock();
        comparison.unwrap_or_else(PoisonError::into_inner)
    }

    /// Chooses a project in the window for comparing.
    pub fn compare_with(&self, ctx: &Context, side: Side, path: PathBuf) {
        self.comparison().read(ctx, side, path, None);
    }

    /// Writes what the window for comparing shows to a file.
    pub fn export_comparison(&self, ctx: &Context, export: Export, path: PathBuf) {
        self.comparison().export(ctx, export, path);
    }

    /// Then the window has neither a menu nor a title bar of its own.
    fn has_native_menu(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.native_menu.is_some();
        #[cfg(not(target_os = "macos"))]
        false
    }

    #[cfg(target_os = "macos")]
    fn native_menu(&mut self, ctx: &Context) -> Option<Command> {
        use crate::mac::{Choice, State};

        let is_elsewhere = crate::mac::focused_window(ctx) != egui::ViewportId::ROOT;
        let is_typing = is_elsewhere || ctx.text_edit_focused();
        let open = self.open.as_ref();
        let state = State {
            language: self.language,
            view: self.view,
            is_open: open.is_some(),
            // Text fields undo what was typed in them.
            can_undo: is_typing || open.is_some_and(|open| !open.undo.is_empty()),
            can_redo: is_typing || open.is_some_and(|open| !open.redo.is_empty()),
            is_choosing_file: self.busy == Some(Busy::Dialog) || self.comparison().is_choosing(),
        };
        let menu = self.native_menu.as_mut()?;
        let mut command = None;
        for choice in menu.choices(ctx) {
            match choice {
                Choice::View(view) => self.view = view,
                Choice::Monitor => command = Some(Command::Monitor),
                Choice::Comparison => command = Some(Command::Comparison),
                Choice::Language(language) if language != self.language => {
                    command = Some(Command::Language(language));
                }
                Choice::Language(_) => {}
            }
        }
        menu.update(state);
        command
    }

    /// Uses the language of the last time, or that of the operating system.
    pub fn restored(storage: Option<&dyn eframe::Storage>) -> Self {
        let language = storage
            .and_then(|storage| storage.get_string(LANGUAGE_KEY))
            .or_else(sys_locale::get_locale)
            .unwrap_or_default();
        let mut app = Self::new(Language::from_code(&language));
        let own = storage.and_then(|storage| storage.get_string(OWN_FILES_KEY));
        let own = own.unwrap_or_default();
        let connection = storage.and_then(|storage| storage.get_string(CONNECTION_KEY));
        let connection = connection.unwrap_or_default();
        app.connection = Connection::restored(&connection);
        app.own_files = own.split(',').filter_map(|n| n.parse().ok()).collect();
        app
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

    /// Whether something is going on in the background or waits for it.
    pub fn is_busy(&self) -> bool {
        let is_checking = matches!(&self.dialog, Some(Dialog::Program(form)) if form.is_checking());
        self.busy.is_some() || !self.edits.is_empty() || self.running.is_some() || is_checking
    }

    /// Opens a project. The one that is open now stays until this has worked.
    /// Its changes that are not saved are lost then.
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

    /// Makes an edit in the background, after those that are waiting.
    fn edit(&mut self, ctx: &Context, edit: Edit) {
        self.edits.push_back(edit);
        self.next_edit(ctx);
    }

    fn next_edit(&mut self, ctx: &Context) {
        let is_asking = matches!(self.dialog, Some(Dialog::LostLinks { .. }));
        if self.busy.is_some() || is_asking {
            return;
        }
        let (Some(open), Some(edit)) = (&self.open, self.edits.pop_front()) else {
            self.edits.clear();
            self.editor.fields.settle();
            return;
        };
        self.status.clear();
        let (file, model) = (Arc::clone(&open.file), Arc::clone(&open.model));
        let language = self.language.code();
        let t = self.language.texts();
        let reason = match edit {
            Edit::SetParameter { .. } => t.lose_by_setting,
            _ => t.lose_by_delete,
        };
        self.run(ctx, Busy::Editing, move || Done::Edited {
            reason,
            result: edit.apply(&file, &model, language).map(Box::new),
        });
    }

    fn edit_is_done(&mut self, reason: &'static str, result: Result<Box<Edited>, Error>) {
        let t = self.language.texts();
        match result {
            Ok(edited) if !edited.lost_links.is_empty() => {
                self.dialog = Some(Dialog::LostLinks {
                    edited,
                    text: reason,
                });
            }
            Ok(edited) => {
                if matches!(
                    self.dialog,
                    Some(Dialog::New(_) | Dialog::NewLocation(_) | Dialog::NewDevice(_))
                ) {
                    self.dialog = None;
                }
                self.accept(*edited);
            }
            Err(error) => {
                self.edits.clear();
                self.command = None;
                self.editor.fields.settle();
                let error = t.error(&error, self.style());
                match &mut self.dialog {
                    Some(Dialog::New(form)) => form.error = Some(error),
                    Some(Dialog::NewLocation(form)) => form.error = Some(error),
                    Some(Dialog::NewDevice(form)) => form.error = Some(error),
                    _ => self.message(t.not_changed, error),
                }
            }
        }
    }

    fn accept(&mut self, edited: Edited) {
        let t = self.language.texts();
        let Some(open) = &mut self.open else { return };
        let before = open.version;
        open.last_version += 1;
        open.version = open.last_version;
        open.undo.push((edited.change, before, open.version));
        if open.undo.len() > MAX_CHANGES {
            open.undo.remove(0);
        }
        open.redo.clear();
        if edited.other_settings > 0 {
            self.status = format!("{} {}", t.others_changed, edited.other_settings);
        }
        self.show_version(edited.version);
        if let Some(selection) = edited.select {
            self.select(selection);
        }
    }

    fn show_version(&mut self, version: Version) {
        let Some(open) = &mut self.open else { return };
        open.file = Arc::new(version.file);
        open.model = Arc::new(version.model);
        if !open.model.contains(&open.selection) {
            open.selection = Selection::Project;
        }
        self.fill_trees();
    }

    /// Undoes the last edit, or makes the last undone one again.
    fn go(&mut self, ctx: &Context, is_undo: bool) {
        let Some(open) = &self.open else { return };
        let changes = if is_undo { &open.undo } else { &open.redo };
        let Some((change, ..)) = changes.last().cloned() else {
            return;
        };
        self.status.clear();
        let (file, model) = (Arc::clone(&open.file), Arc::clone(&open.model));
        let language = self.language.code();
        self.run(ctx, Busy::Editing, move || {
            let step = if is_undo {
                &change.back
            } else {
                &change.forward
            };
            let result = go(&file, &model, step, &change.devices, language);
            Done::Moved {
                is_undo,
                result: result.map(Box::new),
            }
        });
    }

    fn has_gone(&mut self, is_undo: bool, version: Version) {
        let Some(open) = &mut self.open else { return };
        let (from, to) = if is_undo {
            (&mut open.undo, &mut open.redo)
        } else {
            (&mut open.redo, &mut open.undo)
        };
        if let Some((change, before, after)) = from.pop() {
            open.version = if is_undo { before } else { after };
            to.push((change, before, after));
        }
        self.show_version(version);
    }

    fn style(&self) -> Option<GroupAddressStyle> {
        self.open.as_ref().map(|open| open.model.style)
    }

    fn message(&mut self, title: &str, text: String) {
        self.dialog = Some(Dialog::Message {
            title: title.to_owned(),
            text,
        });
    }

    /// Takes over what the user is typing, and then carries out the command.
    fn command(&mut self, ctx: &Context, command: Command) {
        if self.dialog.is_some() || self.command.is_some() {
            return;
        }
        for edit in self.editor.fields.leave_all() {
            self.edit(ctx, edit);
        }
        self.command = Some(command);
    }

    fn place_name(&self, place: Option<&Place>) -> String {
        match place {
            Some(place) if place.name.is_empty() => self.language.texts().place(&place.kind),
            Some(place) => place.name.clone(),
            None => String::new(),
        }
    }

    /// Shows the dialog for a new device. The products follow.
    fn ask_for_device(&mut self, ctx: &Context, place: Option<String>) {
        let Some(open) = &self.open else { return };
        let name = self.place_name(place.as_ref().and_then(|id| open.model.place(id)));
        let address = open.file.free_address(place.as_deref());
        let form = DeviceForm::new(place, name, address.unwrap_or_default());
        self.dialog = Some(Dialog::NewDevice(Box::new(form)));
        let (file, language) = (Arc::clone(&open.file), self.language.code());
        self.run(ctx, Busy::ReadingProducts, move || Done::Products {
            source: None,
            result: file.products(language),
        });
    }

    /// Offers the products of a file for the new device.
    pub fn load_products(&mut self, ctx: &Context, path: PathBuf) {
        let language = self.language.code();
        self.run(ctx, Busy::ReadingProducts, move || {
            let name = path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            match ProductFile::open(&path) {
                Ok(file) => Done::Products {
                    result: file.products(language),
                    source: Some((name, Arc::new(file))),
                },
                Err(error) => Done::Products {
                    source: None,
                    result: Err(error),
                },
            }
        });
    }

    fn choose_products(&mut self, ctx: &Context, frame: &eframe::Frame) {
        // macOS needs the dialog to be created in the main thread.
        let choice = rfd::AsyncFileDialog::new()
            .set_parent(frame)
            .add_filter(self.language.texts().product_file, &["knxprod"])
            .pick_file();
        self.run(ctx, Busy::Dialog, move || {
            let file = pollster::block_on(choice);
            Done::ProductsChosen(file.map(|file| file.path().to_owned()))
        });
    }

    fn is_idle(&self) -> bool {
        self.busy.is_none() && self.edits.is_empty() && self.dialog.is_none()
    }

    fn carry_out(&mut self, ctx: &Context, frame: &eframe::Frame, command: Command) {
        let t = self.language.texts();
        let is_modified = self.open.as_ref().is_some_and(Open::is_modified);
        if matches!(command, Command::NewProject | Command::Open | Command::Quit)
            && self.is_kept_open(&command)
        {
            return;
        }
        match command {
            Command::NewProject | Command::Open | Command::Quit if is_modified => {
                self.dialog = Some(Dialog::Unsaved(command));
            }
            Command::NewProject | Command::Open | Command::Quit => {
                self.leave_project(ctx, frame, &command);
            }
            Command::Language(language) => self.change_language(ctx, language),
            // On macOS, the menu bar shows the panel of the system instead.
            Command::About => {
                let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
                self.message(t.about, version);
            }
            Command::Monitor => self.open_monitor(ctx),
            Command::Comparison => self.open_comparison(ctx),
            Command::Undo => self.go(ctx, true),
            Command::Redo => self.go(ctx, false),
            Command::Save => self.save(),
            Command::SaveAs => {
                let Some(open) = &self.open else { return };
                let name = match &open.path {
                    None => {
                        let is_allowed = |c: char| !c.is_control() && !r#"/\:*?"<>|"#.contains(c);
                        let name = open.file.name().trim();
                        let name = name.chars().map(|c| if is_allowed(c) { c } else { '-' });
                        format!("{}.knxproj", name.collect::<String>())
                    }
                    Some(path) if open.is_own || !open.is_modified() => {
                        let name = path.file_name().unwrap_or_default();
                        name.to_string_lossy().into_owned()
                    }
                    Some(path) => {
                        let name = path.file_stem().unwrap_or_default();
                        format!("{} (KnxCraft).knxproj", name.to_string_lossy())
                    }
                };
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_parent(frame)
                    .add_filter(t.ets_project, &["knxproj"])
                    .set_file_name(name);
                if let Some(folder) = open.path.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(folder);
                }
                let choice = dialog.save_file();
                self.run(ctx, Busy::Dialog, move || {
                    let file = pollster::block_on(choice);
                    Done::SaveChosen(file.map(|file| file.path().to_owned()))
                });
            }
            Command::New(kind, near) => {
                if let Some(open) = &self.open {
                    self.dialog = Some(Dialog::New(NewForm::new(kind, &open.model, &near)));
                }
            }
            Command::AddDevice(place) => self.ask_for_device(ctx, place),
            Command::AddLocation(parent) => {
                if let Some(open) = &self.open {
                    let place = parent.and_then(|id| open.model.place(&id));
                    let kind = place.map(|place| (place.id.clone(), space_type(place)));
                    let form = LocationForm::new(kind, self.place_name(place));
                    self.dialog = form.map(Dialog::NewLocation);
                }
            }
            Command::Delete(Selection::Group(id)) => self.edit(ctx, Edit::DeleteGroup(id)),
            Command::Delete(Selection::Range(id)) => self.edit(ctx, Edit::DeleteRange(id)),
            Command::Delete(_) => {}
            Command::Program(ids) => self.ask_for_programming(ctx, &ids),
            Command::LinkGroup(id) => {
                let model = self.open.as_ref().map(|open| &open.model);
                let picker = model.and_then(|model| Picker::objects(model, &id, t));
                self.dialog = picker.map(Dialog::Picker);
            }
        }
    }

    /// Quits, or opens or creates another project. The changes are saved or not wanted.
    fn leave_project(&mut self, ctx: &Context, frame: &eframe::Frame, command: &Command) {
        if *command == Command::Quit {
            self.may_quit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if *command == Command::NewProject {
            self.dialog = Some(Dialog::NewProject(ProjectForm::new()));
            return;
        }
        // macOS needs the dialog to be created in the main thread.
        let choice = rfd::AsyncFileDialog::new()
            .set_parent(frame)
            .add_filter(self.language.texts().ets_project, &["knxproj"])
            .pick_file();
        self.run(ctx, Busy::Dialog, move || {
            let file = pollster::block_on(choice);
            Done::OpenChosen(file.map(|file| file.path().to_owned()))
        });
    }

    /// Saves to the file that was opened, unless another program has changed it.
    fn save(&mut self) {
        let Some(open) = &self.open else { return };
        let Some(path) = open.path.clone() else {
            // Asks for the name.
            self.command = Some(Command::SaveAs);
            return;
        };
        let is_changed = match fs::read(&path) {
            Ok(content) => fingerprint(&content) != open.fingerprint,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return self.not_saved(&Error::Io(error.to_string())),
        };
        if is_changed {
            let t = self.language.texts();
            self.after_saving = None;
            self.message(t.not_saved, t.changed_outside.to_owned());
        } else if open.is_modified() && !open.is_own {
            self.dialog = Some(Dialog::Original);
        } else {
            self.save_as(path);
        }
    }

    pub fn save_as(&mut self, mut path: PathBuf) {
        let Some(open) = &mut self.open else { return };
        if path.extension().is_none() {
            path.set_extension("knxproj");
            // The dialog has asked only about the name without the extension.
            if path.exists() {
                let t = self.language.texts();
                self.after_saving = None;
                self.message(t.not_saved, format!("{} {}", t.file_exists, path.display()));
                return;
            }
        }
        // A protected file is encrypted anew each time, so read it again.
        let result = open.file_to_save().and_then(|file| file.save(&path));
        let result =
            result.and_then(|()| fs::read(&path).map_err(|error| Error::Io(error.to_string())));
        match result {
            Ok(content) => {
                open.fingerprint = fingerprint(&content);
                // Without changes, or after undoing them, the content is still
                // that of ETS. Remembering it would give up the original file.
                let is_original = open.original == Some(open.fingerprint);
                let is_changed =
                    open.original.is_none() || open.version != 0 || open.devices.have_news();
                open.is_own = is_changed && !is_original;
                if open.is_own {
                    self.own_files.push(open.fingerprint);
                    let surplus = self.own_files.len().saturating_sub(MAX_OWN_FILES);
                    self.own_files.drain(..surplus);
                }
                open.saved_version = open.version;
                open.devices.is_saved();
                self.status = format!("{} {}", self.language.texts().saved, path.display());
                open.path = Some(path);
                self.command = self.after_saving.take();
            }
            Err(error) => self.not_saved(&error),
        }
    }

    fn not_saved(&mut self, error: &Error) {
        self.after_saving = None;
        let t = self.language.texts();
        self.message(t.not_saved, t.error(error, self.style()));
    }

    fn finish(&mut self, ctx: &Context, done: Done) {
        self.busy = None;
        match done {
            Done::OpenChosen(Some(path)) => self.open_project(ctx, path, None),
            Done::SaveChosen(Some(path)) => self.save_as(path),
            Done::OpenChosen(None) => {}
            Done::SaveChosen(None) => self.after_saving = None,
            Done::ProductsChosen(Some(path)) => self.load_products(ctx, path),
            Done::ProductsChosen(None) => {}
            Done::Products { source, result } => {
                let t = self.language.texts();
                let result = match result {
                    // A manufacturer without products is no help.
                    Ok(products) if products.is_empty() && source.is_some() => {
                        Err(Error::NotAProductFile)
                    }
                    result => result,
                };
                let result = result.map_err(|error| t.error(&error, None));
                // The user may have closed the dialog.
                if let Some(Dialog::NewDevice(form)) = &mut self.dialog {
                    match result {
                        Ok(products) => form.add_products(source, products),
                        Err(error) => form.error = Some(error),
                    }
                }
            }
            Done::Edited { reason, result } => self.edit_is_done(reason, result),
            Done::Moved { is_undo, result } => match result {
                Ok(version) => self.has_gone(is_undo, *version),
                Err(error) => {
                    let t = self.language.texts();
                    self.message(t.not_changed, t.error(&error, self.style()));
                }
            },
            Done::Opened { path, result } => match result {
                Ok(content) => {
                    let (file, fingerprint, model) = *content;
                    let is_own = self.own_files.contains(&fingerprint);
                    self.show_project(file, model, Some(path), fingerprint, is_own);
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
                        open.model = Arc::new(model);
                    }
                    self.fill_trees();
                }
                Err(error) => self.not_opened(&error),
            },
        }
        // Edits may have come in while something else was going on.
        self.next_edit(ctx);
    }

    fn create_project(&mut self) {
        let Some(Dialog::NewProject(form)) = &mut self.dialog else {
            return;
        };
        let created = ProjectFile::new(form.name.trim(), form.style);
        let created = created.and_then(|file| {
            let model = Model::read(&file, self.language.code())?;
            Ok((file, model))
        });
        match created {
            Ok((file, model)) => {
                self.dialog = None;
                self.status.clear();
                self.show_project(file, model, None, 0, true);
            }
            Err(error) => {
                form.error = Some(self.language.texts().error(&error, None));
            }
        }
    }

    fn show_project(
        &mut self,
        file: ProjectFile,
        model: Model,
        path: Option<PathBuf>,
        fingerprint: u64,
        is_own: bool,
    ) {
        let (file, model) = (Arc::new(file), Arc::new(model));
        self.editor = Editor::new();
        // It belongs to the project before.
        self.command = None;
        self.may_leave_interrupted = false;
        self.open = Some(Open {
            devices: Devices::new(&file),
            original_file: Arc::clone(&file),
            original_model: Arc::clone(&model),
            is_own,
            original: (!is_own).then_some(fingerprint),
            version: 0,
            saved_version: 0,
            last_version: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            file,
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

    fn not_opened(&mut self, error: &Error) {
        let t = self.language.texts();
        self.message(t.not_opened, t.error(error, None));
    }

    fn fill_trees(&mut self) {
        let t = self.language.texts();
        let Some(open) = &mut self.open else { return };
        let model = &open.model;
        open.buildings.nodes = model.place_tree(&model.buildings, t, t.no_location);
        open.topology.nodes = model.place_tree(&model.topology, t, t.no_line);
        open.groups.nodes = model.group_tree();
        open.devices.show(&open.file);
        self.editor.load(&open.file, model, &open.selection, t);
        self.mark_devices();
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
        self.mark_devices();
    }

    fn menu_bar(&mut self, ui: &mut Ui, command: &mut Option<Command>) {
        let t = self.language.texts();
        let is_open = self.open.is_some();
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t.project, |ui| {
                project_menu(ui, t, is_open, command);
                ui.separator();
                menu_entry(ui, t.quit, Some(QUIT), true, Command::Quit, command);
            });
            ui.menu_button(t.edit, |ui| {
                let open = self.open.as_ref();
                let can_undo = open.is_some_and(|open| !open.undo.is_empty());
                let can_redo = open.is_some_and(|open| !open.redo.is_empty());
                menu_entry(ui, t.undo, Some(UNDO), can_undo, Command::Undo, command);
                menu_entry(ui, t.redo, Some(REDO), can_redo, Command::Redo, command);
            });
            ui.menu_button(t.view, |ui| {
                menu_entry(ui, t.monitor, None, true, Command::Monitor, command);
                let compare = Command::Comparison;
                menu_entry(ui, t.compare_projects, None, true, compare, command);
            });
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
            ui.menu_button(t.help, |ui| {
                menu_entry(ui, t.about, None, true, Command::About, command);
            });
        });
    }

    fn device_column(&mut self, ui: &mut Ui, command: &mut Option<Command>) -> Option<Selection> {
        let t = self.language.texts();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(8.0);
            for (view, icon, name) in [
                (DeviceView::Buildings, Icon::Building, t.buildings),
                (DeviceView::Topology, Icon::Line, t.topology),
            ] {
                if icon_button(ui, icon, name, self.view == view) {
                    self.view = view;
                }
            }
            ui.add_space(4.0);
            let name = match self.view {
                DeviceView::Buildings => t.buildings,
                DeviceView::Topology => t.topology,
            };
            ui.label(style::title(ui, name, 13.0));
        });
        ui.add_space(4.0);
        let is_running = self.running.is_some();
        let model = self.open.as_ref().map(|open| Arc::clone(&open.model));
        let buildings = model.filter(|_| self.view == DeviceView::Buildings);
        let (tree, devices, salt) = match (&mut self.open, self.view) {
            (Some(open), DeviceView::Buildings) => {
                let tree = Some((&mut open.buildings, &open.selection));
                (tree, Some(&open.devices), "buildings")
            }
            (Some(open), DeviceView::Topology) => {
                let tree = Some((&mut open.topology, &open.selection));
                (tree, Some(&open.devices), "topology")
            }
            (None, _) => (None, None, "empty"),
        };
        let mut actions = TreeActions {
            t,
            model: None,
            devices,
            buildings: buildings.as_deref(),
            is_running,
            command,
            drop: None,
        };
        show_tree(ui, tree, salt, &mut actions)
    }

    fn group_column(
        &mut self,
        ui: &mut Ui,
        command: &mut Option<Command>,
        drop: &mut Drop,
    ) -> Option<Selection> {
        let t = self.language.texts();
        ui.horizontal(|ui| {
            // As high as the column with the buttons.
            ui.set_min_height(BUTTON);
            ui.add_space(8.0);
            ui.label(style::title(ui, t.groups, 13.0));
        });
        ui.add_space(4.0);
        let is_running = self.running.is_some();
        let model = self.open.as_ref().map(|open| Arc::clone(&open.model));
        let open = self.open.as_mut();
        let tree = open.map(|open| (&mut open.groups, &open.selection));
        let mut actions = TreeActions {
            t,
            model: model.as_deref(),
            devices: None,
            buildings: None,
            is_running,
            command,
            drop: Some(drop),
        };
        show_tree(ui, tree, "groups", &mut actions)
    }

    fn editor(&mut self, ui: &mut Ui, out: &mut Output) {
        let t = self.language.texts();
        let Some(open) = &self.open else {
            let response = ui.interact(ui.max_rect(), Id::unique("welcome"), Sense::click());
            response.context_menu(|ui| project_menu(ui, t, false, &mut out.command));
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                if self.busy == Some(Busy::Opening) {
                    ui.spinner();
                    ui.label(t.opening);
                    return;
                }
                ui.label(t.welcome);
                ui.add_space(8.0);
                if ui.button(t.new_project).clicked() {
                    out.command = Some(Command::NewProject);
                }
                ui.add_space(4.0);
                if ui.button(t.open).clicked() {
                    out.command = Some(Command::Open);
                }
            });
            return;
        };
        let path = open.path.as_ref().map(|path| path.display().to_string());
        let path = path.unwrap_or_else(|| t.never_saved.to_owned());
        // Other work replaces the project or its texts.
        ui.add_enabled_ui(matches!(self.busy, None | Some(Busy::Editing)), |ui| {
            let (model, selection) = (&open.model, &open.selection);
            self.editor
                .show(ui, t, &open.file, &path, model, selection, out);
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let t = self.language.texts();
        let mut wants_details = false;
        ui.horizontal(|ui| match self.busy {
            _ if self.running.is_some() => {
                if let Some(running) = &self.running {
                    wants_details = Self::programming_bar(ui, t, running);
                }
            }
            Some(Busy::Opening) => {
                ui.spinner();
                ui.label(t.opening);
            }
            Some(Busy::Editing) => {
                ui.spinner();
                ui.label(t.editing);
            }
            Some(Busy::Reading | Busy::ReadingProducts) => {
                ui.spinner();
                ui.label(t.reading);
            }
            _ => {
                ui.label(&self.status);
            }
        });
        if wants_details {
            self.dialog = Some(Dialog::Progress);
        }
    }

    fn dialog(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let t = self.language.texts();
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let mut is_confirmed = false;
        let mut is_refused = false;
        let mut answer = None;
        let mut is_closed = false;
        let mut program_answer = None;
        let group_style = self.open.as_ref().map(|open| open.model.style);
        let is_wide = matches!(
            dialog,
            Dialog::Program(_) | Dialog::Progress | Dialog::Result(_)
        );
        // A click next to it would lose what the user has typed.
        let keeps_input = !matches!(dialog, Dialog::Message { .. } | Dialog::Picker(_));
        let frame_style = Frame::popup(&ctx.global_style())
            .corner_radius(10.0)
            .inner_margin(20.0);
        let is_busy = self.busy.is_some();
        let modal = Modal::new(Id::unique("dialog"))
            .frame(frame_style)
            .backdrop_color(egui::Color32::from_black_alpha(70));
        let response = modal.show(ctx, |ui| {
            let widest = ctx.content_rect().width() - 80.0;
            ui.set_width(if is_wide { widest.min(780.0) } else { 380.0 });
            match dialog {
                Dialog::Message { title, text } => {
                    ui.heading(&*title);
                    ui.add_space(6.0);
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        ui.label(&*text);
                    });
                    ui.add_space(10.0);
                    is_closed = ui.add(style::main_button(ui, t.ok)).clicked();
                }
                Dialog::NewProject(form) => match form.show(ui, t) {
                    Some(true) => is_confirmed = true,
                    Some(false) => is_closed = true,
                    None => {}
                },
                Dialog::New(form) => answer = form.show(ui, t),
                Dialog::NewLocation(form) => answer = form.show(ui, t),
                Dialog::NewDevice(form) => {
                    ui.set_width(560.0);
                    answer = form.show(ui, t, is_busy);
                }
                Dialog::Picker(picker) => answer = picker.show(ui, t),
                Dialog::Program(form) => program_answer = form.show(ui, t, group_style),
                Dialog::Progress => {
                    let running = self.running.as_ref();
                    is_closed = running.is_none_or(|r| Self::show_progress(ui, t, r));
                }
                Dialog::Result(progress) => {
                    match Self::show_results(ui, t, progress, group_style) {
                        Some(true) => is_confirmed = true,
                        Some(false) => is_closed = true,
                        None => {}
                    }
                }
                Dialog::Interrupted { devices, .. } => {
                    ui.heading(t.leave_interrupted);
                    ui.add_space(6.0);
                    ui.label(t.leave_interrupted_text);
                    ui.add_space(4.0);
                    for device in &*devices {
                        ui.label(format!("• {device}"));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        is_closed = ui.button(t.cancel).clicked();
                        is_confirmed = ui.button(t.leave_anyway).clicked();
                    });
                }
                Dialog::LostLinks { edited, text } => {
                    ui.heading(t.lose_links);
                    ui.add_space(6.0);
                    ui.label(*text);
                    ui.add_space(4.0);
                    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for link in &edited.lost_links {
                            ui.label(format!("• {link}"));
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        is_confirmed = ui.add(style::main_button(ui, t.delete)).clicked();
                        is_closed = ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Unsaved(_) => {
                    ui.heading(t.unsaved);
                    ui.add_space(6.0);
                    ui.label(t.unsaved_text);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        is_confirmed = ui.add(style::main_button(ui, t.save)).clicked();
                        is_refused = ui.button(t.do_not_save).clicked();
                        is_closed = ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Original => {
                    ui.heading(t.original);
                    ui.add_space(6.0);
                    ui.label(t.original_text);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        is_confirmed = ui.add(style::main_button(ui, t.save_as)).clicked();
                        is_refused = ui.button(t.replace).clicked();
                        is_closed = ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Password {
                    path,
                    input,
                    is_wrong,
                } => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let answer = password_form(ui, t, &name, input, *is_wrong);
                    is_confirmed = answer == Some(true);
                    is_closed = answer == Some(false);
                }
            }
        });
        // The dialog is centered with the size of the last frame.
        if self.dialog_area != response.response.rect {
            self.dialog_area = response.response.rect;
            ctx.request_repaint();
        }
        let is_closed = is_closed
            || matches!(answer, Some(Answer::Cancel))
            // `should_close` takes the key away, so look for it first.
            || ctx.input(|input| input.key_pressed(Key::Escape))
            || (response.should_close() && !keeps_input);
        if is_closed || is_confirmed || is_refused || program_answer.is_some() {
            // What follows was not drawn yet.
            ctx.request_repaint();
        }
        if matches!(self.dialog, Some(Dialog::Program(_))) {
            let answer = program_answer.or(is_closed.then_some(program::Answer::Close));
            if let Some(answer) = answer {
                self.answer_program(ctx, answer);
            }
        } else if let Some(Answer::OpenProducts) = answer {
            self.choose_products(ctx, frame);
        } else if let Some(Answer::Run(edit)) = answer {
            if matches!(self.dialog, Some(Dialog::Picker(_))) {
                self.dialog = None;
            }
            // The form stays open until the edit has worked.
            if self.busy.is_none() {
                self.edit(ctx, edit);
            }
        } else if is_confirmed && matches!(self.dialog, Some(Dialog::NewProject(_))) {
            self.create_project();
        } else if is_confirmed || is_refused {
            match self.dialog.take() {
                Some(Dialog::Password { path, input, .. }) => {
                    self.open_project(ctx, path, Some(input));
                }
                Some(Dialog::LostLinks { edited, .. }) => {
                    self.accept(*edited);
                    self.next_edit(ctx);
                }
                Some(Dialog::Unsaved(command)) if is_confirmed => {
                    self.after_saving = Some(command);
                    self.save();
                }
                Some(Dialog::Unsaved(command)) => self.leave_project(ctx, frame, &command),
                Some(Dialog::Result(_)) => self.save(),
                Some(Dialog::Interrupted { command, .. }) => {
                    self.may_leave_interrupted = true;
                    self.command = Some(command);
                }
                Some(Dialog::Original) if is_confirmed => self.command = Some(Command::SaveAs),
                Some(Dialog::Original) => {
                    if let Some(path) = self.open.as_ref().and_then(|open| open.path.clone()) {
                        self.save_as(path);
                    }
                }
                _ => {}
            }
        } else if is_closed {
            match self.dialog.take() {
                Some(Dialog::LostLinks { .. }) => {
                    self.command = None;
                    self.next_edit(ctx);
                }
                Some(Dialog::Original) => self.after_saving = None,
                _ => {}
            }
        }
    }

    fn open_monitor(&self, ctx: &Context) {
        self.monitor().is_open = true;
        ctx.send_viewport_cmd_to(monitor::window_id(), ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// The window with the telegrams, as long as it is open.
    fn show_monitor(&mut self, ctx: &Context) {
        let monitor = Arc::clone(&self.monitor);
        let mut monitor = monitor.lock().unwrap_or_else(PoisonError::into_inner);
        monitor.share_connection(&mut self.connection);
        let project = self.open.as_ref();
        let project = project.map(|open| (Arc::clone(&open.file), Arc::clone(&open.model)));
        let is_open = monitor.update(self.language, project);
        drop(monitor);
        if is_open {
            monitor::show(ctx, &self.monitor, self.language.texts());
        }
    }

    fn open_comparison(&self, ctx: &Context) {
        self.comparison().is_open = true;
        ctx.send_viewport_cmd_to(comparison::window_id(), ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// The window with the differences, as long as it is open.
    fn show_comparison(&self, ctx: &Context) {
        let open = self.open.as_ref();
        let open = open.map(|open| (&open.file, &open.model.devices[..], open.path.as_deref()));
        let is_open = self.comparison().update(ctx, self.language, open);
        if is_open {
            comparison::show(ctx, &self.comparison, self.language.texts());
        }
    }

    /// Keeps the window open as long as there is something to save.
    fn check_quit(&mut self, ctx: &Context) {
        if !ctx.input(|input| input.viewport().close_requested()) || self.may_quit {
            return;
        }
        let is_modified = self.open.as_ref().is_some_and(Open::is_modified);
        let is_editing = self.busy == Some(Busy::Editing) || !self.edits.is_empty();
        if is_modified
            || is_editing
            || self.has_work_with_devices()
            || self.editor.fields.has_input()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.command(ctx, Command::Quit);
        }
    }

    fn update_title(&mut self, ctx: &Context) {
        let title = match &self.open {
            Some(open) => {
                let mark = if open.is_modified() { "* " } else { "" };
                format!("{mark}{} – KnxCraft", open.file.name())
            }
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
        self.handle_events();
        self.check_quit(ctx);
        self.update_title(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(target_os = "macos")]
        let mut command = self.native_menu(&ctx);
        #[cfg(not(target_os = "macos"))]
        let mut command = None;
        for (shortcut, shortcut_command) in [
            // The one with more keys has to come first.
            (SAVE_AS, Command::SaveAs),
            (SAVE, Command::Save),
            (NEW, Command::NewProject),
            (OPEN, Command::Open),
            (QUIT, Command::Quit),
            (REDO, Command::Redo),
            (UNDO, Command::Undo),
        ] {
            // Text fields undo what was typed in them.
            let is_typing = matches!(shortcut_command, Command::Undo | Command::Redo);
            if is_typing && ctx.text_edit_focused() {
                continue;
            }
            if ctx.input_mut(|input| input.consume_shortcut(&shortcut)) {
                command = Some(shortcut_command);
            }
        }

        let mut selection = None;
        let mut out = Output::default();
        let mut drop = Drop::default();
        let has_bar = self.has_native_menu();
        let content = ui.visuals().panel_fill;
        let sidebar = Frame::new().fill(style::sidebar(ui.visuals()));
        let bar = Frame::new()
            .fill(content)
            .inner_margin(Margin::symmetric(8, 3));
        if !has_bar {
            Panel::top("menu")
                .frame(sidebar.inner_margin(Margin::symmetric(8, 3)))
                .show(ui, |ui| self.menu_bar(ui, &mut command));
        }
        Panel::left("devices")
            .default_size(250.0)
            .size_range(160.0..=500.0)
            .frame(sidebar)
            .show(ui, |ui| {
                if has_bar {
                    // The buttons of the window are here.
                    title_bar(ui, None);
                } else {
                    ui.add_space(6.0);
                }
                selection = self.device_column(ui, &mut command);
            });
        if has_bar {
            Panel::top("title")
                .frame(Frame::new().fill(content))
                .show(ui, |ui| title_bar(ui, Some(&self.window_title)));
        }
        Panel::bottom("status")
            .frame(bar)
            .show(ui, |ui| self.status_bar(ui));
        Panel::left("groups")
            .default_size(270.0)
            .size_range(160.0..=500.0)
            .frame(Frame::new().fill(content))
            .show(ui, |ui| {
                ui.add_space(6.0);
                let chosen = self.group_column(ui, &mut command, &mut drop);
                selection = chosen.or(selection.take());
            });
        let margin = Margin::symmetric(16, 12);
        CentralPanel::no_frame()
            .frame(Frame::new().fill(content).inner_margin(margin))
            .show(ui, |ui| {
                self.editor(ui, &mut out);
            });
        self.dialog(&ctx, frame);
        drop.show(&ctx);
        out.edits.extend(drop.edit);
        style::mark_focus(&ctx);

        out.edits.extend(self.editor.fields.leave_hidden(&ctx));
        for edit in out.edits {
            self.edit(&ctx, edit);
        }
        if let Some(selection) = out.selection.or(selection) {
            self.select(selection);
            ctx.request_repaint();
        }
        let command = command.or(out.command);
        if command == Some(Command::Monitor) {
            // Has nothing to do with what else is going on.
            self.open_monitor(&ctx);
        } else if command == Some(Command::Comparison) {
            self.open_comparison(&ctx);
        } else if let Some(command) = command {
            self.command(&ctx, command);
        }
        if self.dialog.is_none()
            && let Some(results) = self.results.take()
        {
            self.dialog = Some(Dialog::Result(results));
            ctx.request_repaint();
        }
        if self.is_idle()
            && let Some(command) = self.command.take()
        {
            self.carry_out(&ctx, frame, command);
            ctx.request_repaint();
        }
        self.show_monitor(&ctx);
        self.show_comparison(&ctx);
    }

    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut egui::RawInput) {
        if let Some(menu) = &mut self.native_menu {
            input.events.extend(menu.take_keys(input.viewport_id));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(CONNECTION_KEY, self.connection.stored());
        storage.set_string(LANGUAGE_KEY, self.language.code().to_owned());
        let own: Vec<_> = self.own_files.iter().map(u64::to_string).collect();
        storage.set_string(OWN_FILES_KEY, own.join(","));
    }
}

impl std::ops::Drop for App {
    /// The interface gets its tunnel back before the program ends.
    fn drop(&mut self) {
        self.monitor().end();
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

fn menu_entry(
    ui: &mut Ui,
    name: &str,
    shortcut: Option<KeyboardShortcut>,
    is_enabled: bool,
    entry: Command,
    command: &mut Option<Command>,
) {
    let mut button = egui::Button::new(name);
    if let Some(shortcut) = shortcut {
        button = button.shortcut_text(ui.ctx().format_shortcut(&shortcut));
    }
    if ui.add_enabled(is_enabled, button).clicked() {
        *command = Some(entry);
        ui.close();
    }
}

fn project_menu(ui: &mut Ui, t: &Texts, is_open: bool, command: &mut Option<Command>) {
    menu_entry(
        ui,
        t.new_project,
        Some(NEW),
        true,
        Command::NewProject,
        command,
    );
    menu_entry(ui, t.open, Some(OPEN), true, Command::Open, command);
    menu_entry(ui, t.save, Some(SAVE), is_open, Command::Save, command);
    menu_entry(
        ui,
        t.save_as,
        Some(SAVE_AS),
        is_open,
        Command::SaveAs,
        command,
    );
}

struct TreeActions<'a> {
    t: &'static Texts,
    /// Only if the context menu can change the group addresses.
    model: Option<&'a Model>,
    /// To find those that are new.
    devices: Option<&'a Devices>,
    /// Only if locations and devices can be added.
    buildings: Option<&'a Model>,
    is_running: bool,
    command: &'a mut Option<Command>,
    drop: Option<&'a mut Drop>,
}

impl TreeActions<'_> {
    /// What the user can do with the group addresses: name, command, and whether
    /// it is possible now.
    fn group_entries(&self, target: Option<&Selection>) -> Vec<(String, Command, bool)> {
        let (t, Some(model)) = (self.t, self.model) else {
            return Vec::new();
        };
        let (new, can_delete) = match target {
            Some(Selection::Range(id)) => {
                let Some((range, level)) = model.range(id) else {
                    return Vec::new();
                };
                let is_empty = range.ranges.is_empty() && range.groups.is_empty();
                (new_entries(t, model.style, level), is_empty)
            }
            Some(Selection::Group(_)) => (vec![(NewKind::Group, t.new_group)], true),
            None if model.style != GroupAddressStyle::Free => {
                (vec![(NewKind::MainGroup, t.new_main_group)], false)
            }
            _ => return Vec::new(),
        };
        let near = target.cloned().unwrap_or(Selection::Project);
        let new = new.into_iter().map(|(kind, name)| {
            let command = Command::New(kind, near.clone());
            (format!("{name}…"), command, true)
        });
        let mut entries: Vec<_> = new.collect();
        if target.is_some() {
            entries.push((t.delete.to_owned(), Command::Delete(near), can_delete));
        }
        entries
    }

    /// Adds a location or a device to a room, or to the project itself.
    fn building_entries(&self, node: Option<&Node>) -> Vec<(String, Command)> {
        let Some(model) = self.buildings else {
            return Vec::new();
        };
        let place = match node.map(|node| &node.target) {
            None => None,
            Some(Some(Selection::Place(id))) => model.place(id),
            Some(_) => return Vec::new(),
        };
        let id = place.map(|place| place.id.clone());
        let mut entries = Vec::new();
        if !location_types(place.map(space_type)).is_empty() {
            let command = Command::AddLocation(id.clone());
            entries.push((format!("{}…", self.t.new_location), command));
        }
        entries.push((format!("{}…", self.t.new_device), Command::AddDevice(id)));
        entries
    }

    /// Programs the device of a row, or all devices below it that need it.
    fn program_entry(&self, node: Option<&Node>) -> Option<(String, Command, bool)> {
        let (t, node) = (self.t, node?);
        // A new device needs no change to be programmed.
        let new = match (&node.target, self.devices) {
            (Some(Selection::Device(id)), Some(devices)) if devices.is_new(id) => Some(id),
            _ => None,
        };
        let is_device = matches!(node.target, Some(Selection::Device(_)));
        let Some(status) = node.status else {
            let command = Command::Program(vec![new?.clone()]);
            return Some((t.program.to_owned(), command, !self.is_running));
        };
        let name = if is_device { t.program } else { t.program_all };
        let is_waiting = matches!(status, Status::Queued | Status::Programming);
        let ids = node.marked_devices().into_iter().map(str::to_owned);
        let command = Command::Program(ids.collect());
        Some((name.to_owned(), command, !self.is_running && !is_waiting))
    }
}

/// The type of a part of a building. Empty for a part of the topology.
fn space_type(place: &Place) -> &str {
    match &place.kind {
        PlaceKind::Space(kind) => kind,
        PlaceKind::Area | PlaceKind::Line => "",
    }
}

impl Actions for TreeActions<'_> {
    fn has_menu(&self, node: Option<&Node>) -> bool {
        let target = node.and_then(|node| node.target.as_ref());
        self.program_entry(node).is_some()
            || !self.building_entries(node).is_empty()
            || !self.group_entries(target).is_empty()
    }

    fn show_menu(&mut self, ui: &mut Ui, node: Option<&Node>) {
        let target = node.and_then(|node| node.target.as_ref());
        let (program, groups) = (self.program_entry(node), self.group_entries(target));
        let building = self.building_entries(node);
        let has_both = program.is_some() && (!building.is_empty() || !groups.is_empty());
        if let Some((name, entry, is_enabled)) = program {
            menu_entry(ui, &name, None, is_enabled, entry, self.command);
        }
        if has_both {
            ui.separator();
        }
        for (name, entry) in building {
            menu_entry(ui, &name, None, true, entry, self.command);
        }
        for (name, entry, is_enabled) in groups {
            menu_entry(ui, &name, None, is_enabled, entry, self.command);
        }
    }

    fn can_drop(&mut self, row: &egui::Response, node: &Node) -> bool {
        match (&mut self.drop, self.model) {
            (Some(drop), Some(model)) => drop.check(self.t, model, row, node),
            _ => false,
        }
    }
}

fn show_tree(
    ui: &mut Ui,
    tree: Option<(&mut Tree, &Selection)>,
    salt: &str,
    actions: &mut TreeActions,
) -> Option<Selection> {
    let t = actions.t;
    let Some((tree, selection)) = tree else {
        // An empty column would shrink.
        ui.take_available_space();
        return None;
    };
    if tree.nodes.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.weak(t.nothing_here);
        });
    }
    tree.show(ui, t, salt, selection, actions)
}

/// Replaces the title bar of macOS, so that the content reaches up to the edge
/// of the window like in the Finder. It moves the window.
fn title_bar(ui: &mut Ui, title: Option<&str>) {
    let size = vec2(ui.available_width(), TITLE_BAR);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if response.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        let is_maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
        let command = ViewportCommand::Maximized(!is_maximized);
        ui.ctx().send_viewport_cmd(command);
    }
    if let Some(title) = title {
        let title = Label::new(style::title(ui, title, 14.0))
            .truncate()
            .selectable(false);
        let area = rect.shrink2(vec2(14.0, 0.0));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(layout), |ui| {
            ui.add(title);
        });
    }
}

const TITLE_BAR: f32 = 40.0;
const BUTTON: f32 = 26.0;

fn icon_button(ui: &mut Ui, icon: Icon, name: &str, is_selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::Tab, true, is_selected, name)
    });
    let visuals = ui.visuals();
    if is_selected {
        let fill = visuals.widgets.inactive.bg_fill;
        paint_choice(ui.painter(), rect, fill, visuals.widgets.inactive.bg_stroke);
    } else if response.hovered() {
        let fill = style::inactive_selection(visuals);
        paint_choice(ui.painter(), rect, fill, egui::Stroke::NONE);
    }
    paint_icon(ui, rect.shrink(5.0), icon, None);
    response.on_hover_text(name).clicked()
}
