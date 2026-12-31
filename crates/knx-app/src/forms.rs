//! Dialogs for adding devices, group addresses and links.

use std::sync::Arc;

use eframe::egui;
use egui::{Button, ComboBox, Grid, Key, ScrollArea, TextEdit, Ui};
use knx_project::{GroupAddressStyle, PlaceKind, Product, ProductFile, location_types};

use crate::edit::{Edit, LinkId, NewDevice, NewKind};
use crate::model::{Model, Selection, device_label, join, version_text};
use crate::texts::Texts;

pub enum Answer {
    Cancel,
    Run(Edit),
    /// The user wants to choose a product file.
    OpenProducts,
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

/// Asks for the type and the name of a new part of a building.
pub struct LocationForm {
    parent: Option<String>,
    /// Name of the location around it. Empty if there is none.
    place: String,
    kinds: &'static [&'static str],
    kind: &'static str,
    name: String,
    pub error: Option<String>,
    has_focus: bool,
}

impl LocationForm {
    /// `parent` is the location around it, with its ID and type. `None` if
    /// nothing can be added there.
    pub fn new(parent: Option<(String, &str)>, place: String) -> Option<Self> {
        let kinds = location_types(parent.as_ref().map(|(_, kind)| *kind));
        Some(Self {
            parent: parent.map(|(id, _)| id),
            place,
            kinds,
            kind: kinds.first()?,
            name: String::new(),
            error: None,
            has_focus: false,
        })
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Texts) -> Option<Answer> {
        ui.heading(t.new_location);
        if !self.place.is_empty() {
            ui.weak(format!("{}: {}", t.location, self.place));
        }
        ui.add_space(6.0);
        let mut enter = false;
        let text = |kind: &str| t.place(&PlaceKind::Space(kind.to_owned()));
        Grid::new("location")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let label = ui.label(t.location_type);
                ComboBox::from_id_salt("location type")
                    .width(260.0)
                    .selected_text(text(self.kind))
                    .show_ui(ui, |ui| {
                        for kind in self.kinds {
                            ui.selectable_value(&mut self.kind, *kind, text(kind));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let label = ui.label(t.name);
                let field = TextEdit::singleline(&mut self.name).desired_width(260.0);
                let field = ui.add(field).labelled_by(label.id);
                if !self.has_focus {
                    field.request_focus();
                    self.has_focus = true;
                }
                enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.end_row();
            });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(10.0);
        let mut answer = None;
        ui.horizontal(|ui| {
            let is_filled = !self.name.trim().is_empty();
            let add = crate::style::main_button(ui, t.add);
            let add = ui.add_enabled(is_filled, add).clicked();
            if is_filled && (add || enter) {
                answer = Some(Answer::Run(Edit::AddLocation {
                    parent: self.parent.clone(),
                    kind: self.kind,
                    name: self.name.clone(),
                }));
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Answer::Cancel);
            }
        });
        answer
    }
}

/// Asks for the name of a new project and how it shows its group addresses.
pub struct ProjectForm {
    pub name: String,
    pub style: GroupAddressStyle,
    pub error: Option<String>,
    has_focus: bool,
}

impl ProjectForm {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            style: GroupAddressStyle::ThreeLevel,
            error: None,
            has_focus: false,
        }
    }

    /// Returns whether to create the project, or `false` to cancel.
    pub fn show(&mut self, ui: &mut Ui, t: &Texts) -> Option<bool> {
        ui.heading(t.new_project_title);
        ui.add_space(6.0);
        let label = ui.label(t.name);
        let field = TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY);
        let field = ui.add(field).labelled_by(label.id);
        if !self.has_focus {
            field.request_focus();
            self.has_focus = true;
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(8.0);
        ui.label(t.groups);
        for (style, name) in [
            (GroupAddressStyle::ThreeLevel, t.three_levels),
            (GroupAddressStyle::TwoLevel, t.two_levels),
        ] {
            ui.radio_value(&mut self.style, style, name);
        }
        ui.add_space(6.0);
        ui.weak(t.new_project_note);
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let is_filled = !self.name.trim().is_empty();
            let create = crate::style::main_button(ui, t.create);
            let create = ui.add_enabled(is_filled, create).clicked();
            if is_filled && (create || enter) {
                return Some(true);
            }
            ui.button(t.cancel).clicked().then_some(false)
        })
        .inner
    }
}

/// Products to choose from.
struct Products {
    /// Name of the file and its content. `None` for those of the project.
    source: Option<(String, Arc<ProductFile>)>,
    /// With the text to show, and the same in small letters.
    entries: Vec<(Product, String, String)>,
}

/// Asks for the product, address and name of a new device.
pub struct DeviceForm {
    place: Option<String>,
    place_name: String,
    /// Those of the project come first, then those of the files.
    lists: Vec<Products>,
    list: usize,
    /// Position in the list.
    product: Option<usize>,
    query: String,
    address: String,
    name: String,
    /// Why the last attempt has failed.
    pub error: Option<String>,
    has_focus: bool,
}

impl DeviceForm {
    pub fn new(place: Option<String>, place_name: String, address: String) -> Self {
        Self {
            place,
            place_name,
            lists: Vec::new(),
            list: 0,
            product: None,
            query: String::new(),
            address,
            name: String::new(),
            error: None,
            has_focus: false,
        }
    }

    pub fn add_products(
        &mut self,
        source: Option<(String, Arc<ProductFile>)>,
        products: Vec<Product>,
    ) {
        let entries = products.into_iter().map(|product| {
            let version = version_text(product.application_version);
            let application = join(&[&product.application, &version], " ");
            // Some manufacturers repeat the number in the name.
            let number = match product.name.starts_with(&product.order_number) {
                true => "",
                false => &product.order_number,
            };
            let parts = [number, &product.name, &product.manufacturer, &application];
            let text = join(&parts, " · ");
            let small = text.to_lowercase();
            (product, text, small)
        });
        let entries: Vec<_> = entries.collect();
        // A file with a single product needs no choice.
        self.product = (source.is_some() && entries.len() == 1).then_some(0);
        self.lists.push(Products { source, entries });
        self.list = self.lists.len() - 1;
        self.query.clear();
        self.error = None;
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Texts, is_busy: bool) -> Option<Answer> {
        ui.heading(t.new_device);
        if !self.place_name.is_empty() {
            ui.weak(format!("{}: {}", t.location, self.place_name));
        }
        ui.add_space(8.0);
        let mut answer = None;
        ui.horizontal_wrapped(|ui| {
            for (index, list) in self.lists.iter().enumerate() {
                let name = list.source.as_ref();
                let name = name.map_or(t.in_project, |(name, _)| name);
                let choice = ui.selectable_label(self.list == index, name);
                if choice.clicked() && self.list != index {
                    self.list = index;
                    self.product = None;
                }
            }
            let open = Button::new(t.open_products);
            if ui.add_enabled(!is_busy, open).clicked() {
                answer = Some(Answer::OpenProducts);
            }
        });
        ui.add_space(6.0);
        self.show_products(ui, t, is_busy);
        ui.add_space(8.0);
        let mut enter = false;
        let chosen = self
            .lists
            .get(self.list)
            .and_then(|list| Some((list, &list.entries.get(self.product?)?.0)));
        let hint = chosen.map_or("", |(_, product)| product.name.as_str());
        Grid::new("device")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (name, hint, text) in [
                    (t.name, hint, &mut self.name),
                    (t.individual_address, "1.1.1", &mut self.address),
                ] {
                    let label = ui.label(name);
                    let field = TextEdit::singleline(text)
                        .hint_text(hint)
                        .desired_width(300.0);
                    let field = ui.add(field).labelled_by(label.id);
                    enter |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.end_row();
                }
            });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let chosen = chosen.filter(|_| !self.address.trim().is_empty() && !is_busy);
            let add = crate::style::main_button(ui, t.add);
            let add = ui.add_enabled(chosen.is_some(), add).clicked();
            if let Some((list, product)) = chosen.filter(|_| add || enter) {
                let source = list.source.as_ref();
                answer = Some(Answer::Run(Edit::AddDevice(Box::new(NewDevice {
                    place: self.place.clone(),
                    address: self.address.clone(),
                    name: self.name.clone(),
                    product: product.clone(),
                    source: source.map(|(_, file)| Arc::clone(file)),
                }))));
            }
            if ui.button(t.cancel).clicked() {
                answer = Some(Answer::Cancel);
            }
        });
        answer
    }

    fn show_products(&mut self, ui: &mut Ui, t: &Texts, is_busy: bool) {
        let label = ui.label(t.search);
        let field = TextEdit::singleline(&mut self.query).desired_width(f32::INFINITY);
        let field = ui.add(field).labelled_by(label.id);
        if !self.has_focus {
            field.request_focus();
            self.has_focus = true;
        }
        ui.add_space(4.0);
        let query = self.query.to_lowercase();
        let entries = self.lists.get(self.list).map_or(&[][..], |l| &l.entries);
        let found = entries.iter().enumerate();
        let found = found.filter(|(_, (.., text))| {
            let mut words = query.split_whitespace();
            words.all(|word| text.contains(word))
        });
        let found: Vec<_> = found.collect();
        let height = ui.spacing().interact_size.y;
        // The dialog keeps its size while the user searches.
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(220.0);
            if is_busy && entries.is_empty() {
                ui.spinner();
            } else if entries.is_empty() {
                ui.weak(t.no_products);
            } else if found.is_empty() {
                ui.weak(t.nothing_fits);
            }
            ScrollArea::vertical()
                .id_salt(("products", self.list))
                .auto_shrink(false)
                .show_rows(ui, height, found.len(), |ui, rows| {
                    for (index, (_, text, _)) in &found[rows] {
                        let is_chosen = self.product == Some(*index);
                        let button = Button::selectable(is_chosen, text).truncate();
                        let button = button.min_size(egui::vec2(ui.available_width(), 0.0));
                        if ui.add(button).on_hover_text(text).clicked() {
                            self.product = Some(*index);
                        }
                    }
                });
        });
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
pub fn fits(size: Option<&str>, other: &str) -> bool {
    size.is_none_or(|size| other.is_empty() || size.eq_ignore_ascii_case(other))
}
