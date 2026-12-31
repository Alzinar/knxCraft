//! Works out which bytes the settings of a device take in its memory.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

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
    pub application_number: u16,
    pub application_version: u8,
    /// `ProductProcedure`, `MergedProcedure` or `DefaultProcedure`.
    pub load_procedure_style: String,
    /// Steps of the product's load procedures, as XML element names with their
    /// attributes.
    pub load_steps: Vec<(String, Vec<(String, String)>)>,
    pub segments: Vec<Segment>,
    /// Settings that could not be placed, with the reason.
    pub problems: Vec<String>,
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

#[derive(Debug, Clone)]
pub struct Segment {
    pub id: String,
    pub kind: SegmentKind,
    pub data: Vec<u8>,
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
    /// The product still gives it a value. Otherwise, the memory keeps the fixed
    /// data of the product.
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
        build(&device, &element, &program, &visible)
    }

    /// The tables for the links as they are in the project now, also if
    /// [`DeviceImage::tables`] refuses them because nobody has compared the
    /// programming of such a product with ETS. Only for such comparisons.
    pub fn unchecked_tables(&self, device_id: &str) -> Result<Result<Tables, String>, Error> {
        let device = self.device(device_id, "en")?;
        let application = &device.application_id;
        let document = self.program_document(application)?;
        let program = Program::new(&document.root, application, "en")
            .ok_or_else(|| Error::NoProductData(application.clone()))?;
        let element = self.device_element(device_id)?;
        let visible = program.evaluate(&stored(&element, Some(&program)))?;
        let segments = segments(program.root())?;
        Ok(tables::calculate(
            &device, &element, &program, &visible, &segments,
        ))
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
            if let Some(SegmentKind::Absolute(start)) = segment.map(|segment| segment.kind) {
                places.insert(place.key, (start as usize * 8 + offset, place.bits));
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
    bits: usize,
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
    // Only this way of treating settings that are not in use was checked.
    let mut options = Vec::new();
    crate::program::collect(root, "Options", &mut options);
    let option = options
        .iter()
        .find_map(|e| e.attribute("DownloadInvisibleParameters"));
    let min_ets = root.attribute("MinEtsVersion");
    let min_ets = min_ets.and_then(|v| v.split('.').next()?.parse::<u32>().ok());
    let is_background = match option {
        Some(option) => option == "Background",
        // The option came with ETS 5. For older products, recordings of ETS 6
        // that others have published show the same treatment.
        None => min_ets.is_some_and(|version| version < 5),
    };
    let mut has_unused = false;
    // The ID of the parameter is that of the reference without `_R-1`.
    let shown = visible.parameters.iter();
    let shown: HashSet<_> = shown
        .filter_map(|parameter| Some(parameter.id.rsplit_once('_')?.0))
        .collect();

    for_each_place(program, visible, &mut |place| {
        let Some((segment_id, offset)) = place.memory else {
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
        // Settings that are not in use do not count, not even with their
        // default: the memory keeps the fixed data of the product. ETS does the
        // same, and still writes those bytes.
        let Some(value) = visible.values.get(&place.key) else {
            has_unused = true;
            if place.element.attribute("LegacyPatchAlways") != Some("true") {
                return;
            }
            // These get their default in any case, which matters only if the
            // fixed data has something else.
            let default = place.element.attribute("Value").unwrap_or_default();
            let value_type = program.value_type(place.element);
            let default = value_type.and_then(|value_type| value_type.encode(default));
            let mut with_default = segment.clone();
            if let Some(default) = default.filter(|d| d.len() * 8 >= place.bits) {
                with_default.write(offset, place.bits, &default);
            }
            if with_default.data != segment.data {
                problems.push(format!("{name}: is written although it is not in use"));
            }
            return;
        };
        let encoded = program
            .value_type(place.element)
            .and_then(|value_type| value_type.encode(value));
        match encoded {
            Some(encoded) if encoded.len() * 8 >= place.bits => {
                segment.write(offset, place.bits, &encoded);
            }
            _ if place.bits > 0 => {
                problems.push(format!("{name}: the stored form of the value is unknown"));
            }
            _ => {}
        }
    });
    for segment in &mut segments {
        for (hidden, setting) in segment.hidden.iter_mut().zip(&segment.settings) {
            *hidden = setting & !*hidden;
        }
    }
    if has_unused && !is_background {
        problems.push("settings that are not in use have to be written differently".to_owned());
    }

    let mut load_steps = Vec::new();
    let mut procedures = Vec::new();
    crate::program::collect(root, "LoadProcedure", &mut procedures);
    for procedure in procedures {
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
    let tables = tables::build(device, element, program, visible, &segments);
    Ok(DeviceImage {
        address: device.address.clone(),
        tables,
        mask_version: hex(mask, "MaskVersion")?,
        manufacturer: hex(manufacturer, "Id")?,
        application_number: number("ApplicationNumber")? as u16,
        application_version: number("ApplicationVersion")? as u8,
        load_procedure_style: style.to_owned(),
        load_steps,
        segments,
        problems,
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
        let mut data = match element.elements().find(|e| e.name == "Data") {
            Some(data) => {
                let text: String = data.text().split_whitespace().collect();
                STANDARD
                    .decode(text)
                    .map_err(|_| Error::Xml("invalid segment data".into()))?
            }
            None => Vec::new(),
        };
        data.resize(size, 0);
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
        let skip = value.len() * 8 - bits;
        for index in 0..bits {
            let source = skip + index;
            let bit = value[source / 8] >> (7 - source % 8) & 1;
            let target = offset + index;
            let mask = 0x80 >> (target % 8);
            if bit == 1 {
                self.data[target / 8] |= mask;
            } else {
                self.data[target / 8] &= !mask;
            }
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
            let memory = entry.elements().find(|e| e.name == "Memory");
            let memory = memory.and_then(|e| {
                let offset = (base(e) + offset(e, "Offset")) * 8 + offset(e, "BitOffset");
                Some((e.attribute("CodeSegment")?, offset))
            });
            let mut place = |element: &Element, inner: usize| {
                let Some(id) = element.attribute("Id") else {
                    return;
                };
                visit(Place {
                    key: key(id),
                    element,
                    memory: memory.map(|(segment, outer)| (segment, outer + inner)),
                    bits: program.value_type(element).map_or(0, |t| t.bits()),
                });
            };
            match entry.name.as_str() {
                "Parameter" => place(entry, 0),
                "Union" => {
                    for parameter in entry.elements().filter(|e| e.name == "Parameter") {
                        let inner =
                            offset(parameter, "Offset") * 8 + offset(parameter, "BitOffset");
                        place(parameter, inner);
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
