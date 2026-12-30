//! Dialogs for adding group addresses and links.

use eframe::egui;
use egui::{Button, Grid, Key, ScrollArea, TextEdit, Ui};

use crate::edit::{Edit, LinkId, NewKind};
use crate::model::{Model, Selection, device_label, join};
use crate::texts::Texts;

pub enum Answer {
    Cancel,
    Run(Edit),
}

/// Asks for the data of a new group address, or main or middle group.
pub struct NewForm {
    kind: NewKind,
    address: String,
    name: String,
    datapoint_type: String,
    /// Why the last attempt has failed.
    pub error: Option<String>,
    has_focus: bool,
}

impl NewForm {
    pub fn new(kind: NewKind, model: &Model, near: &Selection) -> Self {
        Self {
            kind,
            address: model.free_address(kind, near),
            name: String::new(),
            datapoint_type: String::new(),
            error: None,
            has_focus: false,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Texts) -> Option<Answer> {
        ui.heading(match self.kind {
            NewKind::MainGroup => t.new_main_group,
            NewKind::MiddleGroup => t.new_middle_group,
            NewKind::Group => t.new_group,
        });
        ui.add_space(6.0);
        let mut enter = false;
        Grid::new("new")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let mut field = |ui: &mut Ui, name: &str, hint: &str, text: &mut String| {
                    let label = ui.label(name);
                    let field = TextEdit::singleline(text)
                        .hint_text(hint)
                        .desired_width(260.0);
                    let response = ui.add(field).labelled_by(label.id);
                    ui.end_row();
                    enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    response
                };
                let name = field(ui, t.name, "", &mut self.name);
                if !self.has_focus {
                    name.request_focus();
                    self.has_focus = true;
                }
                field(ui, t.address, "", &mut self.address);
                if self.kind == NewKind::Group {
                    field(ui, t.datapoint_type, "1.001", &mut self.datapoint_type);
                }
            });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(10.0);
        let mut answer = None;
        ui.horizontal(|ui| {
            let is_filled = !self.address.trim().is_empty();
            let add = ui
                .add_enabled(is_filled, crate::style::main_button(ui, t.add))
                .clicked();
            if is_filled && (add || enter) {
                answer = Some(Answer::Run(Edit::Add {
                    kind: self.kind,
                    address: self.address.clone(),
                    name: self.name.clone(),
                    datapoint_type: self.datapoint_type.clone(),
                }));
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Answer::Cancel);
            }
        });
        answer
    }
}

/// Lets the user pick what to link from a list with a search.
pub struct Picker {
    title: String,
    query: String,
    /// Text, the same in small letters, and what a click does.
    entries: Vec<(String, String, Edit)>,
    has_focus: bool,
}

impl Picker {
    fn new(title: String, entries: impl Iterator<Item = (String, Edit)>) -> Self {
        Self {
            title,
            query: String::new(),
            entries: entries
                .map(|(text, edit)| (text.clone(), text.to_lowercase(), edit))
                .collect(),
            has_focus: false,
        }
    }

    /// The group addresses that fit a group object.
    pub fn groups(model: &Model, device_id: &str, object_id: &str, t: &Texts) -> Option<Self> {
        let device = model.device(device_id)?;
        let object = device.objects.iter().find(|o| o.id == object_id)?;
        let mut ranges: Vec<_> = model.ranges.iter().rev().collect();
        let mut groups = Vec::new();
        while let Some(range) = ranges.pop() {
            groups.extend(&range.groups);
            ranges.extend(range.ranges.iter().rev());
        }
        let groups = groups.into_iter().filter(|group| {
            let is_linked = object.links.iter().any(|link| link.id == group.id);
            !is_linked && fits(model.group_size(&group.id), &object.size)
        });
        let title = format!("{} {}", t.link_object, object.name);
        let entries = groups.map(|group| {
            let address = group.address.format(model.style);
            let edit = Edit::Link(LinkId {
                device: device.id.clone(),
                object: object.id.clone(),
                group: group.id.clone(),
            });
            (join(&[&address, &group.name], " "), edit)
        });
        Some(Self::new(title, entries))
    }

    /// The group objects of all devices that fit a group address.
    pub fn objects(model: &Model, group_id: &str, t: &Texts) -> Option<Self> {
        let group = model.group(group_id)?;
        let size = model.group_size(group_id);
        let address = group.address.format(model.style);
        let title = format!("{} {}", t.link_group, join(&[&address, &group.name], " "));
        let objects = model
            .devices
            .iter()
            .flat_map(|device| device.objects.iter().map(move |object| (device, object)));
        let entries = objects.filter_map(|(device, object)| {
            // Hidden objects have no number and cannot be linked.
            let number = object.number?.to_string();
            let is_linked = object.links.iter().any(|link| link.id == group_id);
            if is_linked || !fits(size, &object.size) {
                return None;
            }
            let name = join(&[&number, &object.name], " ");
            let edit = Edit::Link(LinkId {
                device: device.id.clone(),
                object: object.id.clone(),
                group: group_id.to_owned(),
            });
            let text = join(&[&device_label(device), &name, &object.function], " · ");
            Some((text, edit))
        });
        Some(Self::new(title, entries))
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Texts) -> Option<Answer> {
        ui.set_width(520.0);
        ui.heading(&self.title);
        ui.add_space(6.0);
        let label = ui.label(t.search);
        let field = TextEdit::singleline(&mut self.query).desired_width(f32::INFINITY);
        let field = ui.add(field).labelled_by(label.id);
        if !self.has_focus {
            field.request_focus();
            self.has_focus = true;
        }
        ui.add_space(4.0);
        let query = self.query.to_lowercase();
        let found: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, text, _)| query.split_whitespace().all(|word| text.contains(word)))
            .collect();
        let mut answer = None;
        if found.is_empty() {
            ui.weak(t.nothing_fits);
        }
        let height = ui.spacing().interact_size.y;
        ScrollArea::vertical()
            .max_height(320.0)
            .auto_shrink([false, true])
            .show_rows(ui, height, found.len(), |ui, rows| {
                for (text, _, edit) in &found[rows] {
                    let button = Button::selectable(false, text).truncate();
                    if ui.add(button).clicked() {
                        answer = Some(Answer::Run(edit.clone()));
                    }
                }
            });
        ui.add_space(8.0);
        if ui.button(t.cancel).clicked() {
            answer = Some(Answer::Cancel);
        }
        answer
    }
}

/// All objects of a group address must have the same size.
fn fits(size: Option<&str>, other: &str) -> bool {
    size.is_none_or(|size| other.is_empty() || size.eq_ignore_ascii_case(other))
}
