//! Works out which bytes the settings of a device take in its memory.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::coupler::{self, FilterTable};
use crate::devices::stored;
use crate::groups::find_mut;
use crate::program::{Program, Visible};
use crate::tables::{self, Tables};
use crate::xml::Element;
use crate::{Device, Error, ProjectFile};

/// What programming needs to know about a device.
#[derive(Debug, Clone)]
pub struct DeviceImage {
    /// Individual address such as `1.1.5`.
    pub address: String,
    /// System type of the device, for example `0x0701`.
    pub mask_version: u16,
    pub manufacturer: u16,
    /// The one that has developed the application, if another one sells it.
    pub original_manufacturer: Option<u16>,
    pub application_number: u16,
    pub application_version: u8,
    /// Kind of the physical external interface that the product needs.
    pub pei_type: u8,
    /// `ProductProcedure`, `MergedProcedure` or `DefaultProcedure`.
    pub load_procedure_style: String,
    /// ETS uses the extended memory services for the product.
    pub has_extended_memory: bool,
    /// How many group addresses fit into the device, if the product says so.
    pub max_group_addresses: Option<usize>,
    /// Steps of the product's load procedures, as XML element names with their
    /// attributes. For products whose steps are merged with those of the system
    /// type, a `LoadProcedure` comes before the steps of each place.
    pub load_steps: Vec<(String, Vec<(String, String)>)>,
    pub segments: Vec<Segment>,
    /// Settings that could not be placed, with the reason.
    pub problems: Vec<String>,
    /// Settings that are a property of the device instead of memory.
    pub properties: Vec<PropertySetting>,
    /// Settings of a coupler, which are parts of properties of an object that only
    /// its type names.
    pub typed_properties: Vec<TypedProperty>,
    pub filter_table: Option<FilterTable>,
    /// A coupler of the system type 0x0912 has its settings in properties.
    pub has_new_coupler_style: bool,
    /// The group objects and their links, or the reason why their form in the
    /// memory is unknown.
    pub tables: Result<Tables, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    /// Starts at this address.
    Absolute(u32),
    /// The device decides about the address. The number is the load state
    /// machine that the memory belongs to.
    Relative(u8),
}

impl SegmentKind {
    /// Where the memory starts. If the device decides about that, the number of
    /// its object is in the highest 8 bits, and the rest counts from the start of
    /// what belongs to that object.
    pub fn start(self) -> u32 {
        match self {
            Self::Absolute(start) => start,
            Self::Relative(object) => u32::from(object) << 24,
        }
    }
}

/// A property with settings of a coupler in some of its bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedProperty {
    pub object_type: u8,
    pub id: u8,
    pub data: Vec<u8>,
    /// The bits that settings in use have a value for.
    pub mask: Vec<u8>,
}

impl TypedProperty {
    /// Puts a value into the next bits after `offset`, counted from the highest
    /// one of each byte.
    fn write(&mut self, offset: usize, bits: usize, value: &[u8]) {
        let size = (offset + bits).div_ceil(8);
        if self.data.len() < size {
            self.data.resize(size, 0);
            self.mask.resize(size, 0);
        }
        write_bits(&mut self.data, offset, bits, value);
        mark(&mut self.mask, offset, bits);
    }
}

/// A setting that the device has as a property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertySetting {
    /// ID of the parameter in the device, for example `P-212`.
    pub id: String,
    /// Index of the object and ID of the property, if both are fixed.
    pub place: Option<(u8, u8)>,
    /// `None` if the stored form of the value is unknown.
    pub value: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct Segment {
    pub id: String,
    pub kind: SegmentKind,
    pub data: Vec<u8>,
    /// Bits of `data` that a new device gets. The product says nothing about the
    /// others.
    pub defined: Vec<u8>,
    /// Bits that belong to settings, in the layout of `data`. Other bits are
    /// fixed data of the product, or tables that are not calculated here.
    pub settings: Vec<u8>,
    /// Bits of `settings` that belong to no setting that ETS shows now.
    pub hidden: Vec<u8>,
    /// The settings that ETS does not show now.
    pub hidden_settings: Vec<HiddenSetting>,
}

/// A setting that has a place in the memory, but that ETS does not show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenSetting {
    /// ID of the parameter in the device, for example `P-269`.
    pub id: String,
    /// In bits from the start of the segment.
    pub bit_offset: usize,
    pub bits: usize,
    /// The product still gives it a value. Otherwise, the memory has the fixed
    /// data of the product or the default of the setting.
    pub is_in_use: bool,
}

/// Where a setting is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub segment_id: String,
    /// In bits from the start of the segment.
    pub bit_offset: usize,
    pub bits: usize,
}

impl ProjectFile {
    /// Calculates the memory for the settings as they are in the project now.
    pub fn device_image(&self, device_id: &str) -> Result<DeviceImage, Error> {
        let device = self.device(device_id, "en")?;
        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, "en")
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(device_id)?;
        let visible = program.evaluate(&stored(&element, Some(&program)))?;
        let mut image = build(&device, &element, &program, &visible)?;
        image.filter_table = device.filter_table;
        Ok(image)
    }

    /// The place of one setting in the memory of the device. `None` if it is
    /// not stored in memory.
    pub fn parameter_location(
        &self,
        device_id: &str,
        parameter_id: &str,
    ) -> Result<Option<Location>, Error> {
        let device = self.device(device_id, "en")?;
        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, "en")
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(device_id)?;
        let visible = program.evaluate(&stored(&element, Some(&program)))?;
        // The ID of the parameter is that of the reference without `_R-1`.
        let key = parameter_id
            .rsplit_once('_')
            .map_or(parameter_id, |(key, _)| key);
        let mut found = None;
        for_each_place(&program, &visible, &mut |place| {
            if place.key == key {
                found = place.memory.map(|(segment, bit_offset)| Location {
                    segment_id: segment.to_owned(),
                    bit_offset,
                    bits: place.bits,
                });
            }
        });
        Ok(found)
    }

    /// What the memory of a device says about its visible settings. `read` gets
    /// one byte of it, or `None` if that is unknown. Settings that are not in
    /// this memory are left out.
    pub fn settings_in_memory(
        &self,
        device: &Device,
        read: &dyn Fn(u32) -> Option<u8>,
    ) -> Result<Vec<SettingInMemory>, Error> {
        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, "en")
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(&device.id)?;
        let visible = program.evaluate(&stored(&element, Some(&program)))?;
        let segments = segments(program.root())?;
        let mut places = HashMap::new();
        for_each_place(&program, &visible, &mut |place| {
            let Some((segment, offset)) = place.memory else {
                return;
            };
            let segment = segments.iter().find(|s| s.id == segment);
            if let Some(segment) = segment {
                let start = segment.kind.start() as usize;
                places.insert(place.key, (start * 8 + offset, place.bits));
            }
        });
        let found = device.parameters.iter().filter_map(|parameter| {
            // The ID of the parameter is that of the reference without `_R-1`.
            let (key, _) = parameter.id.rsplit_once('_')?;
            let (offset, bits) = *places.get(key).filter(|(_, bits)| *bits > 0)?;
            let addresses = (offset / 8) as u32..(offset + bits).div_ceil(8) as u32;
            let bytes: Vec<u8> = addresses.clone().map(read).collect::<Option<_>>()?;
            let mut raw = vec![0_u8; bits.div_ceil(8)];
            let skip = raw.len() * 8 - bits;
            for index in 0..bits {
                let source = offset % 8 + index;
                let bit = bytes[source / 8] >> (7 - source % 8) & 1;
                let target = skip + index;
                raw[target / 8] |= bit << (7 - target % 8);
            }
            let value_type = &parameter.value_type;
            let text = match value_type.decode(&raw) {
                Some(value) => parameter.show(&value),
                None => raw.iter().map(|byte| format!("{byte:02X}")).collect(),
            };
            Some(SettingInMemory {
                parameter_id: parameter.id.clone(),
                addresses,
                text,
                is_same: value_type.encode(&parameter.value) == Some(raw),
            })
        });
        Ok(found.collect())
    }

    /// Names of settings by the IDs from [`HiddenSetting`].
    pub fn hidden_setting_names(
        &self,
        device_id: &str,
        ids: &[String],
        language: &str,
    ) -> Result<HashMap<String, String>, Error> {
        let mut names = HashMap::new();
        if ids.is_empty() {
            return Ok(names);
        }
        let application = self.device(device_id, language)?.application_id;
        let document = self.program_document(&application)?;
        let program = Program::new(&document.root, &application, language)
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(device_id)?;
        let visible = program.evaluate(&stored(&element, Some(&program)))?;
        for_each_place(&program, &visible, &mut |place| {
            if ids.contains(&place.key) {
                let text = program.text(place.element, "Text");
                let name = text.filter(|text| !text.trim().is_empty());
                let name = name.or_else(|| place.element.attribute("Name"));
                let name = name.unwrap_or(&place.key).to_owned();
                names.insert(place.key, name);
            }
        });
        Ok(names)
    }

    pub(crate) fn device_element(&self, device_id: &str) -> Result<Element, Error> {
        let mut copy = self.groups().clone();
        let (root, _) = copy.root_mut();
        let is_device =
            |e: &Element| e.name == "DeviceInstance" && e.attribute("Id") == Some(device_id);
        find_mut(root, 0, &is_device)
            .map(|(element, _)| element.clone())
            .ok_or_else(|| Error::NotFound(device_id.to_owned()))
    }
}

/// A setting as it stands in the memory of a device.
#[derive(Debug, Clone)]
pub struct SettingInMemory {
    pub parameter_id: String,
    /// The bytes that it shares with others or has for itself.
    pub addresses: Range<u32>,
    /// The value as ETS shows it. Bytes that are no value are in hexadecimal.
    pub text: String,
    /// The project has the same value.
    pub is_same: bool,
}

/// One parameter of the program, or of a module that is in use.
struct Place<'a> {
    /// ID in the device.
    key: String,
    element: &'a Element,
    /// Segment and offset in bits. `None` if it is not stored in memory.
    memory: Option<(&'a str, usize)>,
    /// The element that names a property of the device instead.
    property: Option<&'a Element>,
    /// Offset in bits of a part of a union.
    inner: usize,
    bits: usize,
    /// False for a part of a union that is not its default, or if another part
    /// is in use.
    can_get_default: bool,
}

/// What the memory gets for settings that are not in use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unused {
    KeepsProductData,
    GetsDefault,
    Unknown,
}

/// Writes the defaults of all settings that are not in use. Those in use come
/// later, because they can share their place with others.
fn write_defaults(
    program: &Program,
    visible: &Visible,
    segments: &mut [Segment],
    problems: &mut Vec<String>,
) {
    for_each_place(program, visible, &mut |place| {
        let Some((segment_id, offset)) = place.memory else {
            return;
        };
        if !place.can_get_default || visible.values.contains_key(&place.key) {
            return;
        }
        let segment = segments.iter_mut().find(|s| s.id == segment_id);
        let Some(segment) = segment.filter(|s| s.covers(offset, place.bits)) else {
            return;
        };
        let default = place.element.attribute("Value").unwrap_or_default();
        let value_type = program.value_type(place.element);
        let encoded = value_type.and_then(|value_type| value_type.encode(default));
        match encoded.filter(|encoded| encoded.len() * 8 >= place.bits) {
            Some(encoded) => segment.write(offset, place.bits, &encoded),
            None if value_type.is_some_and(|value_type| value_type.has_no_value()) => {}
            None => {
                let name = place.element.attribute("Name").unwrap_or(&place.key);
                problems.push(format!("{name}: the stored form of the default is unknown"));
            }
        }
    });
}

fn build(
    device: &Device,
    element: &Element,
    program: &Program,
    visible: &Visible,
) -> Result<DeviceImage, Error> {
    let root = program.root();
    let number = |name: &'static str| -> Result<u32, Error> {
        root.attribute(name)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| invalid(root, name))
    };
    let mut segments = segments(root)?;
    let mut problems = Vec::new();
    let mut options = Vec::new();
    crate::program::collect(root, "Options", &mut options);
    let option = options
        .iter()
        .find_map(|e| e.attribute("DownloadInvisibleParameters"));
    let min_ets = root.attribute("MinEtsVersion");
    let min_ets = min_ets.and_then(|v| v.split('.').next()?.parse::<u32>().ok());
    let unused = match (option, min_ets) {
        (Some("Background"), _) => Unused::KeepsProductData,
        // The option came with ETS 5. For older products, recordings of ETS 6
        // that others have published show the same treatment.
        (None, Some(version)) if version < 5 => Unused::KeepsProductData,
        (None, Some(_)) => Unused::GetsDefault,
        (None, None) if root.attribute("PreEts4Style") == Some("true") => Unused::KeepsProductData,
        _ => Unused::Unknown,
    };
    let mut has_unused = false;
    // The ID of the parameter is that of the reference without `_R-1`.
    let shown = visible.parameters.iter();
    let shown: HashSet<_> = shown
        .filter_map(|parameter| Some(parameter.id.rsplit_once('_')?.0))
        .collect();

    if unused == Unused::GetsDefault {
        write_defaults(program, visible, &mut segments, &mut problems);
    }
    let is_coupler = program.system_type().is_some_and(coupler::is_coupler);
    let mut properties = Vec::new();
    let mut typed: Vec<TypedProperty> = Vec::new();
    let mut in_use = Vec::new();
    let mut always = Vec::new();
    for_each_place(program, visible, &mut |place| {
        let Some((segment_id, offset)) = place.memory else {
            if !(is_coupler && place.property.is_some()) {
                properties.extend(property_setting(program, visible, &place));
            } else if let Err(problem) = typed_setting(program, visible, &place, unused, &mut typed)
            {
                let name = place.element.attribute("Name").unwrap_or(&place.key);
                problems.push(format!("{name}: {problem}"));
            }
            return;
        };
        let segment = segments.iter_mut().find(|s| s.id == segment_id);
        let name = place.element.attribute("Name").unwrap_or(&place.key);
        let Some(segment) = segment.filter(|s| s.covers(offset, place.bits)) else {
            problems.push(format!("{name}: the memory location is invalid"));
            return;
        };
        mark(&mut segment.settings, offset, place.bits);
        if shown.contains(place.key.as_str()) {
            // Until the end, these are the bits that are shown.
            mark(&mut segment.hidden, offset, place.bits);
        } else if place.bits > 0 {
            segment.hidden_settings.push(HiddenSetting {
                id: place.key.clone(),
                bit_offset: offset,
                bits: place.bits,
                is_in_use: visible.values.contains_key(&place.key),
            });
        }
        // For many products, settings that are not in use do not count, not
        // even with their default: the memory keeps the fixed data of the
        // product. ETS does the same, and still writes those bytes.
        let Some(value) = visible.values.get(&place.key) else {
            has_unused = true;
            let is_always = place.element.attribute("LegacyPatchAlways") == Some("true");
            if unused == Unused::GetsDefault || !is_always {
                return;
            }
            // These get their default in any case.
            let default = place.element.attribute("Value").unwrap_or_default();
            let value_type = program.value_type(place.element);
            let default = value_type.and_then(|value_type| value_type.encode(default));
            if let Some(default) = default.filter(|d| d.len() * 8 >= place.bits) {
                let range = offset..offset + place.bits;
                always.push((segment_id.to_owned(), range, default, name.to_owned()));
            }
            return;
        };
        let encoded = program
            .value_type(place.element)
            .and_then(|value_type| value_type.encode(value));
        match encoded {
            Some(encoded) if encoded.len() * 8 >= place.bits => {
                in_use.push((segment_id.to_owned(), offset..offset + place.bits));
                segment.write(offset, place.bits, &encoded);
            }
            _ if program
                .value_type(place.element)
                .is_none_or(|value_type| !value_type.has_no_value()) =>
            {
                problems.push(format!("{name}: the stored form of the value is unknown"));
            }
            _ => {}
        }
    });
    for (id, range, default, name) in always {
        let Some(segment) = segments.iter_mut().find(|s| s.id == id) else {
            continue;
        };
        let before = segment.data.clone();
        segment.write(range.start, range.len(), &default);
        let is_shared = in_use
            .iter()
            .any(|(other, bits)| *other == id && bits.start < range.end && range.start < bits.end);
        // Which one counts then was not recorded.
        if is_shared && segment.data != before {
            segment.data = before;
            problems.push(format!("{name}: is written although it is not in use"));
        }
    }
    for segment in &mut segments {
        for (hidden, setting) in segment.hidden.iter_mut().zip(&segment.settings) {
            *hidden = setting & !*hidden;
        }
    }
    if has_unused && unused == Unused::Unknown {
        problems.push("settings that are not in use have to be written differently".to_owned());
    }

    let mut load_steps = Vec::new();
    let mut procedures = Vec::new();
    crate::program::collect(root, "LoadProcedure", &mut procedures);
    for procedure in procedures {
        if let Some(place) = procedure.attribute("MergeId") {
            let place = vec![("MergeId".to_owned(), place.to_owned())];
            load_steps.push((procedure.name.clone(), place));
        }
        steps(procedure, &mut load_steps);
    }
    let mask = root.attribute("MaskVersion").unwrap_or_default();
    let mask = mask.strip_prefix("MV-").and_then(|m| m.get(..4));
    let manufacturer = program.id().strip_prefix("M-").and_then(|m| m.get(..4));
    let hex = |text: Option<&str>, name| {
        text.and_then(|m| u16::from_str_radix(m, 16).ok())
            .ok_or_else(|| invalid(root, name))
    };
    let style = root.attribute("LoadProcedureStyle").unwrap_or_default();
    let pei_type = root.attribute("PeiType").unwrap_or("0");
    let pei_type = pei_type.parse().unwrap_or_else(|_| {
        problems.push(format!("PeiType {pei_type}"));
        0
    });
    let tables = tables::build(device, element, program, visible, &segments);
    Ok(DeviceImage {
        address: device.address.clone(),
        properties,
        typed_properties: typed,
        filter_table: None,
        has_new_coupler_style: options
            .iter()
            .any(|e| e.attribute("LineCoupler0912NewProgrammingStyle") == Some("true")),
        tables,
        mask_version: hex(mask, "MaskVersion")?,
        manufacturer: hex(manufacturer, "Id")?,
        original_manufacturer: root
            .attribute("OriginalManufacturer")
            .and_then(|m| u16::from_str_radix(m.strip_prefix("M-")?, 16).ok()),
        application_number: number("ApplicationNumber")? as u16,
        application_version: number("ApplicationVersion")? as u8,
        pei_type,
        load_procedure_style: style.to_owned(),
        max_group_addresses: tables::max_group_addresses(root),
        has_extended_memory: options
            .iter()
            .any(|e| e.attribute("SupportsExtendedMemoryServices") == Some("true")),
        load_steps,
        segments,
        problems,
    })
}

/// Adds a setting of a coupler to the property that has it.
fn typed_setting(
    program: &Program,
    visible: &Visible,
    place: &Place,
    unused: Unused,
    found: &mut Vec<TypedProperty>,
) -> Result<(), &'static str> {
    const UNKNOWN: &str = "the property is unknown";
    let property = place.property.ok_or(UNKNOWN)?;
    let number = |name| property.attribute(name).and_then(|v| v.parse::<u8>().ok());
    let (object_type, id) = number("ObjectType")
        .zip(number("PropertyId"))
        .ok_or(UNKNOWN)?;
    if property.attribute("Occurrence").is_some_and(|n| n != "0") {
        return Err(UNKNOWN);
    }
    let value = match visible.values.get(&place.key) {
        Some(value) => value,
        None if unused == Unused::KeepsProductData => return Ok(()),
        None if !place.can_get_default => return Ok(()),
        None => place.element.attribute("Value").unwrap_or_default(),
    };
    let value_type = program.value_type(place.element);
    let encoded = value_type.and_then(|value_type| value_type.encode(value));
    let Some(encoded) = encoded.filter(|encoded| encoded.len() * 8 >= place.bits) else {
        return match value_type {
            Some(value_type) if value_type.has_no_value() => Ok(()),
            _ => Err("the stored form of the value is unknown"),
        };
    };
    let index = found
        .iter()
        .position(|p| (p.object_type, p.id) == (object_type, id));
    let index = index.unwrap_or_else(|| {
        found.push(TypedProperty {
            object_type,
            id,
            data: Vec::new(),
            mask: Vec::new(),
        });
        found.len() - 1
    });
    let offset = offset(property, "Offset") * 8 + offset(property, "BitOffset") + place.inner;
    found[index].write(offset, place.bits, &encoded);
    Ok(())
}

fn property_setting(
    program: &Program,
    visible: &Visible,
    place: &Place,
) -> Option<PropertySetting> {
    let property = place.property?;
    let number = |name| property.attribute(name).and_then(|v| v.parse::<u8>().ok());
    let is_whole = offset(property, "Offset") == 0 && offset(property, "BitOffset") == 0;
    let default = place.element.attribute("Value");
    let value = visible.values.get(&place.key).map(String::as_str);
    let value = value.or(default).unwrap_or_default();
    let value_type = program.value_type(place.element);
    let encoded = value_type.and_then(|value_type| value_type.encode(value));
    // Long values are not numbers: each choice has its own bytes.
    let binary = || {
        let value_type = program.get(place.element.attribute("ParameterType")?)?;
        let mut choices = Vec::new();
        crate::program::collect(value_type, "Enumeration", &mut choices);
        let choice = choices
            .into_iter()
            .find(|e| e.attribute("Value") == Some(value))?;
        STANDARD.decode(choice.attribute("BinaryValue")?).ok()
    };
    Some(PropertySetting {
        id: place.key.clone(),
        place: number("ObjectIndex")
            .zip(number("PropertyId"))
            .filter(|_| is_whole),
        value: encoded.or_else(binary),
    })
}

fn steps(element: &Element, found: &mut Vec<(String, Vec<(String, String)>)>) {
    for child in element.elements() {
        let attributes = child.attributes();
        found.push((
            child.name.clone(),
            attributes
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        ));
        steps(child, found);
    }
}

fn segments(root: &Element) -> Result<Vec<Segment>, Error> {
    let mut codes = Vec::new();
    crate::program::collect(root, "Code", &mut codes);
    let mut found = Vec::new();
    for element in codes.into_iter().flat_map(Element::elements) {
        let number = |name: &'static str| -> Result<u32, Error> {
            element
                .attribute(name)
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| invalid(element, name))
        };
        let kind = match element.name.as_str() {
            "AbsoluteSegment" => SegmentKind::Absolute(number("Address")?),
            "RelativeSegment" => SegmentKind::Relative(number("LoadStateMachine")? as u8),
            _ => continue,
        };
        let size = number("Size")? as usize;
        if size > 1 << 24 {
            return Err(invalid(element, "Size"));
        }
        let content = |name: &str| -> Result<Option<Vec<u8>>, Error> {
            let Some(content) = element.elements().find(|e| e.name == name) else {
                return Ok(None);
            };
            let text: String = content.text().split_whitespace().collect();
            let content = STANDARD.decode(text);
            content
                .map(Some)
                .map_err(|_| Error::Xml("invalid segment data".into()))
        };
        let data = content("Data")?;
        let unmasked = if data.is_some() { 0xFF } else { 0 };
        let mut data = data.unwrap_or_default();
        data.resize(size, 0);
        let mut defined = content("Mask")?.unwrap_or_else(|| vec![unmasked; size]);
        defined.resize(size, 0);
        found.push(Segment {
            id: element
                .attribute("Id")
                .ok_or_else(|| invalid(element, "Id"))?
                .to_owned(),
            kind,
            settings: vec![0; size],
            hidden: vec![0; size],
            hidden_settings: Vec::new(),
            data,
            defined,
        });
    }
    Ok(found)
}

impl Segment {
    fn covers(&self, offset: usize, bits: usize) -> bool {
        offset + bits <= self.data.len() * 8
    }

    /// Bits are counted from the highest one of each byte. Only the last ones
    /// of `value` count if it is longer than `bits`.
    fn write(&mut self, offset: usize, bits: usize, value: &[u8]) {
        write_bits(&mut self.data, offset, bits, value);
    }
}

fn write_bits(data: &mut [u8], offset: usize, bits: usize, value: &[u8]) {
    let skip = value.len() * 8 - bits;
    for index in 0..bits {
        let source = skip + index;
        let bit = value[source / 8] >> (7 - source % 8) & 1;
        let target = offset + index;
        let mask = 0x80 >> (target % 8);
        if bit == 1 {
            data[target / 8] |= mask;
        } else {
            data[target / 8] &= !mask;
        }
    }
}

fn mark(mask: &mut [u8], offset: usize, bits: usize) {
    for bit in offset..offset + bits {
        mask[bit / 8] |= 0x80 >> (bit % 8);
    }
}

fn for_each_place(program: &Program, visible: &Visible, visit: &mut dyn FnMut(Place)) {
    let none = HashMap::new();
    let mut containers = vec![(program.root(), "", "", &none)];
    for module in &visible.modules {
        if let Some(definition) = program.get(&module.definition) {
            containers.push((
                definition,
                &module.definition,
                &module.instance,
                &module.arguments,
            ));
        }
    }
    for (container, definition, instance, arguments) in containers {
        let parameters = container
            .elements()
            .filter(|e| e.name == "Static")
            .flat_map(Element::elements)
            .filter(|e| e.name == "Parameters")
            .flat_map(Element::elements);
        let key = |id: &str| {
            let id = program.short(id);
            match id.strip_prefix(definition) {
                Some(rest) if !definition.is_empty() => format!("{instance}{rest}"),
                _ => id.to_owned(),
            }
        };
        let base = |memory: &Element| {
            let id = memory.attribute("BaseOffset").map(|id| program.short(id));
            id.and_then(|id| arguments.get(id)?.parse().ok())
                .unwrap_or(0_usize)
        };
        for entry in parameters {
            let property = entry.elements().find(|e| e.name == "Property");
            let memory = entry.elements().find(|e| e.name == "Memory");
            let memory = memory.and_then(|e| {
                let offset = (base(e) + offset(e, "Offset")) * 8 + offset(e, "BitOffset");
                Some((e.attribute("CodeSegment")?, offset))
            });
            let mut place = |element: &Element, inner: usize, can_get_default: bool| {
                let Some(id) = element.attribute("Id") else {
                    return;
                };
                visit(Place {
                    key: key(id),
                    element,
                    memory: memory.map(|(segment, outer)| (segment, outer + inner)),
                    property,
                    inner,
                    bits: program.value_type(element).map_or(0, |t| t.bits()),
                    can_get_default,
                });
            };
            match entry.name.as_str() {
                "Parameter" => place(entry, 0, true),
                "Union" => {
                    let parts = || entry.elements().filter(|e| e.name == "Parameter");
                    let is_in_use = parts()
                        .filter_map(|e| e.attribute("Id"))
                        .any(|id| visible.values.contains_key(&key(id)));
                    for parameter in parts() {
                        let inner =
                            offset(parameter, "Offset") * 8 + offset(parameter, "BitOffset");
                        let is_default =
                            parameter.attribute("DefaultUnionParameter") == Some("true");
                        place(parameter, inner, is_default && !is_in_use);
                    }
                }
                _ => {}
            }
        }
    }
}

fn offset(element: &Element, name: &str) -> usize {
    let value = element.attribute(name).and_then(|v| v.parse::<u32>().ok());
    value.unwrap_or(0) as usize
}

fn invalid(element: &Element, attribute: &'static str) -> Error {
    Error::InvalidAttribute {
        element: element.name.clone(),
        attribute,
    }
}
