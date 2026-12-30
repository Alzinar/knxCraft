//! Shows everything about the selected entry, and lets the user change it.

use eframe::egui;
use egui::{
    Align, Button, Frame, Grid, Id, Label, Layout, Panel, Response, RichText, ScrollArea, Sense,
    Ui, vec2,
};
use egui_extras::{Column, TableBuilder};
use knx_project::{
    Device, DeviceDetails, Flags, GroupAddress, GroupAddressStyle, GroupDetails, GroupObject,
    Loaded, Parameter, Place, PlaceKind, ProjectFile, Property,
};

use crate::app::Command;
use crate::drag::DraggedObject;
use crate::edit::{Edit, LinkId, NewKind, parse_type};
use crate::fields::Fields;
use crate::icons::{Icon, paint_icon};
use crate::model::{
    Model, Page, Selection, datapoint_types, device_label, device_name, join, pages,
};
use crate::texts::Texts;

const NONE: &str = "–";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Parameters,
    Objects,
    Properties,
}

/// What belongs to the selection and is slow to collect.
enum Details {
    None,
    /// With the ID of the device.
    Device(String, DeviceDetails, Vec<Page>),
    Group(GroupDetails),
}

/// What the user has done in one frame.
#[derive(Default)]
pub struct Output {
    pub selection: Option<Selection>,
    pub edits: Vec<Edit>,
    pub command: Option<Command>,
}

pub struct Editor {
    tab: Tab,
    pub fields: Fields,
    /// Position in the list of pages.
    page: usize,
    details: Details,
}

impl Editor {
    pub fn new() -> Self {
        Self {
            tab: Tab::default(),
            fields: Fields::default(),
            page: 0,
            details: Details::None,
        }
    }

    /// Call this whenever the selection or the project has changed.
    pub fn load(&mut self, file: &ProjectFile, model: &Model, selection: &Selection, t: &Texts) {
        let old = std::mem::replace(&mut self.details, Details::None);
        match selection {
            Selection::Device(id) => {
                let device = model.device(id);
                if let (Some(device), Some(details)) = (device, file.device_details(id)) {
                    let pages = pages(device, t.other_page);
                    let first = pages.iter().position(|page| !page.parameters.is_empty());
                    // After an edit, stay on the same page of the same device.
                    let current = match &old {
                        Details::Device(shown, _, old) if shown == id => old.get(self.page),
                        _ => None,
                    };
                    let same = current.and_then(|old| {
                        pages
                            .iter()
                            .position(|page| page.id == old.id && page.title == old.title)
                            .or_else(|| pages.iter().position(|page| page.id == old.id))
                    });
                    self.page = same.or(first).unwrap_or(0);
                    self.details = Details::Device(id.clone(), details, pages);
                }
            }
            Selection::Range(id) | Selection::Group(id) => {
                if let Some(details) = file.group_details(id) {
                    self.details = Details::Group(details);
                }
            }
            Selection::Project | Selection::Place(_) => {}
        }
    }

    /// The ID of the device that is shown.
    pub fn device(&self) -> Option<&str> {
        match &self.details {
            Details::Device(id, ..) => Some(id),
            _ => None,
        }
    }

    /// Knows more than the project if devices were programmed.
    pub fn set_loaded(&mut self, loaded: Loaded) {
        if let Details::Device(_, details, _) = &mut self.details {
            details.loaded = loaded;
        }
    }

    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: &Texts,
        file: &ProjectFile,
        path: &str,
        model: &Model,
        selection: &Selection,
        out: &mut Output,
    ) -> Option<()> {
        let fields = &mut self.fields;
        match (selection, &self.details) {
            (Selection::Device(id), Details::Device(_, details, _)) => {
                let device = model.device(id)?;
                header(ui, Icon::Device, t.device, &device_label(device));
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Parameters, t.parameters);
                    ui.selectable_value(&mut self.tab, Tab::Objects, t.objects);
                    ui.selectable_value(&mut self.tab, Tab::Properties, t.properties);
                });
                ui.separator();
                match self.tab {
                    Tab::Parameters => self.parameters(ui, t, device, out),
                    Tab::Objects => objects(ui, t, model, device, out),
                    Tab::Properties => {
                        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            device_properties(ui, t, fields, device, details, out);
                        });
                    }
                }
            }
            (Selection::Group(id), Details::Group(details)) => {
                let group = model.group(id)?;
                let address = group.address.format(model.style);
                let title = join(&[&address, &group.name], " ");
                header(ui, Icon::Group, t.group, &title);
                facts(ui, |ui| {
                    let check = |address: &str| {
                        let address = GroupAddress::parse(address.trim(), model.style);
                        address
                            .err()
                            .map(|error| t.error(&error, Some(model.style)))
                    };
                    let make = |address| Edit::SetAddress {
                        id: id.clone(),
                        address,
                    };
                    edit_fact(ui, fields, id, t.address, &address, make, check, out);
                    let mut texts = Properties { fields, id, out };
                    texts.text(ui, t.name, &group.name, Property::Name);
                    texts.text(
                        ui,
                        t.description,
                        &details.description,
                        Property::Description,
                    );
                    let types = group.datapoint_type.as_deref().unwrap_or_default();
                    let types = datapoint_types(types);
                    let make = |datapoint_type| Edit::SetType {
                        id: id.clone(),
                        datapoint_type,
                    };
                    let check = |text: &str| {
                        let error = parse_type(text).err();
                        error.map(|error| t.error(&error, None))
                    };
                    edit_fact(ui, fields, id, t.datapoint_type, &types, make, check, out);
                    let texts = Properties { fields, id, out };
                    group_facts(ui, t, texts, details, true);
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(t.link).clicked() {
                        out.command = Some(Command::LinkGroup(id.clone()));
                    }
                    if ui.button(t.delete).clicked() {
                        out.command = Some(Command::Delete(selection.clone()));
                    }
                });
                ui.add_space(6.0);
                uses(ui, t, model, id, out);
            }
            (Selection::Range(id), Details::Group(details)) => {
                let (range, level) = model.range(id)?;
                let kind = match level {
                    0 => t.main_group,
                    1 => t.middle_group,
                    _ => t.range,
                };
                let address = model.range_address(range, level);
                let title = join(&[&address, &range.name], " ");
                header(ui, Icon::Folder, kind, &title);
                facts(ui, |ui| {
                    fact(ui, t.address, &address);
                    let mut texts = Properties { fields, id, out };
                    texts.text(ui, t.name, &range.name, Property::Name);
                    texts.text(
                        ui,
                        t.description,
                        &details.description,
                        Property::Description,
                    );
                    group_facts(ui, t, texts, details, false);
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    for (kind, name) in new_entries(t, model.style, level) {
                        if ui.button(format!("{name}…")).clicked() {
                            out.command = Some(Command::New(kind, selection.clone()));
                        }
                    }
                    let is_empty = range.ranges.is_empty() && range.groups.is_empty();
                    let delete = ui.add_enabled(is_empty, Button::new(t.delete));
                    if delete.on_disabled_hover_text(t.not_empty).clicked() {
                        out.command = Some(Command::Delete(selection.clone()));
                    }
                });
                ui.add_space(6.0);
                let ranges = range.ranges.iter().map(|range| Entry {
                    address: model.range_address(range, level + 1),
                    name: range.name.clone(),
                    more: String::new(),
                    target: Selection::Range(range.id.clone()),
                });
                let groups = range.groups.iter().map(|group| Entry {
                    address: group.address.format(model.style),
                    name: group.name.clone(),
                    more: datapoint_types(group.datapoint_type.as_deref().unwrap_or_default()),
                    target: Selection::Group(group.id.clone()),
                });
                let entries: Vec<_> = ranges.chain(groups).collect();
                list(
                    ui,
                    t,
                    t.groups,
                    t.datapoint_type,
                    &entries,
                    &mut out.selection,
                );
            }
            (Selection::Place(id), _) => place(ui, t, fields, model, model.place(id)?, out),
            _ => {
                header(ui, Icon::Building, t.project, file.name());
                facts(ui, |ui| {
                    fact(ui, t.name, file.name());
                    fact(ui, t.file, path);
                    fact(ui, t.has_password, yes_no(t, file.is_protected()));
                    fact(ui, t.devices, &model.devices.len().to_string());
                });
            }
        }
        Some(())
    }

    fn parameters(&mut self, ui: &mut Ui, t: &Texts, device: &Device, out: &mut Output) {
        let Details::Device(_, _, pages) = &self.details else {
            return;
        };
        if pages.is_empty() {
            ui.label(if device.has_product_data {
                t.no_parameters
            } else {
                t.no_product_data
            });
            return;
        }
        Panel::left("pages")
            .frame(Frame::NONE.inner_margin(egui::Margin {
                right: 6,
                ..Default::default()
            }))
            .default_size(200.0)
            .size_range(100.0..=400.0)
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt((&device.id, "pages"))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (index, page) in pages.iter().enumerate() {
                            page_row(ui, index, page, &mut self.page);
                        }
                    });
            });
        let Some(page) = pages.get(self.page) else {
            return;
        };
        ui.spacing_mut().item_spacing.y = 5.0;
        ScrollArea::vertical()
            .content_margin(egui::Margin::symmetric(10, 0))
            .id_salt((&device.id, "parameters", self.page))
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(2.0);
                let mut heading = None;
                for index in &page.parameters {
                    let parameter = &device.parameters[*index];
                    if parameter.heading != heading {
                        heading.clone_from(&parameter.heading);
                        ui.add_space(6.0);
                        if let Some(heading) = &heading {
                            ui.strong(heading);
                        }
                    }
                    out.edits.extend(parameter_row(
                        ui,
                        t,
                        &mut self.fields,
                        &device.id,
                        parameter,
                    ));
                }
            });
    }
}

fn page_row(ui: &mut Ui, index: usize, page: &Page, current: &mut usize) {
    ui.horizontal(|ui| {
        ui.add_space(12.0 * page.depth as f32);
        if page.parameters.is_empty() {
            ui.add_space(ui.spacing().button_padding.x);
            ui.add(Label::new(RichText::new(&page.title).weak()).truncate());
            return;
        }
        let button = Button::selectable(*current == index, &page.title).truncate();
        if ui.add(button).clicked() {
            *current = index;
        }
    });
}

/// Gives the edit if the user has changed the value.
fn parameter_row(
    ui: &mut Ui,
    t: &Texts,
    fields: &mut Fields,
    device_id: &str,
    parameter: &Parameter,
) -> Option<Edit> {
    let width = ui.available_width();
    let row = ui.horizontal_top(|ui| {
        let left = (width * 0.45).min(420.0);
        let label =
            ui.allocate_ui_with_layout(vec2(left, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left);
                ui.add_space(3.0);
                ui.add(Label::new(&parameter.name).wrap()).id
            });
        let right = (ui.available_width() - 8.0).clamp(60.0, 420.0);
        let value =
            ui.allocate_ui_with_layout(vec2(right, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right);
                let edit = if parameter.is_editable() {
                    parameter_field(ui, t, fields, label.inner, device_id, parameter)
                } else {
                    fixed_value(ui, t, parameter);
                    None
                };
                let mut notes = Vec::new();
                if !parameter.is_default() {
                    let default = with_unit(t, parameter, parameter.default_text());
                    notes.push(format!("{} {default}", t.default));
                }
                if !parameter.is_editable() {
                    notes.push(t.fixed.to_owned());
                }
                if !notes.is_empty() {
                    ui.label(RichText::new(notes.join(" · ")).small().weak());
                }
                edit
            });
        value.inner
    });
    row.inner
}

fn parameter_field(
    ui: &mut Ui,
    t: &Texts,
    fields: &mut Fields,
    label: Id,
    device_id: &str,
    parameter: &Parameter,
) -> Option<Edit> {
    let key = format!("{device_id}/{}", parameter.id);
    let make = |value| Edit::SetParameter {
        device: device_id.to_owned(),
        parameter: parameter.id.clone(),
        value,
    };
    let unit = join(&[parameter.unit(), &parameter.suffix], " ");
    // Leave some room for the unit.
    let room = if unit.is_empty() { 0.0 } else { 70.0 };
    let width = ui.available_width() - room - 10.0;
    let row = ui.horizontal_wrapped(|ui| {
        let edit = if parameter.is_check_box() {
            fields.check_box(ui, &key, label, parameter.input_text() == "☑", make)
        } else if let Some(choices) = parameter.choices() {
            let current = parameter.value_text();
            fields.choice(ui, &key, label, &current, choices, width, make)
        } else {
            let check = |text: &str| {
                let is_allowed = parameter.parse(text).is_some();
                (!is_allowed).then(|| match parameter.max_length() {
                    Some(length) => format!("{} {length}", t.max_length),
                    None => match parameter.allowed() {
                        allowed if allowed.is_empty() => t.invalid.to_owned(),
                        allowed => format!("{} {}", t.allowed, allowed.replace("..", " – ")),
                    },
                })
            };
            let current = parameter.input_text();
            fields.text(ui, &key, label, &current, (width, 1), make, check)
        };
        if !unit.is_empty() {
            ui.label(unit);
        }
        edit
    });
    row.inner
}

fn with_unit(t: &Texts, parameter: &Parameter, text: String) -> String {
    match text.as_str() {
        "" => format!("({})", t.empty),
        text => join(&[text, &parameter.suffix], " "),
    }
}

fn fixed_value(ui: &mut Ui, t: &Texts, parameter: &Parameter) {
    let value = with_unit(t, parameter, parameter.value_text());
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    Frame::NONE
        .stroke(stroke)
        .corner_radius(3.0)
        .inner_margin(vec2(6.0, 2.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(value).wrap().selectable(true));
        });
}

/// What can be added inside a main or middle group.
pub fn new_entries(
    t: &Texts,
    style: GroupAddressStyle,
    level: usize,
) -> Vec<(NewKind, &'static str)> {
    let mut entries = Vec::new();
    if style == GroupAddressStyle::ThreeLevel && level == 0 {
        entries.push((NewKind::MiddleGroup, t.new_middle_group));
    }
    entries.push((NewKind::Group, t.new_group));
    entries
}

fn header(ui: &mut Ui, icon: Icon, kind: &str, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
        paint_icon(ui, rect, icon, None);
        ui.add(Label::new(crate::style::title(ui, title, 19.0)).truncate());
    });
    ui.weak(kind);
    ui.add_space(6.0);
}

fn facts(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let width = (ui.available_width() - 200.0).max(100.0);
    Grid::new("facts")
        .num_columns(2)
        .spacing([24.0, 6.0])
        .max_col_width(width)
        .show(ui, content);
}

fn fact(ui: &mut Ui, name: &str, value: &str) {
    ui.label(name);
    let value = if value.is_empty() { NONE } else { value };
    let value = RichText::new(value).strong();
    ui.add(Label::new(value).wrap().selectable(true));
    ui.end_row();
}

/// A fact that the user can change.
#[expect(clippy::too_many_arguments)]
fn edit_fact(
    ui: &mut Ui,
    fields: &mut Fields,
    id: &str,
    name: &str,
    value: &str,
    make: impl Fn(String) -> Edit,
    check: impl Fn(&str) -> Option<String>,
    out: &mut Output,
) {
    let label = ui.label(name).id;
    let key = format!("{id}/{name}");
    ui.vertical(|ui| {
        let edit = fields.text(ui, &key, label, value, (340.0, 1), make, check);
        out.edits.extend(edit);
    });
    ui.end_row();
}

/// Shows the properties of an entry that the user can change.
struct Properties<'a> {
    fields: &'a mut Fields,
    id: &'a str,
    out: &'a mut Output,
}

impl Properties<'_> {
    fn make(&self, property: Property) -> impl Fn(String) -> Edit + use<> {
        let id = self.id.to_owned();
        move |value| Edit::SetProperty {
            id: id.clone(),
            property,
            value,
        }
    }

    fn text(&mut self, ui: &mut Ui, name: &str, value: &str, property: Property) {
        let has_lines = matches!(property, Property::Comment | Property::InstallationHints);
        let size = (340.0, if has_lines { 3 } else { 1 });
        let label = ui.label(name).id;
        let key = format!("{}/{property:?}", self.id);
        let make = self.make(property);
        ui.vertical(|ui| {
            let edit = self
                .fields
                .text(ui, &key, label, value, size, make, |_| None);
            self.out.edits.extend(edit);
        });
        ui.end_row();
    }

    fn flag(&mut self, ui: &mut Ui, name: &str, value: bool, property: Property) {
        let label = ui.label(name).id;
        let key = format!("{}/{property:?}", self.id);
        let edit = self
            .fields
            .check_box(ui, &key, label, value, self.make(property));
        self.out.edits.extend(edit);
        ui.end_row();
    }
}

/// What the user can do with a link.
fn link_menu(ui: &mut Ui, t: &Texts, link: LinkId, sends: bool, out: &mut Output) {
    ui.menu_button("…", |ui| {
        if ui
            .add_enabled(!sends, Button::new(t.make_sending))
            .clicked()
        {
            out.edits.push(Edit::Send(link.clone()));
            ui.close();
        }
        if ui.button(t.unlink).clicked() {
            out.edits.push(Edit::Unlink(link));
            ui.close();
        }
    });
}

fn yes_no(t: &Texts, value: bool) -> &'static str {
    if value { t.yes } else { t.no }
}

fn group_facts(
    ui: &mut Ui,
    t: &Texts,
    mut properties: Properties,
    details: &GroupDetails,
    is_address: bool,
) {
    if is_address {
        properties.flag(ui, t.central, details.central, Property::Central);
    }
    properties.flag(ui, t.unfiltered, details.unfiltered, Property::Unfiltered);
    let security = match details.security.as_deref() {
        None | Some("Auto") => t.automatic,
        Some("On") => t.on,
        Some("Off") => t.off,
        Some(other) => other,
    };
    fact(ui, t.security, security);
    properties.text(ui, t.comment, &details.comment, Property::Comment);
}

fn device_properties(
    ui: &mut Ui,
    t: &Texts,
    fields: &mut Fields,
    device: &Device,
    details: &DeviceDetails,
    out: &mut Output,
) {
    // The high half of the version is the main version, as in ETS.
    let version = device
        .application_version
        .map(|version| format!("V{}.{}", version >> 4, version & 15))
        .unwrap_or_default();
    let loaded = [
        (details.loaded.address, t.loaded_address),
        (details.loaded.application, t.loaded_application),
        (details.loaded.parameters, t.loaded_parameters),
        (details.loaded.group_objects, t.loaded_objects),
    ];
    let loaded: Vec<_> = loaded.iter().filter(|(l, _)| *l).map(|(_, n)| *n).collect();
    let loaded = if loaded.is_empty() {
        t.none.to_owned()
    } else {
        loaded.join(", ")
    };
    let time = |time: &Option<String>| time.as_deref().map(show_time).unwrap_or_default();
    facts(ui, |ui| {
        let id = &device.id;
        let mut properties = Properties { fields, id, out };
        fact(ui, t.individual_address, &device.address);
        properties.text(ui, t.name, &device.name, Property::Name);
        properties.text(
            ui,
            t.description,
            &device.description,
            Property::Description,
        );
        fact(ui, t.location, &device.location.join(" › "));
        properties.text(ui, t.comment, &details.comment, Property::Comment);
        let hints = &details.installation_hints;
        properties.text(ui, t.installation_hints, hints, Property::InstallationHints);
        fact(ui, t.manufacturer, &device.manufacturer);
        fact(ui, t.product, &device.product);
        fact(ui, t.order_number, &device.order_number);
        fact(
            ui,
            t.application,
            &join(&[&device.application, &version], " "),
        );
        let serial_number = details.serial_number.as_deref().unwrap_or_default();
        fact(ui, t.serial_number, serial_number);
        fact(ui, t.last_modified, &time(&details.last_modified));
        fact(ui, t.last_download, &time(&details.last_download));
        fact(ui, t.loaded, &loaded);
    });
}

/// `2026-12-29T13:30:18.1234567Z` without the fraction. ETS stores UTC.
fn show_time(stored: &str) -> String {
    let Some((date, time)) = stored.split_once('T') else {
        return stored.to_owned();
    };
    let is_utc = time.ends_with('Z');
    let time = time.trim_end_matches('Z');
    let time = time.split('.').next().unwrap_or(time);
    join(&[date, time, if is_utc { "UTC" } else { "" }], " ")
}

fn place(
    ui: &mut Ui,
    t: &Texts,
    fields: &mut Fields,
    model: &Model,
    place: &Place,
    out: &mut Output,
) {
    let is_space = matches!(place.kind, PlaceKind::Space(_));
    let address = model.topology_address(&place.id).unwrap_or_default();
    let kind = t.place(&place.kind);
    let name = if place.name.is_empty() {
        &kind
    } else {
        &place.name
    };
    let icon = match &place.kind {
        PlaceKind::Space(kind) => Icon::of_space(kind),
        _ => Icon::Line,
    };
    header(ui, icon, &kind, &join(&[&address, name], " "));
    facts(ui, |ui| {
        let id = &place.id;
        let mut properties = Properties { fields, id, out };
        if is_space {
            properties.text(ui, t.number, &place.number, Property::Number);
        } else {
            fact(ui, t.address, &address);
        }
        properties.text(ui, t.name, &place.name, Property::Name);
        properties.text(ui, t.description, &place.description, Property::Description);
        if place.kind == PlaceKind::Line {
            fact(ui, t.medium, medium(place.medium.as_deref()));
        }
        properties.text(ui, t.comment, &place.comment, Property::Comment);
    });
    ui.add_space(12.0);
    let places = place.places.iter().map(|child| Entry {
        address: model.topology_address(&child.id).unwrap_or_default(),
        name: child.name.clone(),
        more: t.place(&child.kind),
        target: Selection::Place(child.id.clone()),
    });
    let devices = place.devices.iter().filter_map(|id| model.device(id));
    let devices = devices.map(|device| Entry {
        address: device.address.clone(),
        name: device_name(device).to_owned(),
        more: join(&[&device.manufacturer, &device.product], " "),
        target: Selection::Device(device.id.clone()),
    });
    let entries: Vec<_> = places.chain(devices).collect();
    let title = if place.places.is_empty() {
        t.devices
    } else {
        ""
    };
    list(ui, t, title, t.product, &entries, &mut out.selection);
}

fn medium(id: Option<&str>) -> &str {
    match id {
        Some("MT-0") => "TP",
        Some("MT-1") => "PL",
        Some("MT-2") => "RF",
        Some("MT-5") => "IP",
        other => other.unwrap_or_default(),
    }
}

/// A row in the list of what a place or a group contains.
struct Entry {
    address: String,
    name: String,
    more: String,
    target: Selection,
}

fn list(
    ui: &mut Ui,
    t: &Texts,
    title: &str,
    more: &str,
    entries: &[Entry],
    link: &mut Option<Selection>,
) {
    if !title.is_empty() {
        ui.strong(title);
    }
    if entries.is_empty() {
        ui.weak(t.nothing_here);
        return;
    }
    let columns = [(t.address, 90.0), (t.name, 260.0), (more, 260.0)];
    table(
        ui,
        "entries",
        &columns,
        &vec![1; entries.len()],
        Sense::hover(),
        |ui, index, column| {
            let entry = &entries[index];
            match column {
                0 => cell(ui, &entry.address),
                1 => {
                    let name = if entry.name.is_empty() {
                        NONE
                    } else {
                        &entry.name
                    };
                    if ui.link(name).clicked() {
                        *link = Some(entry.target.clone());
                    }
                }
                _ => cell(ui, &entry.more),
            }
        },
    );
}

fn uses(ui: &mut Ui, t: &Texts, model: &Model, group_id: &str, out: &mut Output) {
    let uses = model.uses(group_id);
    ui.strong(t.objects);
    if uses.is_empty() {
        ui.weak(t.no_uses);
        return;
    }
    let columns = [
        ("", 30.0),
        (t.device, 180.0),
        (t.short_number, 40.0),
        (t.object, 180.0),
        (t.function, 130.0),
        (t.sending, 55.0),
        (t.size, 50.0),
        (t.flags, 65.0),
    ];
    let lines = vec![1; uses.len()];
    table(
        ui,
        "uses",
        &columns,
        &lines,
        Sense::hover(),
        |ui, index, column| {
            let usage = uses[index];
            let (device, object) = model.object(usage);
            match column {
                0 => {
                    let link = LinkId {
                        device: device.id.clone(),
                        object: object.id.clone(),
                        group: group_id.to_owned(),
                    };
                    link_menu(ui, t, link, usage.sends, out);
                }
                1 => {
                    if ui.link(device_label(device)).clicked() {
                        out.selection = Some(Selection::Device(device.id.clone()));
                    }
                }
                2 => cell(ui, &object_number(object)),
                3 => object_name(ui, t, device, object),
                4 => cell(ui, &object.function),
                5 if usage.sends => {
                    ui.label(t.yes).on_hover_text(t.sending_note);
                }
                5 => {}
                6 => cell(ui, &object.size),
                _ => flags(ui, t, object.flags),
            }
        },
    );
}

fn objects(ui: &mut Ui, t: &Texts, model: &Model, device: &Device, out: &mut Output) {
    if device.objects.is_empty() {
        ui.label(if device.has_product_data {
            t.no_objects
        } else {
            t.no_product_data
        });
        return;
    }
    ui.weak(t.drag_note);
    ui.add_space(4.0);
    let columns = [
        (t.short_number, 40.0),
        (t.object, 170.0),
        (t.function, 110.0),
        (t.description, 85.0),
        (t.groups, 215.0),
        (t.size, 50.0),
        (t.flags, 55.0),
        (t.datapoint_type_short, 60.0),
    ];
    let lines = device.objects.iter().map(|o| o.links.len().max(1));
    let lines: Vec<_> = lines.collect();
    let sense = Sense::click_and_drag();
    let content = |ui: &mut Ui, index: usize, column: usize| {
        let object = &device.objects[index];
        match column {
            0 => cell(ui, &object_number(object)),
            1 => object_name(ui, t, device, object),
            2 => cell(ui, &object.function),
            3 => cell(ui, &object.description),
            4 => {
                ui.vertical(|ui| {
                    for (position, group) in object.links.iter().enumerate() {
                        let address = group.address.format(model.style);
                        let text = join(&[&address, &group.name], " ");
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            let mut response = ui.link(text);
                            if position == 0 {
                                response = response.on_hover_text(t.sending_note);
                            }
                            if response.clicked() {
                                out.selection = Some(Selection::Group(group.id.clone()));
                            }
                        });
                    }
                });
            }
            5 => cell(ui, &object.size),
            6 => flags(ui, t, object.flags),
            _ => cell(
                ui,
                &datapoint_types(object.datapoint_type.as_deref().unwrap_or_default()),
            ),
        }
    };
    let rows = table(ui, "objects", &columns, &lines, sense, content);
    for (index, row) in rows {
        let object = &device.objects[index];
        // Hidden objects have no number and cannot be linked.
        let Some(number) = object.number else {
            continue;
        };
        row.dnd_set_drag_payload(DraggedObject {
            device: device.id.clone(),
            object: object.id.clone(),
            size: object.size.clone(),
            label: join(&[&number.to_string(), &object.name, &object.function], " "),
        });
    }
}

fn object_number(object: &GroupObject) -> String {
    object.number.map(|n| n.to_string()).unwrap_or_default()
}

fn object_name(ui: &mut Ui, t: &Texts, device: &Device, object: &GroupObject) {
    if object.number.is_none() && device.has_product_data {
        ui.weak(join(&[&object.name, &format!("({})", t.hidden)], " "));
    } else if object.name.is_empty() {
        cell(ui, &object.id);
    } else {
        cell(ui, &object.name);
    }
}

fn flags(ui: &mut Ui, t: &Texts, flags: Flags) {
    let set = [
        flags.communication,
        flags.read,
        flags.write,
        flags.transmit,
        flags.update,
        flags.read_on_init,
    ];
    let text: String = set
        .into_iter()
        .zip(t.flag_letters)
        .map(|(is_set, letter)| if is_set { letter } else { '-' })
        .collect();
    ui.monospace(text).on_hover_text(t.flags_note);
}

fn cell(ui: &mut Ui, text: &str) {
    ui.add(Label::new(text).truncate());
}

/// Gives the visible rows if they have a `sense`. `lines` gives the number of text lines in each row.
fn table(
    ui: &mut Ui,
    id: &str,
    columns: &[(&str, f32)],
    lines: &[usize],
    sense: Sense,
    mut content: impl FnMut(&mut Ui, usize, usize),
) -> Vec<(usize, Response)> {
    let mut rows = Vec::new();
    // Selecting text would get in the way of dragging and clicking a row.
    let is_passive = sense == Sense::hover();
    // Some lines have links.
    let text = ui.text_style_height(&egui::TextStyle::Body);
    let line = text.max(ui.spacing().interact_size.y) + ui.spacing().item_spacing.y;
    ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut table = TableBuilder::new(ui)
                .id_salt((id, "table"))
                .striped(true)
                .resizable(true)
                .auto_shrink(false)
                .sense(sense)
                .cell_layout(Layout::left_to_right(Align::Center));
            for (_, width) in columns {
                table = table.column(Column::initial(*width).at_least(30.0).clip(true));
            }
            table
                .header(line + 4.0, |mut row| {
                    for (name, _) in columns {
                        row.col(|ui| {
                            ui.strong(*name);
                        });
                    }
                })
                .body(|body| {
                    let heights = lines.iter().map(|count| line * *count as f32 + 2.0);
                    body.heterogeneous_rows(heights, |mut row| {
                        let index = row.index();
                        for column in 0..columns.len() {
                            row.col(|ui| {
                                ui.style_mut().interaction.selectable_labels = is_passive;
                                content(ui, index, column);
                            });
                        }
                        if !is_passive {
                            rows.push((index, row.response()));
                        }
                    });
                });
        });
    rows
}
