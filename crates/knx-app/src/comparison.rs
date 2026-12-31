//! The window that shows how two projects differ.
//!
//! Like the monitor, it has its own frames. Reading and comparing projects can
//! take seconds, so it happens in the background.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use eframe::egui;
use egui::collapsing_header::paint_default_icon;
use egui::{
    Align, Button, CentralPanel, Color32, Context, Frame, Id, Key, Label, Layout, Margin, Modal,
    Panel, RichText, Sense, TextEdit, Ui, ViewportBuilder, ViewportId, vec2,
};
use egui_extras::{Column, TableBuilder};
use knx_project::{Device, Error, ProjectDifference, ProjectFile, Side, differences};
use knx_report::{Entry, Kind, State, Tables, comparison_html, tables, today};

use crate::icons::{Icon, icon_atom};
use crate::style;
use crate::texts::{Language, Texts};

pub fn window_id() -> ViewportId {
    ViewportId::from_hash_of("comparison")
}

/// What can be written to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    /// The differences as an HTML page.
    Report,
    /// The groups that are new or changed in this project, for ETS.
    Groups(Side),
}

/// A project to compare.
#[derive(Clone)]
pub struct Source {
    pub file: Arc<ProjectFile>,
    pub devices: Vec<Arc<Device>>,
    /// Of the texts of the devices.
    pub language: Language,
    /// `None` for a new project that was never saved.
    pub path: Option<PathBuf>,
}

/// File, devices and path of the project in the main window.
type OpenProject<'a> = (&'a Arc<ProjectFile>, &'a [Arc<Device>], Option<&'a Path>);

/// The projects and the language that a result belongs to.
#[derive(Clone)]
struct Basis {
    files: [Arc<ProjectFile>; 2],
    language: Language,
}

impl Basis {
    fn is(&self, other: &Self) -> bool {
        let mut files = self.files.iter().zip(&other.files);
        self.language == other.language && files.all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

struct Compared {
    difference: ProjectDifference,
    tables: Tables,
}

/// What a thread in the background has finished.
enum Done {
    Chosen(Side, Option<PathBuf>),
    Read {
        side: Side,
        path: PathBuf,
        result: Result<Source, Error>,
    },
    Compared(Basis, Result<Compared, Error>),
    /// `None` if the user has not chosen a file.
    Saved(Option<Result<PathBuf, String>>),
}

enum Dialog {
    Password {
        side: Side,
        path: PathBuf,
        input: String,
        is_wrong: bool,
    },
    Message {
        title: &'static str,
        text: String,
    },
}

/// A line of the table. The numbers are positions in the lists.
#[derive(Debug, Clone, Copy)]
enum Line {
    Heading {
        is_groups: bool,
    },
    Nothing,
    Entry {
        is_groups: bool,
        entry: usize,
    },
    Note {
        is_groups: bool,
        entry: usize,
    },
    Row {
        is_groups: bool,
        entry: usize,
        row: usize,
    },
}

pub struct Comparison {
    pub is_open: bool,
    language: Language,
    /// The project of the main window, with its latest changes.
    open: Option<Source>,
    chosen: [Option<Source>; 2],
    /// The project that is being read.
    reading: Option<Side>,
    /// The dialog of the operating system for choosing a file is open.
    is_choosing: bool,
    is_comparing: bool,
    result: Option<(Basis, Result<Compared, Error>)>,
    lines: Vec<Line>,
    /// Titles of those that do not show their differences.
    closed: BTreeSet<(bool, String)>,
    dialog: Option<Dialog>,
    status: String,
    done: Receiver<Done>,
    sender: Sender<Done>,
}

impl Comparison {
    pub fn new(language: Language) -> Self {
        let (sender, done) = channel();
        Self {
            is_open: false,
            language,
            open: None,
            chosen: [None, None],
            reading: None,
            is_choosing: false,
            is_comparing: false,
            result: None,
            lines: Vec::new(),
            closed: BTreeSet::new(),
            dialog: None,
            status: String::new(),
            done,
            sender,
        }
    }

    /// The menu of macOS has to know this.
    #[cfg(target_os = "macos")]
    pub fn is_choosing(&self) -> bool {
        self.is_choosing
    }

    /// Takes over the project and the language of the main window. Returns
    /// whether the window is open.
    pub fn update(&mut self, ctx: &Context, language: Language, open: Option<OpenProject>) -> bool {
        if !self.is_open {
            // Large projects do not have to stay in memory for this.
            self.open = None;
            return false;
        }
        let is_same = match (&self.open, &open) {
            (Some(old), Some((file, _, path))) => {
                Arc::ptr_eq(&old.file, file) && old.path.as_deref() == *path
            }
            (None, None) => true,
            _ => false,
        };
        if is_same && self.language == language {
            return true;
        }
        self.language = language;
        self.open = open.map(|(file, devices, path)| Source {
            file: Arc::clone(file),
            devices: devices.to_vec(),
            language,
            path: path.map(Path::to_owned),
        });
        self.status.clear();
        ctx.request_repaint_of(window(ctx));
        true
    }

    /// The first project is the open one, unless the user has chosen another.
    fn source(&self, side: Side) -> Option<&Source> {
        match side {
            Side::First => self.chosen[0].as_ref().or(self.open.as_ref()),
            Side::Second => self.chosen[1].as_ref(),
        }
    }

    fn run(&self, ctx: &Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            // Fails only if the program ends.
            let _ = sender.send(job());
            ctx.request_repaint_of(window(&ctx));
        });
    }

    pub fn read(&mut self, ctx: &Context, side: Side, path: PathBuf, password: Option<String>) {
        self.reading = Some(side);
        self.status.clear();
        let language = self.language;
        self.run(ctx, move || {
            let result = read_source(&path, password.as_deref(), language);
            Done::Read { side, path, result }
        });
    }

    /// Compares again if a project or the language has changed.
    fn compare(&mut self, ctx: &Context) {
        if self.is_comparing {
            return;
        }
        let sources = self.source(Side::First).zip(self.source(Side::Second));
        let Some((first, second)) = sources else {
            self.result = None;
            return;
        };
        let language = self.language;
        let basis = Basis {
            files: [Arc::clone(&first.file), Arc::clone(&second.file)],
            language,
        };
        if self.result.as_ref().is_some_and(|(old, _)| old.is(&basis)) {
            return;
        }
        let sources = [first.clone(), second.clone()];
        self.is_comparing = true;
        self.run(ctx, move || {
            let result = compare(&sources, language);
            Done::Compared(basis, result)
        });
    }

    /// The result, unless it belongs to projects that were shown before.
    fn result(&self) -> Option<(&Basis, &Compared)> {
        let (basis, result) = self.result.as_ref()?;
        Some((basis, result.as_ref().ok()?))
    }

    fn finish(&mut self, ctx: &Context, done: Done) {
        let t = self.language.texts();
        match done {
            Done::Chosen(side, path) => {
                self.is_choosing = false;
                ctx.request_repaint_of(ViewportId::ROOT);
                if let Some(path) = path {
                    self.read(ctx, side, path, None);
                }
            }
            Done::Read { side, path, result } => {
                self.reading = None;
                match result {
                    Ok(source) => {
                        self.chosen[side as usize] = Some(source);
                        self.forget();
                    }
                    Err(error @ (Error::PasswordProtected | Error::WrongPassword)) => {
                        self.dialog = Some(Dialog::Password {
                            side,
                            path,
                            input: String::new(),
                            is_wrong: error == Error::WrongPassword,
                        });
                    }
                    Err(error) => {
                        self.dialog = Some(Dialog::Message {
                            title: t.not_opened,
                            text: t.error(&error, None),
                        });
                    }
                }
            }
            Done::Compared(basis, result) => {
                self.is_comparing = false;
                self.result = Some((basis, result));
                self.fill_lines();
            }
            Done::Saved(result) => {
                self.is_choosing = false;
                ctx.request_repaint_of(ViewportId::ROOT);
                match result {
                    Some(Ok(path)) => self.status = format!("{} {}", t.saved, path.display()),
                    Some(Err(text)) => {
                        self.dialog = Some(Dialog::Message {
                            title: t.not_exported,
                            text,
                        });
                    }
                    None => {}
                }
            }
        }
    }

    /// The result belongs to another project now.
    fn forget(&mut self) {
        self.result = None;
        self.closed.clear();
        self.lines.clear();
    }

    fn fill_lines(&mut self) {
        let mut lines = Vec::new();
        if let Some((_, compared)) = self.result() {
            let tables = [&compared.tables.devices, &compared.tables.groups];
            for (is_groups, entries) in [false, true].into_iter().zip(tables) {
                lines.push(Line::Heading { is_groups });
                if entries.is_empty() {
                    lines.push(Line::Nothing);
                }
                for (entry, content) in entries.iter().enumerate() {
                    lines.push(Line::Entry { is_groups, entry });
                    if self.closed.contains(&(is_groups, content.title.clone())) {
                        continue;
                    }
                    if content.note.is_some() {
                        lines.push(Line::Note { is_groups, entry });
                    }
                    lines.extend((0..content.rows.len()).map(|row| Line::Row {
                        is_groups,
                        entry,
                        row,
                    }));
                }
            }
        }
        self.lines = lines;
    }

    fn choose(&mut self, ctx: &Context, side: Side) {
        // macOS needs the dialog to be created in the main thread.
        let choice = rfd::AsyncFileDialog::new()
            .add_filter(self.language.texts().ets_project, &["knxproj"])
            .pick_file();
        self.is_choosing = true;
        ctx.request_repaint_of(ViewportId::ROOT);
        self.run(ctx, move || {
            let file = pollster::block_on(choice);
            Done::Chosen(side, file.map(|file| file.path().to_owned()))
        });
    }

    /// Asks for the file. It gets what the window shows now.
    fn ask_for_export(&mut self, ctx: &Context, export: Export) {
        let Some((basis, content)) = self.content(export) else {
            return;
        };
        let t = self.language.texts();
        let (kind, extension, name) = match export {
            Export::Report => (t.html_page, "html", t.comparison),
            Export::Groups(_) => (t.ets_groups, "xml", t.groups),
        };
        let file = match export {
            Export::Groups(Side::Second) => &basis.files[1],
            _ => &basis.files[0],
        };
        let is_allowed = |c: char| !c.is_control() && !r#"/\:*?"<>|"#.contains(c);
        let project = file.name().trim().chars();
        let project: String = project
            .map(|c| if is_allowed(c) { c } else { '-' })
            .collect();
        let choice = rfd::AsyncFileDialog::new()
            .add_filter(kind, &[extension])
            .set_file_name(format!("{project} – {name}.{extension}"))
            .save_file();
        self.is_choosing = true;
        self.status.clear();
        ctx.request_repaint_of(ViewportId::ROOT);
        self.run(ctx, move || {
            let file = pollster::block_on(choice);
            let path = file.map(|file| file.path().to_owned());
            Done::Saved(path.map(|path| write(path, extension, content, t)))
        });
    }

    /// Writes to a file without asking.
    pub fn export(&mut self, ctx: &Context, export: Export, path: PathBuf) {
        let Some((_, content)) = self.content(export) else {
            return;
        };
        let t = self.language.texts();
        let extension = match export {
            Export::Report => "html",
            Export::Groups(_) => "xml",
        };
        let result = write(path, extension, content, t);
        self.finish(ctx, Done::Saved(Some(result)));
    }

    fn content(&self, export: Export) -> Option<(Basis, Result<String, String>)> {
        let (basis, compared) = self.result()?;
        let [first, second] = &basis.files;
        let content = match export {
            Export::Report => {
                let names = [Side::First, Side::Second].map(|side| {
                    let path = self.source(side).and_then(|source| source.path.as_ref());
                    let name = path.and_then(|path| path.file_name()).unwrap_or_default();
                    name.to_string_lossy().into_owned()
                });
                let projects = [(&**first, &*names[0]), (&**second, &*names[1])];
                let language = report_language(basis.language);
                let difference = &compared.difference;
                Ok(comparison_html(difference, projects, language, &today()))
            }
            Export::Groups(side) => {
                let file = match side {
                    Side::First => first,
                    Side::Second => second,
                };
                let content = compared.difference.to_ets_import(file, side);
                content.map_err(|error| self.language.texts().error(&error, None))
            }
        };
        Some((basis.clone(), content))
    }

    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        while let Ok(done) = self.done.try_recv() {
            self.finish(&ctx, done);
        }
        self.compare(&ctx);
        let t = self.language.texts();
        let bar = Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(Margin::symmetric(10, 6));
        Panel::top("comparison projects")
            .frame(bar)
            .show(ui, |ui| self.projects(ui, t));
        Panel::top("comparison tools")
            .frame(bar)
            .show(ui, |ui| self.tools(ui, t));
        Panel::bottom("comparison status")
            .frame(bar)
            .show(ui, |ui| self.status(ui, t));
        CentralPanel::no_frame()
            .frame(bar)
            .show(ui, |ui| self.content_area(ui, t));
        self.dialog(&ctx, t);
        style::mark_focus(&ctx);
    }

    /// The two projects, with buttons to choose them.
    fn projects(&mut self, ui: &mut Ui, t: &'static Texts) {
        let mut chosen = None;
        let mut wants_open = false;
        let is_free = self.reading.is_none() && !self.is_choosing;
        ui.vertical(|ui| {
            for (side, number) in [(Side::First, 1), (Side::Second, 2)] {
                ui.horizontal(|ui| {
                    ui.label(style::title(ui, &format!("{} {number}", t.project), 13.0));
                    let source = self.source(side);
                    let name = match source {
                        None => t.choose_project,
                        Some(_) => t.choose_other_project,
                    };
                    let button = match source {
                        None => style::main_button(ui, name),
                        Some(_) => Button::new(name),
                    };
                    let button = button.min_size(vec2(150.0, 0.0));
                    if ui.add_enabled(is_free, button).clicked() {
                        chosen = Some(side);
                    }
                    if self.reading == Some(side) {
                        ui.spinner();
                        ui.label(t.reading);
                        return;
                    }
                    let Some(source) = source else {
                        ui.weak(t.not_chosen);
                        return;
                    };
                    ui.strong(source.file.name());
                    let is_open_project = side == Side::First && self.chosen[0].is_none();
                    if is_open_project {
                        ui.weak(t.open_project);
                    } else if side == Side::First && self.open.is_some() {
                        let button = Button::new(t.use_open_project);
                        wants_open = ui.add_enabled(is_free, button).clicked();
                    }
                    if let Some(path) = &source.path {
                        let path = path.display().to_string();
                        ui.add(Label::new(RichText::new(&path).weak()).truncate())
                            .on_hover_text(path);
                    }
                });
            }
        });
        if wants_open {
            self.chosen[0] = None;
            self.forget();
            ui.ctx().request_repaint();
        }
        if let Some(side) = chosen {
            self.choose(&ui.ctx().clone(), side);
        }
    }

    fn tools(&mut self, ui: &mut Ui, t: &'static Texts) {
        let count = |side| {
            let compared = self.result().map(|(_, compared)| compared);
            compared.map_or(0, |c| c.difference.groups_to_import(side).count())
        };
        let counts = [count(Side::First), count(Side::Second)];
        let has_result = self.result().is_some() && !self.is_choosing;
        let mut export = None;
        ui.horizontal(|ui| {
            let report = Button::new(format!("{}…", t.save_report));
            if ui.add_enabled(has_result, report).clicked() {
                export = Some(Export::Report);
            }
            let can_export = has_result && counts != [0, 0];
            ui.add_enabled_ui(can_export, |ui| {
                ui.menu_button(t.export_groups, |ui| {
                    // Usually the second project is the newer one.
                    for (side, number) in [(Side::Second, 2), (Side::First, 1)] {
                        let count = counts[side as usize];
                        let name = format!("{} {number} ({count})…", t.new_groups_of);
                        let button = ui.add_enabled(count > 0, Button::new(name));
                        if button.on_hover_text(t.export_groups_note).clicked() {
                            export = Some(Export::Groups(side));
                            ui.close();
                        }
                    }
                });
            });
            ui.separator();
            let has_lines = !self.lines.is_empty();
            if ui
                .add_enabled(has_lines, Button::new(t.expand_all))
                .clicked()
            {
                self.closed.clear();
                self.fill_lines();
            }
            if ui
                .add_enabled(has_lines, Button::new(t.collapse_all))
                .clicked()
            {
                self.closed = self.titles();
                self.fill_lines();
            }
        });
        if let Some(export) = export {
            self.ask_for_export(&ui.ctx().clone(), export);
        }
    }

    fn titles(&self) -> BTreeSet<(bool, String)> {
        let Some((_, compared)) = self.result() else {
            return BTreeSet::new();
        };
        let title = |is_groups| move |entry: &Entry| (is_groups, entry.title.clone());
        let devices = compared.tables.devices.iter().map(title(false));
        let groups = compared.tables.groups.iter().map(title(true));
        devices.chain(groups).collect()
    }

    fn status(&self, ui: &mut Ui, t: &Texts) {
        ui.horizontal(|ui| {
            if self.is_comparing {
                ui.spinner();
                ui.label(t.comparing);
            } else {
                // Also keeps the height if there is nothing to say.
                ui.add(Label::new(&self.status).truncate());
            }
        });
    }

    fn content_area(&mut self, ui: &mut Ui, t: &Texts) {
        match &self.result {
            Some((_, Err(error))) => {
                let text = format!("{}: {}", t.not_compared, t.error(error, None));
                ui.colored_label(ui.visuals().error_fg_color, text);
            }
            Some((_, Ok(compared))) => {
                let toggled = table(ui, t, &self.lines, &compared.tables);
                if let Some(key) = toggled {
                    if !self.closed.remove(&key) {
                        self.closed.insert(key);
                    }
                    self.fill_lines();
                    ui.ctx().request_repaint();
                }
            }
            None if !self.is_comparing => {
                ui.weak(t.choose_both);
            }
            None => {}
        }
        ui.take_available_space();
    }

    fn dialog(&mut self, ctx: &Context, t: &Texts) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let (mut is_confirmed, mut is_closed) = (false, false);
        let frame = Frame::popup(&ctx.global_style())
            .corner_radius(10.0)
            .inner_margin(20.0);
        let modal = Modal::new(Id::unique("comparison dialog"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(70));
        modal.show(ctx, |ui| {
            ui.set_width(380.0);
            match dialog {
                Dialog::Message { title, text } => {
                    ui.heading(*title);
                    ui.add_space(6.0);
                    ui.label(&*text);
                    ui.add_space(10.0);
                    is_closed = ui.add(style::main_button(ui, t.ok)).clicked();
                }
                Dialog::Password {
                    path,
                    input,
                    is_wrong,
                    ..
                } => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let answer = password_form(ui, t, &name, input, *is_wrong);
                    is_confirmed = answer == Some(true);
                    is_closed = answer == Some(false);
                }
            }
        });
        is_closed |= ctx.input(|input| input.key_pressed(Key::Escape));
        if !is_closed && !is_confirmed {
            return;
        }
        ctx.request_repaint();
        let dialog = self.dialog.take();
        if let Some(Dialog::Password {
            side, path, input, ..
        }) = dialog.filter(|_| is_confirmed)
        {
            self.read(ctx, side, path, Some(input));
        }
    }
}

/// Asks for the password of a project. Returns whether the user has confirmed or
/// cancelled it.
pub fn password_form(
    ui: &mut Ui,
    t: &Texts,
    name: &str,
    input: &mut String,
    is_wrong: bool,
) -> Option<bool> {
    ui.heading(t.password_title);
    ui.add_space(6.0);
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
    if is_wrong {
        ui.colored_label(ui.visuals().error_fg_color, t.wrong_password);
    }
    ui.add_space(10.0);
    let mut answer = None;
    ui.horizontal(|ui| {
        let is_filled = !input.is_empty();
        let ok = ui.add_enabled(is_filled, style::main_button(ui, t.ok));
        if is_filled && (ok.clicked() || enter) {
            answer = Some(true);
        }
        if ui.button(t.cancel).clicked() {
            answer = Some(false);
        }
    });
    answer
}

/// Returns the entry that the user wants to open or close.
fn table(ui: &mut Ui, t: &Texts, lines: &[Line], tables: &Tables) -> Option<(bool, String)> {
    let entries = |is_groups| match is_groups {
        true => &tables.groups,
        false => &tables.devices,
    };
    let mut toggled = None;
    let height = ui.spacing().interact_size.y;
    TableBuilder::new(ui)
        .id_salt("comparison table")
        .striped(true)
        .resizable(true)
        .auto_shrink(false)
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::initial(460.0).at_least(160.0).clip(true))
        .column(Column::initial(330.0).at_least(80.0).clip(true))
        .column(Column::remainder().at_least(80.0).clip(true))
        .header(height + 4.0, |mut header| {
            let project = |number| format!("{} {number}", t.project);
            for name in [t.difference.to_owned(), project(1), project(2)] {
                header.col(|ui| {
                    ui.strong(name);
                });
            }
        })
        .body(|body| {
            body.rows(height, lines.len(), |mut table_row| {
                let line = lines[table_row.index()];
                match line {
                    Line::Heading { is_groups } => {
                        let name = if is_groups { t.groups_short } else { t.devices };
                        let name = format!("{name} ({})", entries(is_groups).len());
                        table_row.col(|ui| {
                            ui.label(style::title(ui, &name, 14.0));
                        });
                        table_row.col(|_| {});
                        table_row.col(|_| {});
                    }
                    Line::Nothing => {
                        table_row.col(|ui| {
                            ui.add_space(ui.spacing().indent);
                            ui.weak(t.no_differences);
                        });
                        table_row.col(|_| {});
                        table_row.col(|_| {});
                    }
                    Line::Entry { is_groups, entry } => {
                        let next = lines.get(table_row.index() + 1);
                        let is_open = matches!(next, Some(Line::Note { .. } | Line::Row { .. }));
                        let entry = &entries(is_groups)[entry];
                        table_row.col(|ui| {
                            if entry_title(ui, entry, is_open) {
                                toggled = Some((is_groups, entry.title.clone()));
                            }
                        });
                        let states = match entry.state {
                            State::Changed => [t.changed, t.changed],
                            State::OnlyFirst => [t.exists, t.missing],
                            State::OnlySecond => [t.missing, t.exists],
                        };
                        for state in states {
                            table_row.col(|ui| {
                                if state == t.missing {
                                    ui.colored_label(ui.visuals().warn_fg_color, state);
                                } else {
                                    ui.weak(state);
                                }
                            });
                        }
                    }
                    Line::Note { is_groups, entry } => {
                        let note = entries(is_groups)[entry].note.unwrap_or_default();
                        table_row.col(|ui| {
                            ui.add_space(ui.spacing().indent * 2.0);
                            let text = RichText::new(note).color(ui.visuals().warn_fg_color);
                            ui.add(Label::new(text).truncate());
                        });
                        table_row.col(|_| {});
                        table_row.col(|_| {});
                    }
                    Line::Row {
                        is_groups,
                        entry,
                        row,
                    } => {
                        let row = &entries(is_groups)[entry].rows[row];
                        table_row.col(|ui| {
                            ui.add_space(ui.spacing().indent * 2.0);
                            ui.add(Label::new(&row.name).truncate());
                        });
                        for value in [&row.first, &row.second] {
                            table_row.col(|ui| match value.as_deref() {
                                None => {
                                    ui.weak("–");
                                }
                                Some("") => {
                                    ui.weak(t.empty);
                                }
                                Some(text) => {
                                    let is_long = text.contains('\n');
                                    let line = text.lines().collect::<Vec<_>>().join(", ");
                                    // A text that is cut off appears by itself.
                                    let label = ui.add(Label::new(line).truncate());
                                    if is_long {
                                        label.on_hover_text(text);
                                    }
                                }
                            });
                        }
                    }
                }
            });
        });
    toggled
}

/// Returns whether the user has clicked it.
fn entry_title(ui: &mut Ui, entry: &Entry, is_open: bool) -> bool {
    let size = vec2(ui.spacing().indent, ui.spacing().interact_size.y);
    let (rect, arrow) = ui.allocate_exact_size(size, Sense::click());
    if !entry.rows.is_empty() || entry.note.is_some() {
        let mut icon = arrow.clone();
        icon.rect = rect.shrink2(vec2(3.0, 5.0));
        paint_default_icon(ui, if is_open { 1.0 } else { 0.0 }, &icon);
    }
    let icon = match entry.kind {
        Kind::Device => Icon::Device,
        Kind::Range => Icon::Folder,
        Kind::Group => Icon::Group,
    };
    let title = RichText::new(&entry.title).strong();
    let button = Button::new((icon_atom(icon), title))
        .frame(false)
        .truncate();
    ui.add(button).clicked() || arrow.clicked()
}

/// Shows the window until the user closes it. The chosen projects stay until the
/// program ends.
pub fn show(ctx: &Context, comparison: &Arc<Mutex<Comparison>>, t: &Texts) {
    let builder = ViewportBuilder::default()
        .with_title(format!("{} – KnxCraft", t.comparison))
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([640.0, 320.0]);
    let comparison = Arc::clone(comparison);
    ctx.show_viewport_deferred(window_id(), builder, move |ui, _| {
        let mut comparison = comparison.lock().unwrap_or_else(PoisonError::into_inner);
        comparison.show(ui);
        let is_own_window = ui.ctx().viewport_id() == window_id();
        if is_own_window && ui.input(|input| input.viewport().close_requested()) {
            comparison.is_open = false;
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    });
}

/// Where the content is drawn: some systems have only one window.
fn window(ctx: &Context) -> ViewportId {
    if ctx.embed_viewports() {
        ViewportId::ROOT
    } else {
        window_id()
    }
}

fn read_source(path: &Path, password: Option<&str>, language: Language) -> Result<Source, Error> {
    let file = match password {
        Some(password) => ProjectFile::open_with_password(path, password)?,
        None => ProjectFile::open(path)?,
    };
    let devices = file.devices(language.code())?;
    Ok(Source {
        devices: devices.into_iter().map(Arc::new).collect(),
        file: Arc::new(file),
        language,
        path: Some(path.to_owned()),
    })
}

fn compare(sources: &[Source; 2], language: Language) -> Result<Compared, Error> {
    let devices = |source: &Source| {
        if source.language == language {
            return Ok(source.devices.clone());
        }
        let devices = source.file.devices(language.code())?;
        Ok(devices.into_iter().map(Arc::new).collect::<Vec<_>>())
    };
    let [first, second] = sources;
    let (first_devices, second_devices) = (devices(first)?, devices(second)?);
    let difference = differences(
        (&first.file, &first_devices),
        (&second.file, &second_devices),
    )?;
    let styles = [first, second].map(|source| source.file.groups().style());
    Ok(Compared {
        tables: tables(&difference, styles, report_language(language)),
        difference,
    })
}

fn report_language(language: Language) -> knx_report::Language {
    match language {
        Language::German => knx_report::Language::German,
        Language::English => knx_report::Language::English,
    }
}

fn write(
    mut path: PathBuf,
    extension: &str,
    content: Result<String, String>,
    t: &Texts,
) -> Result<PathBuf, String> {
    let content = content?;
    if path.extension().is_none() {
        path.set_extension(extension);
        // The dialog has asked only about the name without the extension.
        if path.exists() {
            return Err(format!("{} {}", t.export_exists, path.display()));
        }
    }
    fs::write(&path, content).map_err(|error| t.error(&Error::Io(error.to_string()), None))?;
    Ok(path)
}
