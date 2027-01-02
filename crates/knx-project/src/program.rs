//! Works out which settings and group objects of a device are visible.
//!
//! The application program of a product describes this in its `Dynamic` part:
//! a tree of pages in which `choose` and `when` show or hide entries depending
//! on the value of other parameters. Modules repeat a part of the tree, for
//! example once per channel.
//!
//! IDs are used without the leading ID of the application program.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::Error;
use crate::values::ValueType;
use crate::xml::Element;

/// Limits the work for one device, so that damaged product data cannot make
/// the program hang. Large real products need less than a tenth of this.
const MAX_STEPS: usize = 5_000_000;
const MAX_MODULE_DEPTH: usize = 8;
/// Entries can depend on others further down, so the tree is read again until
/// nothing changes any more.
const MAX_PASSES: usize = 50;

/// A visible setting of a device.
#[derive(Debug, Clone)]
pub struct Parameter {
    /// ID of the setting within the device.
    pub id: String,
    /// Names of the pages that lead to the setting in ETS.
    pub path: Vec<String>,
    /// ID of the page within the device. Unlike the names, it is unique.
    pub page_id: Option<String>,
    /// Headline above the setting within its page.
    pub heading: Option<String>,
    pub name: String,
    /// Unit or other text behind the value.
    pub suffix: String,
    /// As stored in the project.
    pub value: String,
    /// Value of a newly added device.
    pub default: String,
    /// ETS shows the setting but does not let the user change it.
    pub read_only: bool,
    pub(crate) kind: Arc<ValueKind>,
    pub(crate) value_type: Arc<ValueType>,
}

impl Parameter {
    /// The value as ETS shows it, for example the text of the chosen option.
    pub fn value_text(&self) -> String {
        self.kind.show(&self.value)
    }

    /// Another value of this setting, in the same form.
    pub(crate) fn show(&self, value: &str) -> String {
        self.kind.show(value)
    }

    pub fn default_text(&self) -> String {
        self.kind.show(&self.default)
    }

    /// The stored form of what a user typed: a value, or the text of a choice.
    /// `None` if the setting does not allow it.
    pub fn parse(&self, input: &str) -> Option<String> {
        self.value_type.parse(input, &self.kind)
    }

    /// Pairs of stored value and text, if the user picks one of several.
    pub fn choices(&self) -> Option<&[(String, String)]> {
        match &*self.kind {
            ValueKind::Choice(choices) => Some(choices),
            _ => None,
        }
    }

    /// Whether the setting is a check box, with the values 0 and 1.
    pub fn is_check_box(&self) -> bool {
        matches!(*self.kind, ValueKind::CheckBox)
    }

    /// The value without its unit, in a form that [`Self::parse`] takes.
    pub fn input_text(&self) -> String {
        match &*self.kind {
            ValueKind::Plain(_) => plain_number(&self.value),
            kind => kind.show(&self.value),
        }
    }

    /// Unit that belongs behind [`Self::input_text`]. Often empty.
    pub fn unit(&self) -> &'static str {
        match *self.kind {
            ValueKind::Plain(unit) => unit,
            _ => "",
        }
    }

    /// False if ETS does not let the user change the setting, or if the form of
    /// its value is not known.
    pub fn is_editable(&self) -> bool {
        !self.read_only
            && !matches!(
                *self.value_type,
                ValueType::None | ValueType::Unknown { .. }
            )
    }

    /// Range or choices, for example `5..90`. Empty if unknown.
    pub fn allowed(&self) -> String {
        self.value_type.describe(&self.kind)
    }

    /// How long a text may be.
    pub fn max_length(&self) -> Option<usize> {
        match *self.value_type {
            ValueType::Text { bits } => Some(bits / 8),
            _ => None,
        }
    }

    pub fn is_default(&self) -> bool {
        same_value(&self.value, &self.default)
    }
}

#[derive(Debug)]
pub(crate) enum ValueKind {
    /// Pairs of stored value and text.
    Choice(Vec<(String, String)>),
    CheckBox,
    /// A duration or time of day in units of so many milliseconds.
    Time(u64),
    Plain(&'static str),
    /// A label or picture without value.
    None,
}

impl ValueKind {
    pub fn show(&self, value: &str) -> String {
        match self {
            Self::Choice(choices) => choices
                .iter()
                .find(|(stored, _)| same_value(stored, value))
                .map_or_else(|| value.to_owned(), |(_, text)| text.clone()),
            Self::CheckBox if same_value(value, "0") => "☐".to_owned(),
            Self::CheckBox if same_value(value, "1") => "☑".to_owned(),
            Self::Time(unit) => {
                match value.parse::<u64>().ok().and_then(|v| v.checked_mul(*unit)) {
                    Some(total) => show_time(total),
                    None => value.to_owned(),
                }
            }
            Self::Plain(unit) if !unit.is_empty() => format!("{value} {unit}"),
            _ => plain_number(value),
        }
    }
}

/// ETS stores decimal numbers as `2.100000000000000E+001`.
fn plain_number(value: &str) -> String {
    let is_scientific = value.contains(['E', 'e']) && value.contains('.');
    match value.parse::<f64>() {
        Ok(number) if is_scientific && number.is_finite() => number.to_string(),
        _ => value.to_owned(),
    }
}

/// Writes milliseconds as `hh:mm:ss`.
fn show_time(total: u64) -> String {
    let seconds = total / 1000;
    let mut text = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if !total.is_multiple_of(1000) {
        text.push_str(&format!(".{:03}", total % 1000));
    }
    text
}

/// Numbers can be stored in several ways, such as `01` or `2.5E1`.
pub(crate) fn same_value(a: &str, b: &str) -> bool {
    a == b || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(a), Ok(b)) if a == b)
}

/// A group object that the settings make visible.
#[derive(Debug)]
pub(crate) struct VisibleObject<'a> {
    pub id: String,
    pub number: i64,
    pub name: String,
    pub function: String,
    /// Channel that contains the object.
    pub channel: Option<String>,
    pub reference: &'a Element,
    pub base: &'a Element,
}

#[derive(Debug, Default)]
pub(crate) struct Visible<'a> {
    pub parameters: Vec<Parameter>,
    pub objects: Vec<VisibleObject<'a>>,
    /// Value of every parameter that a visible part of the tree refers to, by
    /// ID of the parameter in the device. Includes those that ETS never shows.
    pub values: HashMap<String, String>,
    pub modules: Vec<ModuleInstance>,
    /// Result of every visible `Assign` by ID of its target, in tree order.
    pub assignments: Vec<(String, String)>,
    /// Results that take effect because the project stores no value.
    pub assigned: HashMap<String, String>,
}

/// A module that is in use, with the result of its arguments.
#[derive(Debug, Clone)]
pub(crate) struct ModuleInstance {
    /// ID of the definition, for example `MD-1`.
    pub definition: String,
    /// ID in the device, for example `MD-1_M-2_MI-1`.
    pub instance: String,
    /// Arguments by their ID in the definition.
    pub arguments: HashMap<String, String>,
}

/// The settings that a project stores for one device.
#[derive(Debug, Default, Clone)]
pub(crate) struct Stored {
    /// Values by ID of the parameter.
    pub values: HashMap<String, String>,
    /// IDs of the module instances.
    pub modules: Vec<String>,
}

pub(crate) struct Program<'a> {
    id: String,
    root: &'a Element,
    elements: HashMap<&'a str, &'a Element>,
    /// Translated texts by element ID and attribute.
    translations: HashMap<(&'a str, &'a str), &'a str>,
    kinds: HashMap<&'a str, Arc<ValueKind>>,
    value_types: HashMap<&'a str, Arc<ValueType>>,
    /// IDs of the parameters that have a place in the tree, visible or not.
    /// Places below a condition on the same parameter are left out.
    placed: HashSet<&'a str>,
}

impl<'a> Program<'a> {
    /// `document` is the root of the file that contains the program `id`.
    pub fn new(document: &'a Element, id: &str, language: &str) -> Option<Self> {
        let root = descend(document, &|e| {
            e.name == "ApplicationProgram" && e.attribute("Id") == Some(id)
        })?;
        let mut this = Self {
            id: id.to_owned(),
            root,
            elements: HashMap::new(),
            translations: HashMap::new(),
            kinds: HashMap::new(),
            value_types: HashMap::new(),
            placed: HashSet::new(),
        };
        this.index(root);
        for (key, text) in translations(document, language) {
            this.translations.insert((short(id, key.0), key.1), text);
        }
        let mut dynamics = Vec::new();
        collect(root, "Dynamic", &mut dynamics);
        let mut placed = HashSet::new();
        for dynamic in dynamics {
            this.find_places(dynamic, &mut Vec::new(), &mut placed);
        }
        this.placed = placed;
        let types = this
            .elements
            .iter()
            .filter(|(_, e)| e.name == "ParameterType");
        this.kinds = types
            .map(|(key, element)| (*key, Arc::new(this.kind(element))))
            .collect();
        let types = this
            .elements
            .iter()
            .filter(|(_, e)| e.name == "ParameterType");
        this.value_types = types
            .map(|(key, element)| (*key, Arc::new(ValueType::read(element))))
            .collect();
        Some(this)
    }

    pub fn name(&self) -> &str {
        self.text(self.root, "Name").unwrap_or_default()
    }

    /// For example `MV-0705`.
    pub fn system_type(&self) -> Option<&'a str> {
        self.root.attribute("MaskVersion")
    }

    pub fn version(&self) -> Option<u32> {
        self.root.attribute("ApplicationVersion")?.parse().ok()
    }

    /// Shortens an ID of this program.
    pub fn short<'b>(&self, id: &'b str) -> &'b str {
        short(&self.id, id)
    }

    fn index(&mut self, element: &'a Element) {
        if let Some(id) = element.attribute("Id") {
            self.elements.insert(short(&self.id, id), element);
        }
        for child in element.elements() {
            self.index(child);
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn root(&self) -> &'a Element {
        self.root
    }

    pub fn value_type(&self, parameter: &Element) -> Option<&Arc<ValueType>> {
        let id = parameter.attribute("ParameterType")?;
        self.value_types.get(self.short(id))
    }

    /// The ID of the parameter behind the ID of a reference to it.
    fn parameter_id(&self, reference_id: Option<&str>) -> Option<&'a str> {
        let id = self.get(reference_id?)?.attribute("RefId")?;
        Some(short(&self.id, id))
    }

    /// `conditions` holds the parameters of the conditions around `element`.
    fn find_places(
        &self,
        element: &'a Element,
        conditions: &mut Vec<&'a str>,
        placed: &mut HashSet<&'a str>,
    ) {
        for child in element.elements() {
            let condition = match child.name.as_str() {
                "choose" => self.parameter_id(child.attribute("ParamRefId")),
                "ParameterRefRef" => {
                    let id = self.parameter_id(child.attribute("RefId"));
                    placed.extend(id.filter(|id| !conditions.contains(id)));
                    None
                }
                _ => None,
            };
            conditions.extend(condition);
            self.find_places(child, conditions, placed);
            if condition.is_some() {
                conditions.pop();
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&'a Element> {
        self.elements.get(self.short(id)).copied()
    }

    /// The element that a `…Ref` element points to.
    fn base(&self, reference: &Element) -> Option<&'a Element> {
        self.get(reference.attribute("RefId")?)
    }

    /// The reference and the group object or parameter behind an ID in a
    /// device. That ID also names the module instances: `MD-2_M-1_MI-3_O-2-1_R-1`
    /// is `MD-2_O-2-1_R-1` in the program.
    pub fn reference(&self, id: &str) -> Option<(&'a Element, &'a Element)> {
        let mut parts: Vec<_> = id
            .split('_')
            .filter(|part| !part.starts_with("M-") && !part.starts_with("MI-"))
            .collect();
        parts.dedup();
        let reference = self.get(&parts.join("_"))?;
        Some((reference, self.base(reference)?))
    }

    pub fn text(&self, element: &'a Element, attribute: &'static str) -> Option<&'a str> {
        let id = element.attribute("Id").map(|id| self.short(id));
        id.and_then(|id| self.translations.get(&(id, attribute)).copied())
            .or_else(|| element.attribute(attribute))
    }

    fn kind(&self, parameter_type: &'a Element) -> ValueKind {
        let Some(element) = parameter_type.elements().next() else {
            return ValueKind::Plain("");
        };
        match element.name.as_str() {
            "TypeRestriction" => ValueKind::Choice(
                element
                    .elements()
                    .filter(|e| e.name == "Enumeration")
                    .filter_map(|e| {
                        let text = self.text(e, "Text")?;
                        Some((e.attribute("Value")?.to_owned(), text.to_owned()))
                    })
                    .collect(),
            ),
            "TypeNumber" if element.attribute("UIHint") == Some("CheckBox") => ValueKind::CheckBox,
            "TypeTime" => match element.attribute("Unit") {
                Some("Milliseconds") => ValueKind::Time(1),
                Some("TenMilliseconds") => ValueKind::Time(10),
                Some("HundredMilliseconds") => ValueKind::Time(100),
                Some("Seconds") => ValueKind::Time(1000),
                Some("TenSeconds") => ValueKind::Time(10_000),
                Some("HundredSeconds") => ValueKind::Time(100_000),
                Some("Minutes") => ValueKind::Time(60_000),
                Some("Hours") => ValueKind::Time(3_600_000),
                // Packed units: how ETS stores them has not been checked.
                _ => ValueKind::Plain("(ETS)"),
            },
            "TypeNone" | "TypePicture" => ValueKind::None,
            _ => ValueKind::Plain(""),
        }
    }

    pub fn evaluate(&self, stored: &Stored) -> Result<Visible<'a>, Error> {
        let mut assigned = HashMap::new();
        let mut before = HashMap::new();
        let mut targets = HashMap::new();
        let mut titles = HashMap::new();
        for pass in 1.. {
            let mut run = Run {
                program: self,
                stored,
                assigned: std::mem::take(&mut assigned),
                changed: false,
                before: &before,
                targets_before: &targets,
                targets: HashMap::new(),
                titles: &titles,
                renamed: HashMap::new(),
                is_first: pass == 1,
                active: HashMap::new(),
                scopes: Vec::new(),
                allocated: HashMap::new(),
                seen: HashSet::new(),
                steps: 0,
                visible: Visible::default(),
            };
            for dynamic in self.root.elements().filter(|e| e.name == "Dynamic") {
                run.children(dynamic, &mut Place::default(), &[])?;
            }
            // Conditions that contradict each other never settle.
            let is_settled = !run.changed
                && run.active == before
                && run.targets == targets
                && run.renamed == titles;
            if pass == MAX_PASSES || is_settled {
                // ETS writes the result of an assignment to the device, also if
                // the setting is not in the visible part of the tree.
                for (key, (_, value)) in run.targets {
                    run.visible.values.entry(key).or_insert(value);
                }
                run.visible.assigned = run.assigned;
                return Ok(run.visible);
            }
            (assigned, before, targets, titles) =
                (run.assigned, run.active, run.targets, run.renamed);
        }
        unreachable!("the last pass returns")
    }
}

/// Translations of all elements in the file by ID and attribute.
pub(crate) fn translations<'a>(
    document: &'a Element,
    language: &str,
) -> Vec<((&'a str, &'a str), &'a str)> {
    let mut found = Vec::new();
    collect(document, "Language", &mut found);
    found
        .into_iter()
        .filter(|e| {
            let code = e.attribute("Identifier").unwrap_or_default();
            code.split('-').next() == Some(language)
        })
        .flat_map(Element::elements)
        .flat_map(Element::elements)
        .filter_map(|element| Some((element.attribute("RefId")?, element)))
        .flat_map(|(id, element)| {
            element.elements().filter_map(move |translation| {
                let attribute = translation.attribute("AttributeName")?;
                Some(((id, attribute), translation.attribute("Text")?))
            })
        })
        .collect()
}

pub(crate) fn collect<'a>(element: &'a Element, name: &str, found: &mut Vec<&'a Element>) {
    for child in element.elements() {
        if child.name == name {
            found.push(child);
        }
        collect(child, name, found);
    }
}

fn descend<'a>(element: &'a Element, test: &dyn Fn(&Element) -> bool) -> Option<&'a Element> {
    if test(element) {
        return Some(element);
    }
    element.elements().find_map(|child| descend(child, test))
}

fn short<'b>(program: &str, id: &'b str) -> &'b str {
    id.strip_prefix(program)
        .and_then(|rest| rest.strip_prefix('_'))
        .unwrap_or(id)
}

/// One module instance that is being read.
struct Scope {
    /// ID of the module definition, for example `MD-4` or `MD-4_SM-1`.
    definition: String,
    /// ID of the instance, for example `MD-4_M-15_MI-1`.
    instance: String,
    /// Arguments by their ID in the definition.
    arguments: HashMap<String, String>,
}

/// Where in the page tree the reading stands.
#[derive(Default, Clone)]
struct Place<'a> {
    path: Vec<String>,
    page: Option<String>,
    heading: Option<String>,
    /// Page or table that contains the entry.
    block: Option<&'a Element>,
    /// ID in this device of the innermost channel.
    channel: Option<String>,
    hidden: bool,
    read_only: bool,
}

struct Run<'p, 'a> {
    program: &'p Program<'a>,
    stored: &'p Stored,
    assigned: HashMap<String, String>,
    changed: bool,
    /// Which reference to a parameter is in the visible part of the tree, by
    /// ID of the parameter. `before` is the result of the pass before.
    before: &'p HashMap<String, &'a str>,
    /// The reference that a visible `Assign` gives a value, and that value, by
    /// ID of the parameter. `targets_before` is the result of the pass before.
    targets: HashMap<String, (&'a str, String)>,
    targets_before: &'p HashMap<String, (&'a str, String)>,
    is_first: bool,
    /// Titles that replace the usual ones, by ID of the page. `titles` is the
    /// result of the pass before.
    titles: &'p HashMap<String, String>,
    renamed: HashMap<String, String>,
    active: HashMap<String, &'a str>,
    scopes: Vec<Scope>,
    allocated: HashMap<String, i64>,
    seen: HashSet<String>,
    steps: usize,
    visible: Visible<'a>,
}

impl<'a> Run<'_, 'a> {
    fn children(
        &mut self,
        parent: &'a Element,
        place: &mut Place<'a>,
        repeats: &[u32],
    ) -> Result<(), Error> {
        for element in parent.elements() {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err(self.too_complex());
            }
            match element.name.as_str() {
                "ParameterRefRef" => self.parameter(element, place),
                "ComObjectRefRef" => self.object(element, place),
                "ParameterSeparator" => {
                    if element.attribute("UIHint") == Some("Headline") {
                        let text = self.program.text(element, "Text").unwrap_or_default();
                        let text = one_line(&self.fill(text, None));
                        place.heading = Some(text).filter(|text| !text.is_empty());
                    }
                }
                "Assign" => self.assign(element),
                "Rename" => {
                    if let (Some(id), Some(text)) = (
                        element.attribute("RefId"),
                        self.program.text(element, "Text"),
                    ) {
                        self.renamed.insert(self.key(id), text.to_owned());
                    }
                }
                "choose" => self.choose(element, place, repeats)?,
                "Channel" | "ParameterBlock" => self.page(element, place, repeats)?,
                "Repeat" => {
                    let limit = number(element.attribute("Count"));
                    let wanted = element
                        .attribute("ParameterRefId")
                        .and_then(|id| self.value(id))
                        .map(|value| number(Some(&value)).unwrap_or(0));
                    let count = match (wanted, limit) {
                        (Some(wanted), Some(limit)) if limit > 0 => wanted.min(limit),
                        (wanted, limit) => wanted.or(limit).unwrap_or(0),
                    };
                    for index in 1..=u32::try_from(count).unwrap_or(0) {
                        self.steps += 1;
                        if self.steps > MAX_STEPS {
                            return Err(self.too_complex());
                        }
                        let repeats = [repeats, &[index]].concat();
                        self.children(element, place, &repeats)?;
                    }
                }
                "Module" => self.module(element, place, repeats)?,
                "ChannelIndependentBlock" => self.children(element, place, repeats)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn too_complex(&self) -> Error {
        Error::ProductTooComplex(self.program.id.clone())
    }

    /// ID in this device of an element in the current module.
    fn key(&self, id: &str) -> String {
        let id = self.program.short(id);
        for scope in self.scopes.iter().rev() {
            let inside = id.strip_prefix(scope.definition.as_str());
            if inside.is_some_and(|rest| rest.starts_with('_')) {
                // The ID of an instance replaces `MD-x`; `SM-x` stays.
                let rest = id.split_once('_').map_or("", |(_, rest)| rest);
                return format!("{}_{rest}", scope.instance);
            }
        }
        id.to_owned()
    }

    /// Several references can stand for one parameter, for example one that the
    /// user can set and one with a fixed value. The visible one counts.
    fn value(&self, reference_id: &str) -> Option<String> {
        let parameter = self.program.get(reference_id)?.attribute("RefId")?;
        let active = self.active_reference(parameter);
        self.own_value(active.unwrap_or(reference_id))
    }

    /// The reference to the parameter that is in the visible part of the tree, or
    /// else the one that gets a value there.
    fn active_reference(&self, parameter_id: &str) -> Option<&'a str> {
        let key = self.key(parameter_id);
        let target = || self.targets_before.get(&key).map(|(id, _)| *id);
        self.before.get(&key).copied().or_else(target)
    }

    fn own_value(&self, reference_id: &str) -> Option<String> {
        let key = self.key(reference_id);
        if let Some(value) = self.stored.values.get(&key) {
            return Some(value.clone());
        }
        if let Some(value) = self.assigned.get(&key) {
            return Some(value.clone());
        }
        let reference = self.program.get(reference_id)?;
        self.default(reference).map(str::to_owned)
    }

    fn default(&self, reference: &'a Element) -> Option<&'a str> {
        reference
            .attribute("Value")
            .or_else(|| self.program.base(reference)?.attribute("Value"))
    }

    fn kind_of(&self, base: &Element) -> Arc<ValueKind> {
        base.attribute("ParameterType")
            .and_then(|id| self.program.kinds.get(self.program.short(id)))
            .cloned()
            .unwrap_or_else(|| Arc::new(ValueKind::Plain("")))
    }

    fn value_text(&self, reference_id: &str) -> Option<String> {
        let base = self.program.base(self.program.get(reference_id)?)?;
        Some(self.kind_of(base).show(&self.value(reference_id)?))
    }

    /// Replaces `{{Name}}` by an argument of the module, and `{{0}}` or
    /// `{{0:text if empty}}` by the value of the parameter `parameter_id`.
    fn fill(&self, text: &str, parameter_id: Option<&str>) -> String {
        let mut text = text.to_owned();
        // Working backwards handles one placeholder inside another.
        let mut end = text.len();
        while let Some(start) = text[..end].rfind("{{") {
            end = start;
            let Some(length) = text[start + 2..].find("}}") else {
                continue;
            };
            let name = &text[start + 2..start + 2 + length];
            let (name, fallback) = name.split_once(':').unwrap_or((name, ""));
            let value = if name == "0" {
                parameter_id
                    .and_then(|id| self.value_text(id))
                    .filter(|value| !value.is_empty())
            } else {
                self.argument(name)
            };
            let value = value.unwrap_or_else(|| fallback.to_owned());
            text.replace_range(start..start + length + 4, &value);
        }
        text
    }

    fn argument(&self, name: &str) -> Option<String> {
        self.scopes.iter().rev().find_map(|scope| {
            scope.arguments.iter().find_map(|(id, value)| {
                let argument = self.program.get(id)?;
                (argument.attribute("Name") == Some(name)).then(|| value.clone())
            })
        })
    }

    fn argument_number(&self, id: &str) -> i64 {
        let id = self.program.short(id);
        let mut scopes = self.scopes.iter().rev();
        let value = scopes.find_map(|scope| scope.arguments.get(id));
        number(value.map(String::as_str)).unwrap_or(0)
    }

    /// An attribute of a reference, or else of the element it points to.
    fn inherited(
        &self,
        reference: &'a Element,
        base: &'a Element,
        attribute: &'static str,
    ) -> &'a str {
        self.program
            .text(reference, attribute)
            .or_else(|| self.program.text(base, attribute))
            .unwrap_or_default()
    }

    fn parameter(&mut self, element: &'a Element, place: &Place<'a>) {
        let Some(id) = element.attribute("RefId") else {
            return;
        };
        let Some(reference) = self.program.get(id) else {
            return;
        };
        let Some(base) = self.program.base(reference) else {
            return;
        };
        if let Some(parameter) = reference.attribute("RefId") {
            let key = self.key(parameter);
            if let Some(value) = self.own_value(id) {
                self.visible.values.entry(key.clone()).or_insert(value);
            }
            self.active.entry(key).or_insert(id);
        }
        let access = reference
            .attribute("Access")
            .or_else(|| base.attribute("Access"));
        let kind = self.kind_of(base);
        if place.hidden || access == Some("None") || matches!(*kind, ValueKind::None) {
            return;
        }
        let key = self.key(id);
        if !self.seen.insert(key.clone()) {
            return;
        }
        let mut name = one_line(&self.fill(self.inherited(reference, base, "Text"), None));
        if let Some(cell) = self.cell_name(element, place)
            && (name.is_empty() || is_table(place.block))
        {
            name = cell;
        }
        if name.is_empty() {
            name = base.attribute("Name").unwrap_or(&key).to_owned();
        }
        let default = self.default(reference).unwrap_or_default().to_owned();
        self.visible.parameters.push(Parameter {
            path: place.path.clone(),
            page_id: place.page.clone(),
            heading: place.heading.clone(),
            name,
            suffix: self
                .inherited(reference, base, "SuffixText")
                .trim()
                .to_owned(),
            value: self.own_value(id).unwrap_or_default(),
            default,
            read_only: place.read_only || access == Some("Read"),
            kind,
            value_type: self
                .program
                .value_type(base)
                .cloned()
                .unwrap_or_else(|| Arc::new(ValueType::None)),
            id: key,
        });
    }

    /// In a table, ETS shows the names of the row and the column. In a grid,
    /// the text next to the setting is an entry of its own.
    fn cell_name(&self, element: &Element, place: &Place<'a>) -> Option<String> {
        let block = place.block?;
        let (row, column) = element.attribute("Cell")?.split_once(',')?;
        if is_table(Some(block)) {
            let title = |list: &str, index: &str| -> Option<String> {
                let list = block.elements().find(|e| e.name == list)?;
                let index = index.trim().parse::<usize>().ok()?.checked_sub(1)?;
                let text = self.program.text(list.elements().nth(index)?, "Text")?;
                Some(one_line(&self.fill(text, None))).filter(|text| !text.is_empty())
            };
            let titles: Vec<_> = [title("Rows", row), title("Columns", column)]
                .into_iter()
                .flatten()
                .collect();
            return Some(titles.join(" · ")).filter(|text| !text.is_empty());
        }
        let mut separators = Vec::new();
        collect(block, "ParameterSeparator", &mut separators);
        separators
            .into_iter()
            .filter(|e| {
                let cell = e.attribute("Cell").and_then(|cell| cell.split_once(','));
                cell.is_some_and(|(other, _)| other == row)
            })
            .filter_map(|e| self.program.text(e, "Text"))
            .map(|text| one_line(&self.fill(text, None)))
            .find(|text| !text.is_empty())
    }

    fn object(&mut self, element: &'a Element, place: &Place<'a>) {
        let Some(id) = element.attribute("RefId") else {
            return;
        };
        let Some(reference) = self.program.get(id) else {
            return;
        };
        let Some(base) = self.program.base(reference) else {
            return;
        };
        let key = self.key(id);
        if !self.seen.insert(key.clone()) {
            return;
        }
        let parameter = reference
            .attribute("TextParameterRefId")
            .or_else(|| base.attribute("TextParameterRefId"));
        let text =
            |attribute| one_line(&self.fill(self.inherited(reference, base, attribute), parameter));
        let offset = base
            .attribute("BaseNumber")
            .map_or(0, |id| self.argument_number(id));
        let object = VisibleObject {
            id: key,
            number: number(base.attribute("Number")).unwrap_or(0) + offset,
            name: text("Text"),
            function: text("FunctionText"),
            channel: place.channel.clone(),
            reference,
            base,
        };
        self.visible.objects.push(object);
    }

    fn assign(&mut self, element: &'a Element) {
        let Some(target) = element.attribute("TargetParamRefRef") else {
            return;
        };
        let value = match element.attribute("SourceParamRefRef") {
            Some(source) => self.value(source),
            None => element.attribute("Value").map(str::to_owned),
        };
        let key = self.key(target);
        let Some(value) = value else {
            return;
        };
        self.visible.assignments.push((key.clone(), value.clone()));
        let reference = self.program.get(target);
        if let Some(parameter) = reference.and_then(|e| e.attribute("RefId")) {
            // As for the setting itself, a stored value counts first.
            let own = self.stored.values.get(&key).unwrap_or(&value).clone();
            let parameter = self.key(parameter);
            self.targets.entry(parameter).or_insert((target, own));
        }
        // ETS has stored the result of the assignments it carried out.
        if !self.stored.values.contains_key(&key) && self.own_value(target).as_ref() != Some(&value)
        {
            self.assigned.insert(key, value);
            self.changed = true;
        }
    }

    /// ETS ignores conditions on a parameter whose places in the tree are all
    /// hidden. This follows from the group objects that ETS lists in projects.
    /// A place where the parameter gets a value counts too: the memory of a real
    /// push button that ETS had programmed shows this.
    /// A parameter counts with its value if it has no place at all, or only
    /// below a condition on itself. One without access counts as visible.
    fn choose(
        &mut self,
        element: &'a Element,
        place: &mut Place<'a>,
        repeats: &[u32],
    ) -> Result<(), Error> {
        let Some(id) = element.attribute("ParamRefId") else {
            return Ok(());
        };
        let parameter = self.program.parameter_id(Some(id));
        let is_hidden = parameter.is_some_and(|id| {
            !self.is_first
                && self.program.placed.contains(id)
                && self.active_reference(id).is_none()
        });
        if is_hidden {
            return Ok(());
        }
        let value = self.value(id).unwrap_or_default();
        let whens = || element.elements().filter(|e| e.name == "when");
        let mut matched = false;
        for when in whens() {
            if when
                .attribute("test")
                .is_some_and(|test| passes(test, &value))
            {
                matched = true;
                self.children(when, place, repeats)?;
            }
        }
        if !matched {
            for when in whens().filter(|e| is_true(e.attribute("default"))) {
                self.children(when, place, repeats)?;
            }
        }
        Ok(())
    }

    fn page(
        &mut self,
        element: &'a Element,
        place: &Place<'a>,
        repeats: &[u32],
    ) -> Result<(), Error> {
        let mut inner = place.clone();
        match element.attribute("Access") {
            Some("None") => inner.hidden = true,
            // On a page, this is only about its title: ETS still lets the user
            // change the settings on it.
            Some("Read") if element.name != "ParameterBlock" => inner.read_only = true,
            _ => {}
        }
        if element.name == "ParameterBlock" {
            inner.block = Some(element);
        } else if let Some(id) = element.attribute("Id") {
            inner.channel = Some(self.key(id));
        }
        if !is_true(element.attribute("Inline")) {
            let new = element.attribute("Id").and_then(|id| {
                let title = self.titles.get(&self.key(id))?;
                Some(title.as_str())
            });
            let label = new.or_else(|| self.program.text(element, "Text"));
            let label = label.or_else(|| {
                let reference = self.program.get(element.attribute("ParamRefId")?)?;
                let base = self.program.base(reference)?;
                Some(self.inherited(reference, base, "Text"))
            });
            let label = self.fill(
                label.unwrap_or_default(),
                element.attribute("TextParameterRefId"),
            );
            let label = one_line(&label);
            inner.heading = None;
            inner.page = element.attribute("Id").map(|id| self.key(id));
            // A page often repeats the name of its channel.
            if !label.is_empty() && inner.path.last() != Some(&label) {
                inner.path.push(label);
            }
        }
        self.children(element, &mut inner, repeats)
    }

    fn module(
        &mut self,
        element: &'a Element,
        place: &Place<'a>,
        repeats: &[u32],
    ) -> Result<(), Error> {
        let (Some(id), Some(definition)) = (element.attribute("Id"), self.program.base(element))
        else {
            return Ok(());
        };
        if self.scopes.len() >= MAX_MODULE_DEPTH {
            return Err(self.too_complex());
        }
        let instance = self.instance(&self.key(id), repeats);
        let mut arguments = HashMap::new();
        for argument in element.elements() {
            if let Some(name) = argument.attribute("RefId") {
                let value = self.argument_value(argument, name);
                arguments.insert(self.program.short(name).to_owned(), value);
            }
        }
        let definition_id = definition.attribute("Id").unwrap_or_default();
        let definition_id = self.program.short(definition_id).to_owned();
        self.visible.modules.push(ModuleInstance {
            definition: definition_id.clone(),
            instance: instance.clone(),
            arguments: arguments.clone(),
        });
        self.scopes.push(Scope {
            definition: definition_id,
            instance,
            arguments,
        });
        for dynamic in definition.elements().filter(|e| e.name == "Dynamic") {
            self.children(dynamic, &mut place.clone(), &[])?;
        }
        self.scopes.pop();
        Ok(())
    }

    /// The instances of a module end with their number, `…_MI-3`. Within
    /// another module, ETS writes more numbers in front of it: `…_MI-2-1-3`.
    fn instance(&self, module: &str, repeats: &[u32]) -> String {
        let prefix = format!("{module}_MI-");
        let numbers: Vec<String> = repeats.iter().map(u32::to_string).collect();
        let numbers = if numbers.is_empty() {
            "1".to_owned()
        } else {
            numbers.join("-")
        };
        let nested = format!("-{numbers}");
        self.stored
            .modules
            .iter()
            .find(|id| {
                id.strip_prefix(&prefix).is_some_and(|rest| {
                    !rest.contains('_') && (rest == numbers || rest.ends_with(&nested))
                })
            })
            .cloned()
            .unwrap_or_else(|| format!("{prefix}{numbers}"))
    }

    fn argument_value(&mut self, argument: &'a Element, definition_id: &str) -> String {
        let own = match argument.attribute("AllocatorRefId") {
            Some(allocator_id) => {
                let start = self.program.get(allocator_id);
                let start = number(start.and_then(|e| e.attribute("Start"))).unwrap_or(0);
                let definition = self.program.get(definition_id);
                let size = definition.and_then(|e| e.attribute("Allocates"));
                let key = self.key(allocator_id);
                let next = self.allocated.entry(key).or_insert(start);
                let value = *next;
                *next = next.saturating_add(number(size).unwrap_or(1));
                value.to_string()
            }
            None => self
                .program
                .text(argument, "Value")
                .unwrap_or_default()
                .to_owned(),
        };
        match argument.attribute("BaseValue") {
            Some(base) => {
                let own = number(Some(&own)).unwrap_or(0);
                own.saturating_add(self.argument_number(base)).to_string()
            }
            None => own,
        }
    }
}

fn is_table(block: Option<&Element>) -> bool {
    block.is_some_and(|block| block.attribute("Layout") == Some("Table"))
}

fn is_true(value: Option<&str>) -> bool {
    matches!(value, Some("true" | "1"))
}

/// Keeps numbers small enough that sums cannot overflow.
fn number(value: Option<&str>) -> Option<i64> {
    value?.trim().parse::<i32>().ok().map(i64::from)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A test is a list of values, or of comparisons such as `>3` and `!=0`. One of
/// them has to match.
fn passes(test: &str, value: &str) -> bool {
    test.split_whitespace().any(|part| {
        for (sign, check) in [
            ("!=", (|a, b| a != b) as fn(f64, f64) -> bool),
            ("<=", |a, b| a <= b),
            (">=", |a, b| a >= b),
            ("<", |a, b| a < b),
            (">", |a, b| a > b),
            ("=", |a, b| a == b),
        ] {
            if let Some(limit) = part.strip_prefix(sign) {
                return match (value.parse(), limit.parse()) {
                    (Ok(value), Ok(limit)) => check(value, limit),
                    _ => (sign == "!=") != (value == limit),
                };
            }
        }
        same_value(part, value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_of_conditions() {
        for (test, value) in [
            ("1 129 65", "65"),
            (">3", "4"),
            ("<=3", "3"),
            ("!=0", "1"),
            ("01", "1"),
            ("=2", "2"),
            ("a", "a"),
            ("!=a", "b"),
        ] {
            assert!(passes(test, value), "{test} {value}");
        }
        for (test, value) in [
            ("1 2", "3"),
            (">3", "3"),
            ("!=0", "0"),
            (">1", ""),
            ("", ""),
        ] {
            assert!(!passes(test, value), "{test} {value}");
        }
    }

    #[test]
    fn values_are_shown_like_in_ets() {
        assert_eq!(ValueKind::Time(60_000).show("90"), "01:30:00");
        assert_eq!(ValueKind::Time(1).show("1500"), "00:00:01.500");
        assert_eq!(ValueKind::Time(1).show("-1"), "-1");
        assert_eq!(ValueKind::CheckBox.show("1"), "☑");
        let choice = ValueKind::Choice(vec![("1".into(), "An".into())]);
        assert_eq!(choice.show("1"), "An");
        assert_eq!(choice.show("7"), "7");
        let plain = ValueKind::Plain("");
        assert_eq!(plain.show("2.150000000000000E+001"), "21.5");
        assert_eq!(plain.show("Raum 1.OG"), "Raum 1.OG");
    }
}
