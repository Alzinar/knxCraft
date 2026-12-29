//! Writes the device settings of a project as one HTML page that people can
//! read, search and filter, for example to enter the settings in ETS by hand.
//!
//! The page needs no network and no other files. Without JavaScript, everything
//! but the search and the filter still works.

mod texts;

use std::fmt::Write;

use knx_project::{
    Comparison, Device, DeviceComparison, DeviceState, Error, Flags, GroupAddressStyle,
    GroupObject, LinkedGroup, ObjectChange, Parameter, ParameterChange, ProjectFile, compare,
};

pub use texts::Language;
use texts::Texts;

const STYLE: &str = include_str!("report.css");
const SCRIPT: &str = include_str!("report.js");

/// Creates the page. With a `reference`, it marks what differs from it.
/// `date` is shown as it is.
pub fn html(
    project: &ProjectFile,
    reference: Option<&ProjectFile>,
    language: Language,
    date: &str,
) -> Result<String, Error> {
    let comparison = match reference {
        Some(reference) => compare(project, reference, language.code())?,
        None => Comparison {
            devices: project
                .devices(language.code())?
                .into_iter()
                .map(without_reference)
                .collect(),
            removed: Vec::new(),
        },
    };
    let page = Page {
        t: language.texts(),
        style: project.groups().style(),
        compared: reference.is_some(),
        out: String::new(),
    };
    Ok(page.write(project, reference, &comparison, language, date))
}

fn without_reference(device: Device) -> DeviceComparison {
    DeviceComparison {
        state: DeviceState::Unchanged,
        old_address: None,
        old_name: None,
        old_description: None,
        parameters: vec![ParameterChange::None; device.parameters.len()],
        objects: vec![ObjectChange::default(); device.objects.len()],
        device,
    }
}

struct Page {
    t: &'static Texts,
    style: GroupAddressStyle,
    compared: bool,
    out: String,
}

/// Writing to a string cannot fail.
macro_rules! put {
    ($page:expr, $($argument:tt)*) => {
        let _ = write!($page.out, $($argument)*);
    };
}

impl Page {
    fn write(
        mut self,
        project: &ProjectFile,
        reference: Option<&ProjectFile>,
        comparison: &Comparison,
        language: Language,
        date: &str,
    ) -> String {
        let t = self.t;
        let title = format!("{} – {}", t.title, project.name());
        put!(
            self,
            "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
             style-src 'unsafe-inline'; script-src 'unsafe-inline'\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <title>{}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<header>\n\
             <h1>{}</h1>\n<p>{} {}",
            language.code(),
            escape(&title),
            escape(&title),
            t.created,
            escape(date),
        );
        match reference {
            Some(reference) => {
                put!(self, " · {}: {}", t.reference, escape(reference.name()));
                put!(self, "</p>\n<p>{} {}</p>\n", t.how_to, t.how_to_reference);
            }
            None => {
                put!(self, "</p>\n<p>{} {}</p>\n", t.how_to, t.no_reference);
            }
        }
        put!(self, "<p class=\"note\">{}</p>\n</header>\n", t.secrets);
        if self.compared {
            self.overview(comparison);
        }
        self.controls();
        put!(self, "<main>\n<h2>{}</h2>\n", t.devices);
        for (index, device) in comparison.devices.iter().enumerate() {
            self.device(index, device);
        }
        put!(
            self,
            "<p id=\"nothing\" hidden>{}</p>\n</main>\n<script>\n{SCRIPT}</script>\n</body>\n</html>\n",
            t.nothing_found
        );
        self.out
    }

    fn overview(&mut self, comparison: &Comparison) {
        let t = self.t;
        let changed: Vec<_> = comparison
            .devices
            .iter()
            .enumerate()
            .filter(|(_, device)| device.state != DeviceState::Unchanged)
            .collect();
        put!(self, "<section>\n");
        if changed.is_empty() && comparison.removed.is_empty() {
            put!(self, "<p>{}</p>\n", t.nothing_to_change);
        }
        if !changed.is_empty() {
            put!(self, "<h2>{}</h2>\n<ul>\n", t.to_change);
            for (index, device) in changed {
                put!(
                    self,
                    "<li><a href=\"#d{index}\">{}</a>{}</li>\n",
                    title(&device.device),
                    self.badge(device)
                );
            }
            put!(self, "</ul>\n");
        }
        if !comparison.removed.is_empty() {
            put!(self, "<h2>{}</h2>\n<ul>\n", t.removed);
            for device in &comparison.removed {
                put!(self, "<li>{}</li>\n", title(device));
            }
            put!(self, "</ul>\n");
        }
        put!(self, "</section>\n");
    }

    fn controls(&mut self) {
        let t = self.t;
        put!(
            self,
            "<form id=\"controls\" hidden>\n\
             <label>{} <input type=\"search\" id=\"search\"></label>\n\
             <label>{} <select id=\"view\"><option value=\"\">{}</option>",
            t.search,
            t.show,
            t.show_all
        );
        if self.compared {
            put!(self, "<option value=\"c\">{}</option>", t.show_changed);
        }
        put!(
            self,
            "<option value=\"n\">{}</option></select></label>\n\
             <button type=\"button\" id=\"open\">{}</button>\n\
             <button type=\"button\" id=\"close\">{}</button>\n</form>\n",
            t.show_not_default,
            t.open_all,
            t.close_all
        );
    }

    fn badge(&self, comparison: &DeviceComparison) -> String {
        let t = self.t;
        let state = match comparison.state {
            DeviceState::Unchanged => return String::new(),
            DeviceState::Changed => t.changed,
            DeviceState::New => t.new,
            DeviceState::Replaced => t.replaced,
        };
        let count = [
            &comparison.old_address,
            &comparison.old_name,
            &comparison.old_description,
        ]
        .into_iter()
        .flatten()
        .count()
            + comparison
                .parameters
                .iter()
                .filter(|change| **change != ParameterChange::None)
                .count()
            + comparison.objects.iter().filter(|c| !c.is_none()).count();
        let unit = t.changes[usize::from(count != 1)];
        format!(" <span class=\"badge\">{state}, {count} {unit}</span>")
    }

    fn device(&mut self, index: usize, comparison: &DeviceComparison) {
        let t = self.t;
        let device = &comparison.device;
        put!(
            self,
            "<details class=\"device\" id=\"d{index}\">\n<summary>{}{}</summary>\n",
            title(device),
            self.badge(comparison)
        );
        match comparison.state {
            DeviceState::New => {
                put!(self, "<p class=\"note\">{}</p>\n", t.new_note);
            }
            DeviceState::Replaced => {
                put!(self, "<p class=\"note\">{}</p>\n", t.replaced_note);
            }
            _ => {}
        }

        let product = [
            device.manufacturer.as_str(),
            &device.product,
            &device.order_number,
        ];
        let version = device
            .application_version
            // The high half is the main version, as in ETS.
            .map(|version| format!("V{}.{}", version >> 4, version & 15))
            .unwrap_or_default();
        put!(self, "<table class=\"facts\">\n");
        self.fact(
            t.address,
            &device.address,
            comparison.old_address.as_deref(),
        );
        self.fact(t.name, &device.name, comparison.old_name.as_deref());
        self.fact(
            t.description,
            &device.description,
            comparison.old_description.as_deref(),
        );
        self.fact(t.location, &join(&device.location, " › "), None);
        self.fact(t.product, &join(&product, " · "), None);
        self.fact(
            t.application,
            &join(&[device.application.as_str(), &version], " "),
            None,
        );
        put!(self, "</table>\n");

        if !device.has_product_data {
            put!(self, "<p class=\"note\">{}</p>\n", t.no_product_data);
        } else if device.parameters.is_empty() {
            put!(self, "<p>{}</p>\n", t.nothing_to_set);
        } else {
            self.parameters(device, &comparison.parameters);
        }
        if !device.objects.is_empty() {
            self.objects(device, &comparison.objects);
        }
        put!(self, "</details>\n");
    }

    fn fact(&mut self, name: &str, value: &str, before: Option<&str>) {
        if value.is_empty() && before.is_none() {
            return;
        }
        let class = if before.is_some() { " class=\"c\"" } else { "" };
        let mark = mark(before.is_some());
        put!(
            self,
            "<tr{class}><th>{name}</th><td{mark}>{}",
            self.text(value)
        );
        if let Some(before) = before {
            put!(
                self,
                " <span class=\"old\">{}: {}</span>",
                self.t.before,
                self.text(before)
            );
        }
        put!(self, "</td></tr>\n");
    }

    /// Escaped, or a note that there is no text.
    fn text(&self, text: &str) -> String {
        if text.is_empty() {
            format!("<i>{}</i>", self.t.empty)
        } else {
            escape(text)
        }
    }

    fn parameters(&mut self, device: &Device, changes: &[ParameterChange]) {
        let t = self.t;
        let columns = if self.compared { 4 } else { 3 };
        put!(
            self,
            "<h3>{}</h3>\n<table class=\"list\">\n<thead><tr><th>{}</th><th>{}</th>",
            t.parameters,
            t.parameter,
            t.value
        );
        if self.compared {
            put!(self, "<th>{}</th>", t.before);
        }
        put!(self, "<th>{}</th></tr></thead>\n", t.default);

        let place = |parameter: &Parameter| (parameter.path.clone(), parameter.heading.clone());
        let mut current = None;
        for (parameter, change) in device.parameters.iter().zip(changes) {
            if current.as_ref() != Some(&place(parameter)) {
                if current.is_some() {
                    put!(self, "</tbody>\n");
                }
                let mut path = parameter.path.clone();
                path.extend(parameter.heading.clone());
                put!(
                    self,
                    "<tbody><tr class=\"page\"><th colspan=\"{columns}\">{}</th></tr>\n",
                    escape(&join(&path, " › "))
                );
                current = Some(place(parameter));
            }
            self.parameter(parameter, change);
        }
        put!(self, "</tbody>\n</table>\n<p class=\"small\"></p>\n");
    }

    fn parameter(&mut self, parameter: &Parameter, change: &ParameterChange) {
        let is_default = parameter.is_default();
        let changed = *change != ParameterChange::None;
        let value = |text: String| {
            let suffix = if text.is_empty() {
                ""
            } else {
                &parameter.suffix
            };
            self.text(&join(&[text.as_str(), suffix], " "))
        };
        let mut row = format!(
            "<tr{}><td>{}",
            classes(changed, !is_default),
            escape(&parameter.name)
        );
        if parameter.read_only {
            let _ = write!(row, " <i>({})</i>", self.t.read_only);
        }
        let _ = write!(
            row,
            "</td><td{}>{}</td>",
            mark(changed),
            value(parameter.value_text())
        );
        if self.compared {
            let before = match change {
                ParameterChange::Changed(before) => value(before.clone()),
                ParameterChange::None => String::new(),
            };
            let _ = write!(row, "<td>{before}</td>");
        }
        let default = if is_default {
            String::new()
        } else {
            value(parameter.default_text())
        };
        put!(self, "{row}<td>{default}</td></tr>\n");
    }

    fn objects(&mut self, device: &Device, changes: &[ObjectChange]) {
        let t = self.t;
        put!(
            self,
            "<h3>{}</h3>\n<table class=\"list\">\n<thead><tr><th>{}</th><th>{}</th>\
             <th>{}</th><th>{}</th><th>{}</th>",
            t.objects,
            t.number,
            t.object,
            t.function,
            t.links,
            t.flags
        );
        if self.compared {
            put!(self, "<th>{}</th>", t.before);
        }
        put!(self, "</tr></thead>\n<tbody>\n");
        for (object, change) in device.objects.iter().zip(changes) {
            self.object(object, change, device.has_product_data);
        }
        put!(
            self,
            "</tbody>\n</table>\n<p class=\"small\">{}</p>\n",
            t.flags_note
        );
    }

    fn object(&mut self, object: &GroupObject, change: &ObjectChange, has_product_data: bool) {
        let not_default = !object.links.is_empty()
            || !object.description.is_empty()
            || object.flags != object.default_flags;
        let number = object.number.map(|n| n.to_string()).unwrap_or_default();
        let mut name = escape(&object.name);
        if !object.description.is_empty() {
            let _ = write!(name, "<br><i>{}</i>", escape(&object.description));
        }
        if object.number.is_none() && has_product_data {
            let _ = write!(name, " <i>({})</i>", self.t.hidden);
        }
        put!(
            self,
            "<tr{}><td>{number}</td><td{}>{name}</td><td>{}</td><td{}>{}</td><td{}>{}</td>",
            classes(!change.is_none(), not_default),
            mark(change.description.is_some()),
            escape(&object.function),
            mark(change.links.is_some()),
            self.links(&object.links),
            mark(change.flags.is_some()),
            self.flags(object.flags)
        );
        if self.compared {
            let mut before = Vec::new();
            if let Some(links) = &change.links {
                let links = if links.is_empty() {
                    format!("<i>{}</i>", self.t.no_links)
                } else {
                    self.links(links)
                };
                before.push(format!("{}: {links}", self.t.links));
            }
            if let Some(flags) = change.flags {
                before.push(format!("{}: {}", self.t.flags, self.flags(flags)));
            }
            if let Some(description) = &change.description {
                let description = self.text(description);
                before.push(format!("{}: {description}", self.t.description));
            }
            put!(self, "<td>{}</td>", before.join("<br>"));
        }
        put!(self, "</tr>\n");
    }

    fn links(&self, links: &[LinkedGroup]) -> String {
        let link = |link: &LinkedGroup| {
            let address = link.address.format(self.style);
            escape(&join(&[address.as_str(), &link.name], " "))
        };
        links.iter().map(link).collect::<Vec<_>>().join("<br>")
    }

    fn flags(&self, flags: Flags) -> String {
        [
            flags.communication,
            flags.read,
            flags.write,
            flags.transmit,
            flags.update,
            flags.read_on_init,
        ]
        .into_iter()
        .zip(self.t.flag_letters)
        .map(|(is_set, letter)| if is_set { letter } else { '–' })
        .collect()
    }
}

/// The classes that the filter looks for: changed, not default.
fn classes(changed: bool, not_default: bool) -> &'static str {
    match (changed, not_default) {
        (true, true) => " class=\"c n\"",
        (true, false) => " class=\"c\"",
        (false, true) => " class=\"n\"",
        (false, false) => "",
    }
}

/// Highlights the cell that has to be changed.
fn mark(changed: bool) -> &'static str {
    if changed { " class=\"m\"" } else { "" }
}

fn title(device: &Device) -> String {
    let name = if device.name.is_empty() {
        &device.product
    } else {
        &device.name
    };
    format!(
        "<b>{}</b> {}",
        escape(&device.address),
        escape(&join(&[name.as_str(), &device.description], " – "))
    )
}

/// Joins the parts that are not empty.
fn join(parts: &[impl AsRef<str>], separator: &str) -> String {
    let parts = parts.iter().map(AsRef::as_ref);
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    parts.join(separator)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}
