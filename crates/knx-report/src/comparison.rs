//! The differences between two projects in words, and as an HTML page.

use std::fmt::Write;

use knx_project::{
    Aspect, DatapointType, DeviceDifference, Difference, Flags, GroupAddress, GroupAddressStyle,
    GroupDifference, GroupEntry, ObjectName, ProjectDifference, ProjectFile, Value,
};

use crate::texts::Texts;
use crate::{Language, STYLE, escape, join};

const SCRIPT: &str = include_str!("comparison.js");

/// Everything that differs, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tables {
    pub devices: Vec<Entry>,
    pub groups: Vec<Entry>,
}

/// A device or a group with its differences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub title: String,
    pub state: State,
    /// Why something was not compared.
    pub note: Option<&'static str>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Device,
    /// A main or middle group.
    Range,
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Changed,
    OnlyFirst,
    OnlySecond,
}

/// The texts can have several lines. `None` stands for something that the
/// project does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub first: Option<String>,
    pub second: Option<String>,
}

/// Puts the differences into words. Each project has its own form of group
/// addresses.
pub fn tables(
    difference: &ProjectDifference,
    styles: [GroupAddressStyle; 2],
    language: Language,
) -> Tables {
    let words = Words {
        t: language.texts(),
        styles,
    };
    Tables {
        devices: difference.devices.iter().map(|d| words.device(d)).collect(),
        groups: difference.groups.iter().map(|g| words.group(g)).collect(),
    }
}

struct Words {
    t: &'static Texts,
    styles: [GroupAddressStyle; 2],
}

fn state(has_first: bool, has_second: bool) -> State {
    match (has_first, has_second) {
        (true, false) => State::OnlyFirst,
        (false, _) => State::OnlySecond,
        (true, true) => State::Changed,
    }
}

impl Words {
    fn device(&self, difference: &DeviceDifference) -> Entry {
        let (first, second) = (&difference.first, &difference.second);
        let device = second.as_ref().or(first.as_ref());
        let title = device.map(|device| join(&[&*device.address, device.display_name()], " "));
        Entry {
            kind: Kind::Device,
            title: title.unwrap_or_default(),
            state: state(first.is_some(), second.is_some()),
            note: difference.has_other_product.then_some(self.t.other_product),
            rows: self.rows(&difference.values, self.t.address),
        }
    }

    fn group(&self, difference: &GroupDifference) -> Entry {
        let (first, second) = (&difference.first, &difference.second);
        let title = match (first, second) {
            (_, Some(group)) => group_title(group, self.styles[1]),
            (Some(group), None) => group_title(group, self.styles[0]),
            (None, None) => String::new(),
        };
        let is_range = second
            .as_ref()
            .or(first.as_ref())
            .is_some_and(|g| g.level.is_some());
        Entry {
            kind: if is_range { Kind::Range } else { Kind::Group },
            title,
            state: state(first.is_some(), second.is_some()),
            note: None,
            rows: self.rows(&difference.values, self.t.group_address),
        }
    }

    fn rows(&self, values: &[Difference], address: &str) -> Vec<Row> {
        let row = |difference: &Difference| {
            let value = |value: &Option<Value>, side: usize| {
                let value = value.as_ref()?;
                Some(self.value(value, self.styles[side]))
            };
            Row {
                name: self.aspect(&difference.aspect, address),
                first: value(&difference.first, 0),
                second: value(&difference.second, 1),
            }
        };
        values.iter().map(row).collect()
    }

    fn aspect(&self, aspect: &Aspect, address: &str) -> String {
        let t = self.t;
        let object = |object: &ObjectName, what: &str| {
            let number = object.number.map(|number| number.to_string());
            let number = number.unwrap_or_default();
            let name = join(&[&object.name, &object.function], " – ");
            format!("{}: {what}", join(&[number, name], " "))
        };
        let text = match aspect {
            Aspect::Address => address,
            Aspect::Name => t.name,
            Aspect::Description => t.description,
            Aspect::Comment => t.comment,
            Aspect::InstallationHints => t.installation_hints,
            Aspect::SerialNumber => t.serial_number,
            Aspect::Location => t.location,
            Aspect::Manufacturer => t.manufacturer,
            Aspect::Product => t.product,
            Aspect::OrderNumber => t.order_number,
            Aspect::Application => t.application,
            Aspect::DatapointType => t.datapoint_type,
            Aspect::Central => t.central,
            Aspect::Unfiltered => t.unfiltered,
            Aspect::Security => t.security,
            Aspect::Parameter { path, name } => {
                return join(&[join(path, " › "), name.clone()], " › ");
            }
            Aspect::Links(name) => return object(name, t.links),
            Aspect::Flags(name) => return object(name, t.flags),
            Aspect::ObjectDescription(name) => return object(name, t.description),
        };
        text.to_owned()
    }

    fn value(&self, value: &Value, style: GroupAddressStyle) -> String {
        let t = self.t;
        match value {
            Value::Text(text) => text.clone(),
            Value::Address(raw) => address(*raw, style),
            Value::DatapointType(types) => datapoint_types(types),
            Value::Switch(is_on) => if *is_on { t.yes } else { t.no }.to_owned(),
            Value::Security(security) => match security.as_str() {
                "Auto" => t.automatic.to_owned(),
                "On" => t.on.to_owned(),
                "Off" => t.off.to_owned(),
                other => other.to_owned(),
            },
            Value::Setting { text, is_hidden } => {
                let text = if text.is_empty() { t.empty } else { text };
                if *is_hidden {
                    format!("{text} ({})", t.hidden_setting)
                } else {
                    text.to_owned()
                }
            }
            Value::Links(links) => {
                let links = links.iter();
                let links = links.map(|l| join(&[&l.address.format(style), &l.name], " "));
                links.collect::<Vec<_>>().join("\n")
            }
            Value::Flags(flags) => flags_text(t, *flags),
        }
    }
}

pub(crate) fn flags_text(t: &Texts, flags: Flags) -> String {
    [
        flags.communication,
        flags.read,
        flags.write,
        flags.transmit,
        flags.update,
        flags.read_on_init,
    ]
    .into_iter()
    .zip(t.flag_letters)
    .map(|(is_set, letter)| if is_set { letter } else { '–' })
    .collect()
}

fn address(raw: u16, style: GroupAddressStyle) -> String {
    GroupAddress::new(raw).map_or_else(|_| raw.to_string(), |address| address.format(style))
}

fn group_title(group: &GroupEntry, style: GroupAddressStyle) -> String {
    let start = group.start;
    let address = match (group.level, style) {
        (None, _) => address(start, style),
        (Some(0), GroupAddressStyle::ThreeLevel | GroupAddressStyle::TwoLevel) => {
            (start >> 11).to_string()
        }
        (Some(1), GroupAddressStyle::ThreeLevel) => format!("{}/{}", start >> 11, start >> 8 & 7),
        _ => format!("{start}–{}", group.end),
    };
    join(&[&address, &group.name], " ")
}

/// Writes types such as `DPST-1-1 DPT-5` as `1.001, 5.*`.
fn datapoint_types(stored: &str) -> String {
    let types = stored
        .split_whitespace()
        .map(|text| match text.parse::<DatapointType>() {
            Ok(DatapointType {
                main,
                sub: Some(sub),
            }) => format!("{main}.{sub:03}"),
            Ok(DatapointType { main, sub: None }) => format!("{main}.*"),
            Err(_) => text.to_owned(),
        });
    types.collect::<Vec<_>>().join(", ")
}

/// Creates a page with the differences between two projects. Each comes with the
/// name of its file, because two versions often have the same name. `date` is shown as
/// it is. The page needs no network and no other files.
pub fn comparison_html(
    difference: &ProjectDifference,
    projects: [(&ProjectFile, &str); 2],
    language: Language,
    date: &str,
) -> String {
    let t = language.texts();
    let tables = tables(
        difference,
        projects.map(|(project, _)| project.groups().style()),
        language,
    );
    let names = projects.map(|(project, _)| escape(project.name()));
    let files = projects.map(|(_, file)| escape(file));
    let title = format!("{}: {} / {}", t.comparison, names[0], names[1]);
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         style-src 'unsafe-inline'; script-src 'unsafe-inline'\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<header>\n\
         <h1>{}</h1>\n<table class=\"facts\">\n\
         <tr><th>{project} 1</th><td><b>{}</b> {}</td></tr>\n\
         <tr><th>{project} 2</th><td><b>{}</b> {}</td></tr>\n</table>\n\
         <p>{} {}. {}</p>\n<p class=\"note\">{}</p>\n</header>\n",
        language.code(),
        t.comparison,
        names[0],
        files[0],
        names[1],
        files[1],
        t.created,
        escape(date),
        t.differences_only,
        t.secrets,
        project = t.project,
    );
    let _ = write!(
        out,
        "<form id=\"controls\" hidden>\n<label>{} <input type=\"search\" id=\"search\"></label>\n\
         <label>{} <select id=\"view\"><option value=\"\">{}</option>",
        t.search, t.show, t.show_all
    );
    for state in [State::Changed, State::OnlyFirst, State::OnlySecond] {
        let (class, name) = (state_class(state), state_name(t, state));
        let _ = write!(out, "<option value=\"{class}\">{name}</option>");
    }
    let _ = write!(
        out,
        "</select></label>\n<button type=\"button\" id=\"open\">{}</button>\n\
         <button type=\"button\" id=\"close\">{}</button>\n</form>\n<main>\n",
        t.open_all, t.close_all
    );
    for (heading, entries) in [(t.devices, &tables.devices), (t.groups, &tables.groups)] {
        let count = entries.len();
        let _ = writeln!(out, "<section>\n<h2>{heading} ({count})</h2>");
        if entries.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", t.no_differences);
        }
        for entry in entries {
            write_entry(&mut out, t, entry);
        }
        out.push_str("</section>\n");
    }
    let _ = write!(
        out,
        "<p id=\"nothing\" hidden>{}</p>\n<p class=\"small\">{}</p>\n</main>\n\
         <script>\n{SCRIPT}</script>\n</body>\n</html>\n",
        t.nothing_found, t.flags_note
    );
    out
}

fn state_class(state: State) -> &'static str {
    match state {
        State::Changed => "changed",
        State::OnlyFirst => "first",
        State::OnlySecond => "second",
    }
}

fn state_name(t: &Texts, state: State) -> String {
    match state {
        State::Changed => t.changed.to_owned(),
        State::OnlyFirst => format!("{} 1", t.only_in),
        State::OnlySecond => format!("{} 2", t.only_in),
    }
}

fn write_entry(out: &mut String, t: &Texts, entry: &Entry) {
    let _ = write!(
        out,
        "<details class=\"device\" data-state=\"{}\" open>\n\
         <summary><b>{}</b> <span class=\"badge\">{}</span></summary>\n",
        state_class(entry.state),
        escape(&entry.title),
        state_name(t, entry.state)
    );
    if let Some(note) = entry.note {
        let _ = writeln!(out, "<p class=\"note\">{note}</p>");
    }
    if !entry.rows.is_empty() {
        let _ = write!(
            out,
            "<table class=\"list pair\">\n<thead><tr><th>{}</th><th>{project} 1</th>\
             <th>{project} 2</th></tr></thead>\n<tbody>\n",
            t.property,
            project = t.project
        );
        for row in &entry.rows {
            let value = |value: &Option<String>| match value.as_deref() {
                None => "–".to_owned(),
                Some("") => format!("<i>{}</i>", t.empty),
                Some(text) => escape(text).replace('\n', "<br>"),
            };
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(&row.name),
                value(&row.first),
                value(&row.second)
            );
        }
        out.push_str("</tbody>\n</table>\n");
    }
    out.push_str("</details>\n");
}
