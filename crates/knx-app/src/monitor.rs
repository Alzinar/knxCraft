//! The window with the telegrams on the bus.
//!
//! It has its own frames, so that the project does not have to be drawn again
//! for every telegram, and so that it works while the main window is hidden.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use egui::collapsing_header::CollapsingState;
use egui::{
    Align, Button, CentralPanel, Checkbox, CollapsingHeader, Context, Frame, Id, Label, Layout,
    Margin, Modal, Panel, RichText, ScrollArea, Sense, TextEdit, Ui, ViewportBuilder, ViewportId,
};
use egui_extras::{Column as Width, TableBuilder};
use knx_ip::Interface;
use knx_monitor::{Column, Filter, MAX_TELEGRAMS, Names, Recorder, Row, State, Telegram};
use knx_project::{Device, GroupRange, Place, ProjectFile};

use crate::connect::{Choice, ConnectForm, Connection, Finder};
use crate::icons::{Action, Icon, action_atom, icon_atom};
use crate::model::{Model, join, place_label};
use crate::program::{Problem, show_details, show_steps, step_lines};
use crate::style;
use crate::texts::{Language, Texts};

/// Widths of the columns at the start.
const WIDTHS: [f32; 6] = [170.0, 90.0, 175.0, 90.0, 175.0, 80.0];
/// The value gets the rest of the window, at least this.
const VALUE_WIDTH: f32 = 120.0;

pub fn window_id() -> ViewportId {
    ViewportId::from_hash_of("monitor")
}

type Project = (Arc<ProjectFile>, Arc<Model>);

pub struct Monitor {
    pub is_open: bool,
    connection: Connection,
    /// The user has chosen another one, and the main window does not know yet.
    has_new_connection: bool,
    /// The interface that is or was in use, in words.
    interface_name: String,
    language: Language,
    project: Option<Project>,
    finder: Option<Finder>,
    /// Asks for the interface.
    form: Option<ConnectForm>,
    recorder: Option<Recorder>,
    /// In use, or to be used again after a pause.
    interface: Option<Interface>,
    /// The interface gets its tunnel back during a pause, so that it is free for
    /// something else.
    is_paused: bool,
    connections_lost: usize,
    telegrams: Vec<Telegram>,
    /// The telegrams in words.
    rows: Vec<Row>,
    /// Positions of those that the filter lets through.
    visible: Vec<usize>,
    names: Names,
    filter: Filter,
    /// The filter that `visible` belongs to.
    used_filter: Filter,
    groups: Vec<Entry<u16>>,
    places: Vec<Entry<String>>,
}

impl Monitor {
    pub fn new(language: Language) -> Self {
        Self {
            is_open: false,
            connection: Connection::restored(""),
            has_new_connection: false,
            interface_name: String::new(),
            language,
            project: None,
            finder: None,
            form: None,
            recorder: None,
            interface: None,
            is_paused: false,
            connections_lost: 0,
            telegrams: Vec::new(),
            rows: Vec::new(),
            visible: Vec::new(),
            names: Names::default(),
            filter: Filter::default(),
            used_filter: Filter::default(),
            groups: Vec::new(),
            places: Vec::new(),
        }
    }

    pub fn find_interfaces_with(&mut self, finder: Finder) {
        self.finder = Some(finder);
    }

    /// Closes the connection and waits for that.
    pub fn end(&mut self) {
        self.recorder = None;
    }

    /// Programming and the monitor offer the interface that was used last by
    /// either of them.
    pub fn share_connection(&mut self, connection: &mut Connection) {
        if std::mem::take(&mut self.has_new_connection) {
            connection.clone_from(&self.connection);
        } else if self.connection != *connection {
            self.connection.clone_from(connection);
        }
    }

    /// Takes over the project and the language of the main window. Returns
    /// whether the window is open.
    pub fn update(&mut self, language: Language, project: Option<Project>) -> bool {
        if !self.is_open {
            return false;
        }
        let is_same = match (&self.project, &project) {
            (Some((_, old)), Some((_, new))) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if is_same && self.language == language {
            return true;
        }
        self.language = language;
        self.project = project;
        let t = language.texts();
        (self.names, self.groups, self.places) = match &self.project {
            Some((_, model)) => {
                let devices = model.devices.iter().map(|device| -> &Device { device });
                let names = Names::new(model.style, &model.ranges, &model.buildings, devices);
                let groups = model.ranges.iter().map(|r| group_entry(model, r, 0));
                let places = model.buildings.iter().map(|p| place_entry(p, t));
                (names, groups.collect(), places.collect())
            }
            None => (Names::default(), Vec::new(), Vec::new()),
        };
        // What is not there any more could not be turned off.
        let is_there = |raw: &u16| self.groups.iter().any(|entry| entry.items.contains(raw));
        self.filter.groups.retain(is_there);
        let is_there = |id: &String| self.places.iter().any(|entry| entry.items.contains(id));
        self.filter.places.retain(is_there);
        let language = self.words();
        let rows = self.telegrams.iter().map(|t| self.names.row(t, language));
        self.rows = rows.collect();
        self.choose_visible();
        true
    }

    fn words(&self) -> knx_monitor::Language {
        knx_monitor::Language::from_code(self.language.code())
    }

    fn choose_visible(&mut self) {
        self.used_filter = self.filter.clone();
        let matcher = self.filter.matcher(&self.names);
        let all = self.telegrams.iter().zip(&self.rows).enumerate();
        let visible = all.filter(|(_, (telegram, row))| matcher.accepts(telegram, row));
        self.visible = visible.map(|(index, _)| index).collect();
    }

    /// Takes over the telegrams that have arrived.
    fn receive(&mut self) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let new = recorder.take();
        if new.is_empty() {
            return;
        }
        let (language, matcher) = (self.words(), self.filter.matcher(&self.names));
        for telegram in new {
            let row = self.names.row(&telegram, language);
            if matcher.accepts(&telegram, &row) {
                self.visible.push(self.rows.len());
            }
            self.telegrams.push(telegram);
            self.rows.push(row);
        }
        if self.telegrams.len() > MAX_TELEGRAMS {
            // Many at once, because this takes a while.
            let surplus = self.telegrams.len() - MAX_TELEGRAMS * 9 / 10;
            self.telegrams.drain(..surplus);
            self.rows.drain(..surplus);
            self.choose_visible();
        }
    }

    /// Shows the reason if the recording could not begin.
    fn check_end(&mut self, ctx: &Context) {
        let state = self.recorder.as_ref().map(Recorder::state);
        match state {
            Some(State::Ended(reason)) => {
                // What has arrived in the last moment
                self.receive();
                let recorder = self.recorder.take();
                self.connections_lost += recorder.map_or(0, |r| r.connections_lost());
                // After a pause or a cancellation, nobody waits for it any more.
                let is_wanted = self.interface.is_some() && !self.is_paused;
                if let Some(error) = reason.filter(|_| is_wanted) {
                    self.interface = None;
                    let problem = Problem::Monitor(error);
                    match &mut self.form {
                        Some(form) => form.ask_again(problem),
                        None => self.ask_for_interface(ctx, Some(problem)),
                    }
                }
            }
            Some(State::Connected | State::Reconnecting(_)) => self.form = None,
            Some(State::Connecting) | None => {}
        }
    }

    /// As before programming: searches every time, and asks only if there is a choice.
    fn ask_for_interface(&mut self, ctx: &Context, problem: Option<Problem>) {
        let project = self.project.as_ref();
        let project = project.map(|(file, model)| (&**file, &**model));
        let mut form = ConnectForm::new(self.connection.clone(), project);
        if let Some(finder) = &self.finder {
            form.search(ctx, Arc::clone(finder));
        }
        if let Some(problem) = problem {
            form.ask_again(problem);
        }
        self.form = Some(form);
    }

    /// Connects to the interface from the dialog, which stays until that is done.
    fn start(&mut self, ctx: &Context) {
        let Some(form) = &mut self.form else { return };
        let file = self.project.as_ref().map(|(file, _)| &**file);
        let interface = match form.connection.interface(file) {
            Ok(interface) => interface,
            Err(problem) => return form.ask_again(problem),
        };
        self.connection = form.connection.clone();
        self.interface_name = form.interface_name();
        self.has_new_connection = true;
        self.connections_lost = 0;
        self.interface = Some(interface);
        ctx.request_repaint_of(ViewportId::ROOT);
        self.record(ctx);
    }

    fn record(&mut self, ctx: &Context) {
        let Some(interface) = self.interface.clone() else {
            return;
        };
        self.is_paused = false;
        let window = if ctx.embed_viewports() {
            ViewportId::ROOT
        } else {
            window_id()
        };
        let ctx = ctx.clone();
        let notify = move || ctx.request_repaint_of(window);
        self.recorder = Some(Recorder::start(interface, notify));
    }

    /// Ends the recording. The next one starts with the choice of an interface.
    fn stop(&mut self) {
        if let Some(recorder) = &self.recorder {
            recorder.stop();
        }
        self.form = None;
        self.interface = None;
        self.is_paused = false;
    }

    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = self.language.texts();
        self.receive();
        self.check_end(&ctx);
        let content = ui.visuals().panel_fill;
        let bar = Frame::new()
            .fill(content)
            .inner_margin(Margin::symmetric(10, 6));
        let sidebar = Frame::new()
            .fill(style::sidebar(ui.visuals()))
            .inner_margin(Margin::symmetric(8, 6));
        Panel::top("monitor tools")
            .frame(bar)
            .show(ui, |ui| self.tools(ui, t));
        Panel::bottom("monitor status")
            .frame(bar)
            .show(ui, |ui| self.status(ui, t));
        Panel::left("monitor filter")
            .default_size(240.0)
            .size_range(140.0..=500.0)
            .frame(sidebar)
            .show(ui, |ui| self.filters(ui, t));
        CentralPanel::no_frame()
            .frame(bar)
            .show(ui, |ui| self.table(ui, t));
        self.dialog(&ctx, t);
        if self.filter != self.used_filter {
            self.choose_visible();
            ctx.request_repaint();
        }
        style::mark_focus(&ctx);
    }

    fn tools(&mut self, ui: &mut Ui, t: &Texts) {
        ui.horizontal(|ui| {
            // A pause has to close the connection first.
            let is_free = self.recorder.is_none();
            if self.is_paused {
                let resume = Button::new((action_atom(Action::Start, None), t.resume));
                if ui.add_enabled(is_free, resume).clicked() {
                    self.record(&ui.ctx().clone());
                }
            } else if self.interface.is_some() {
                let pause = ui.button((action_atom(Action::Pause, None), t.pause));
                if pause.clicked()
                    && let Some(recorder) = &self.recorder
                {
                    recorder.stop();
                    self.is_paused = true;
                }
            } else {
                let start = style::main_action(ui, Action::Start, t.start_recording);
                if ui.add_enabled(is_free, start).clicked() {
                    self.ask_for_interface(&ui.ctx().clone(), None);
                }
            }
            let has_telegrams = !self.telegrams.is_empty();
            let clear = (action_atom(Action::Clear, None), t.clear);
            let clear = ui.add_enabled(has_telegrams, Button::new(clear));
            if clear.on_hover_text(t.clear_note).clicked() {
                self.telegrams.clear();
                self.rows.clear();
                self.visible.clear();
            }
            if !self.interface_name.is_empty() {
                ui.separator();
                ui.label(format!("{} {}", t.interface_used, self.interface_name));
            }
            if !self.filter.is_empty() {
                ui.separator();
                if ui
                    .button((action_atom(Action::ResetFilter, None), t.reset_filter))
                    .clicked()
                {
                    self.filter = Filter::default();
                }
            }
        });
    }

    fn status(&self, ui: &mut Ui, t: &Texts) {
        ui.horizontal(|ui| {
            let warning = ui.visuals().warn_fg_color;
            let state = self.recorder.as_ref().map(Recorder::state);
            match &state {
                _ if self.is_paused => {
                    ui.colored_label(warning, t.paused);
                }
                None | Some(State::Ended(_)) => {
                    ui.weak(t.not_recording);
                }
                Some(State::Connecting) => {
                    ui.spinner();
                    ui.label(t.connecting);
                }
                Some(State::Connected) => {
                    ui.label(t.recording);
                }
                Some(State::Reconnecting(error)) => {
                    ui.spinner();
                    let text = format!("{} {}", t.reconnecting, t.bus_error(error));
                    ui.colored_label(warning, text);
                }
            }
            let lost = self.recorder.as_ref().map_or(0, Recorder::connections_lost);
            let lost = self.connections_lost + lost;
            if lost > 0 {
                ui.colored_label(warning, format!("{} {lost}", t.connections_lost));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (visible, all) = (self.visible.len(), self.rows.len());
                ui.label(if visible == all {
                    format!("{all} {}", t.telegrams)
                } else {
                    format!("{visible} / {all} {}", t.telegrams)
                });
            });
        });
    }

    /// The groups and locations that can be chosen.
    fn filters(&mut self, ui: &mut Ui, t: &Texts) {
        ui.label(style::title(ui, t.filter, 13.0));
        ui.add_space(4.0);
        if self.project.is_none() {
            ui.weak(t.monitor_project);
            ui.take_available_space();
            return;
        }
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            CollapsingHeader::new((icon_atom(Icon::Group), t.groups))
                .id_salt("groups")
                .default_open(true)
                .show(ui, |ui| {
                    for entry in &self.groups {
                        entry.show(ui, &mut self.filter.groups);
                    }
                });
            CollapsingHeader::new((icon_atom(Icon::Building), t.places))
                .id_salt("places")
                .default_open(true)
                .show(ui, |ui| {
                    for entry in &self.places {
                        entry.show(ui, &mut self.filter.places);
                    }
                })
                .header_response
                .on_hover_text(t.places_note);
        });
    }

    fn table(&mut self, ui: &mut Ui, t: &Texts) {
        let line = ui.spacing().interact_size.y;
        let names = [
            t.time,
            t.destination,
            t.destination_name,
            t.source,
            t.source_name,
            t.service,
            t.telegram_value,
        ];
        let mut wanted = None;
        let area = ScrollArea::horizontal().id_salt("telegrams");
        area.auto_shrink(false).show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .id_salt("telegrams table")
                .striped(true)
                .resizable(true)
                .auto_shrink(false)
                // New telegrams stay in view, unless the user has scrolled up.
                .stick_to_bottom(true)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center));
            for width in WIDTHS {
                table = table.column(Width::initial(width).at_least(40.0).clip(true));
            }
            table = table.column(Width::remainder().at_least(VALUE_WIDTH).clip(true));
            let table = table.header(line * 2.0 + 10.0, |mut header| {
                for (name, text) in names.iter().zip(&mut self.filter.columns) {
                    header.col(|ui| {
                        ui.vertical(|ui| {
                            let label = ui.add(Label::new(RichText::new(*name).strong()));
                            let field = TextEdit::singleline(text).hint_text(t.filter);
                            let field = field.desired_width(f32::INFINITY);
                            let field = ui.add(field).labelled_by(label.id);
                            field.on_hover_text(t.filter_note);
                        });
                    });
                }
            });
            table.body(|body| {
                body.rows(line, self.visible.len(), |mut row| {
                    let index = self.visible[row.index()];
                    let (telegram, texts) = (&self.telegrams[index], &self.rows[index]);
                    for column in Column::ALL {
                        let text = texts.text(column);
                        let (_, cell) = row.col(|ui| {
                            ui.add(Label::new(text).truncate().selectable(false));
                        });
                        if column == Column::Value && cell.hovered() {
                            cell.clone().on_hover_text(telegram.raw());
                        }
                        cell.context_menu(|ui| {
                            if ui.button(t.filter_this).clicked() {
                                wanted = Some((column, format!("={text}")));
                                ui.close();
                            }
                            if ui.button(t.copy).clicked() {
                                ui.ctx().copy_text(text.to_owned());
                                ui.close();
                            }
                        });
                    }
                });
            });
        });
        if let Some((column, text)) = wanted {
            self.filter.columns[column as usize] = text;
        }
        if self.visible.is_empty() {
            let text = if self.rows.is_empty() {
                t.monitor_empty
            } else {
                t.monitor_nothing_fits
            };
            let area = ui.max_rect().shrink2(egui::vec2(8.0, line * 3.0 + 10.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| ui.weak(text));
        }
    }

    fn dialog(&mut self, ctx: &Context, t: &Texts) {
        let Some(form) = &mut self.form else { return };
        let style = self.project.as_ref().map(|(_, model)| model.style);
        let frame = Frame::popup(&ctx.global_style())
            .corner_radius(10.0)
            .inner_margin(20.0);
        let modal = Modal::new(Id::unique("monitor dialog"))
            .frame(frame)
            .backdrop_color(egui::Color32::from_black_alpha(70));
        // The same steps as at the start of programming
        let is_connecting = self.recorder.is_some();
        let interface = form.interface_name();
        let steps = vec![
            (t.step_interface, interface.clone()),
            (t.step_connect, String::new()),
            (t.step_record, String::new()),
        ];
        let is_working = is_connecting || form.is_searching();
        let steps = step_lines(steps, usize::from(is_connecting), is_working);
        let response = modal.show(ctx, |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 80.0).min(780.0));
            show_steps(ui, t, t.record_title, 300.0, &steps, |ui| {
                if !is_connecting {
                    return form.show(ui, t, style, t.start_recording);
                }
                show_details(ui, "connecting", |ui| {
                    ui.label(format!("{} {interface}", t.interface_used));
                    ui.add_space(4.0);
                    ui.weak(t.connecting);
                });
                ui.button(t.cancel).clicked().then_some(Choice::Close)
            })
        });
        let is_closed = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        match response.inner {
            Some(Choice::Connect) => {
                self.start(ctx);
                ctx.request_repaint();
            }
            Some(Choice::Close) => self.stop(),
            None if is_closed => self.stop(),
            None => {}
        }
    }
}

/// Shows the window until the user closes it. The recording ends then, but the
/// telegrams stay until the program ends.
pub fn show(ctx: &Context, monitor: &Arc<Mutex<Monitor>>, t: &Texts) {
    let builder = ViewportBuilder::default()
        .with_title(format!("{} – KnxCraft", t.monitor))
        .with_inner_size([1240.0, 680.0])
        .with_min_inner_size([640.0, 320.0]);
    let monitor = Arc::clone(monitor);
    ctx.show_viewport_deferred(window_id(), builder, move |ui, _| {
        let mut monitor = monitor.lock().unwrap_or_else(PoisonError::into_inner);
        monitor.show(ui);
        let is_own_window = ui.ctx().viewport_id() == window_id();
        if is_own_window && ui.input(|input| input.viewport().close_requested()) {
            monitor.is_open = false;
            monitor.stop();
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    });
}

/// A row with a check box: a group or a location, with those inside it.
struct Entry<T> {
    id: String,
    icon: Icon,
    label: String,
    /// What the check box stands for, including everything inside it.
    items: Vec<T>,
    children: Vec<Self>,
}

impl<T: Clone + Ord> Entry<T> {
    fn show(&self, ui: &mut Ui, chosen: &mut BTreeSet<T>) {
        if self.children.is_empty() {
            ui.horizontal(|ui| {
                // As far in as the names next to an arrow.
                ui.add_space(ui.spacing().indent);
                self.check_box(ui, chosen);
            });
            return;
        }
        let id = ui.make_persistent_id(("monitor entry", &self.id));
        CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| self.check_box(ui, chosen))
            .body(|ui| {
                for child in &self.children {
                    child.show(ui, chosen);
                }
            });
    }

    fn check_box(&self, ui: &mut Ui, chosen: &mut BTreeSet<T>) {
        let count = self.items.iter().filter(|i| chosen.contains(i)).count();
        let mut is_on = count > 0 && count == self.items.len();
        let is_partly_on = count > 0 && !is_on;
        let check_box = Checkbox::new(&mut is_on, (icon_atom(self.icon), &*self.label))
            .indeterminate(is_partly_on);
        if !ui.add_enabled(!self.items.is_empty(), check_box).changed() {
            return;
        }
        for item in &self.items {
            if is_on {
                chosen.insert(item.clone());
            } else {
                chosen.remove(item);
            }
        }
    }
}

fn group_entry(model: &Model, range: &GroupRange, level: usize) -> Entry<u16> {
    let ranges = range.ranges.iter();
    let mut children: Vec<_> = ranges.map(|r| group_entry(model, r, level + 1)).collect();
    children.extend(range.groups.iter().map(|group| Entry {
        id: group.id.clone(),
        icon: Icon::Group,
        label: join(&[&group.address.format(model.style), &group.name], " "),
        items: vec![group.address.raw()],
        children: Vec::new(),
    }));
    Entry {
        id: range.id.clone(),
        icon: Icon::Folder,
        label: join(&[&model.range_address(range, level), &range.name], " "),
        items: children.iter().flat_map(|c| c.items.clone()).collect(),
        children,
    }
}

fn place_entry(place: &Place, t: &Texts) -> Entry<String> {
    let children: Vec<_> = place.places.iter().map(|p| place_entry(p, t)).collect();
    let mut items = vec![place.id.clone()];
    items.extend(children.iter().flat_map(|child| child.items.clone()));
    Entry {
        id: place.id.clone(),
        icon: Icon::of_place(&place.kind),
        label: place_label(place, "", t),
        items,
        children,
    }
}
