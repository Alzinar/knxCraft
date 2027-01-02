use std::collections::{BTreeMap, HashMap};

use crate::coupler::{self, FilterTable};
use crate::links::{index_groups, read_links};
use crate::program::{Parameter, Program, Stored, VisibleObject, collect, translations};
use crate::xml::{Document, Element};
use crate::{Error, GroupAddress, GroupAddresses};

/// A device of the project with everything its user can set.
#[derive(Debug, Clone)]
pub struct Device {
    /// ID in the project, for example `P-04EE-0_DI-3`.
    pub id: String,
    /// Individual address such as `1.1.5`. Without a line, or before an address
    /// is assigned, the missing part is a dash.
    pub address: String,
    pub name: String,
    pub description: String,
    /// Building, floor, room and so on.
    pub location: Vec<String>,
    pub manufacturer: String,
    pub product: String,
    pub order_number: String,
    pub application: String,
    pub application_version: Option<u32>,
    /// Settings that ETS shows for this device, in the same order.
    pub parameters: Vec<Parameter>,
    /// Visible group objects, and any others that have links, by number.
    pub objects: Vec<GroupObject>,
    /// False if the project lacks the product data. Then there are no
    /// parameters, and the group objects have no names.
    pub has_product_data: bool,
    /// The group addresses that go through a coupler. `None` for other devices.
    /// It depends on the links of all devices, not only on this one.
    pub filter_table: Option<FilterTable>,
    pub(crate) application_id: String,
    /// All stored values, including those of settings that are hidden now.
    pub(crate) stored: HashMap<String, String>,
}

impl Device {
    /// What tells the device apart best: its name, its description or its product.
    pub fn display_name(&self) -> &str {
        let names = [&self.name, &self.description, &self.product];
        let name = names.into_iter().find(|name| !name.is_empty());
        name.map_or("", String::as_str)
    }

    /// The group addresses that go through this coupler in only one of two
    /// states, each with whether it does in this one.
    pub fn changed_filter(&self, old: &Self) -> Vec<(GroupAddress, bool)> {
        let table = |device: &Self| match &device.filter_table {
            Some(Ok(addresses)) => addresses.clone(),
            _ => Vec::new(),
        };
        let (new, old) = (table(self), table(old));
        let added = new.iter().filter(|address| !old.contains(address));
        let removed = old.iter().filter(|address| !new.contains(address));
        let added = added.map(|address| (*address, true));
        added.chain(removed.map(|a| (*a, false))).collect()
    }

    /// Whether all visible settings have the same values.
    pub fn has_same_settings(&self, other: &Self) -> bool {
        let content = |device: &Self| -> Vec<_> {
            let settings = device.parameters.iter();
            settings.map(|p| (p.id.clone(), p.value.clone())).collect()
        };
        content(self) == content(other)
    }

    /// Whether the group objects and their links are the same for the device.
    /// Names and other texts are not in its memory, so they do not count. For a
    /// coupler, this is about its filter table.
    pub fn has_same_objects(&self, other: &Self) -> bool {
        let content = |device: &Self| -> Vec<_> {
            let objects = device.objects.iter().map(|object| {
                let links = object.links.iter().map(|link| link.address);
                let links: Vec<_> = links.collect();
                let id = object.id.clone();
                (id, object.number, object.size.clone(), object.flags, links)
            });
            objects.collect()
        };
        content(self) == content(other) && self.filter_table == other.filter_table
    }
}

/// A group object, also called communication object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupObject {
    /// ID of the object within the device.
    pub id: String,
    /// `None` if the settings hide the object, or without product data.
    pub number: Option<i64>,
    pub name: String,
    pub function: String,
    /// Size as the product data gives it, for example `1 Bit`. Empty if unknown.
    pub size: String,
    /// For example `DPST-1-1`. `None` if neither the user nor the product sets it.
    pub datapoint_type: Option<String>,
    /// ID of the channel within the device that contains the object.
    pub channel_id: Option<String>,
    /// Entered by the user.
    pub description: String,
    /// The first one is the address that the object sends to.
    pub links: Vec<LinkedGroup>,
    pub flags: Flags,
    /// Flags without changes by the user.
    pub default_flags: Flags,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedGroup {
    /// ID of the group address, for example `P-04EE-0_GA-7`.
    pub id: String,
    pub address: GroupAddress,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    pub communication: bool,
    pub read: bool,
    pub write: bool,
    pub transmit: bool,
    pub update: bool,
    pub read_on_init: bool,
}

impl Flags {
    /// The first of the elements that has an attribute decides.
    fn read(elements: &[&Element]) -> Self {
        let flag = |name: &str| {
            let value = elements.iter().find_map(|e| e.attribute(name));
            matches!(value, Some("Enabled" | "true" | "1"))
        };
        Self {
            communication: flag("CommunicationFlag"),
            read: flag("ReadFlag"),
            write: flag("WriteFlag"),
            transmit: flag("TransmitFlag"),
            update: flag("UpdateFlag"),
            read_on_init: flag("ReadOnInitFlag"),
        }
    }
}

type ReadFile<'a> = dyn FnMut(&str) -> Result<Option<Document>, Error> + 'a;

/// `file` reads a file of the archive, or gives `None` if it is missing.
/// With `only`, just the device with this ID is read.
pub(crate) fn read(
    groups: &GroupAddresses,
    language: &str,
    only: Option<&str>,
    file: &mut ReadFile,
) -> Result<Vec<Device>, Error> {
    let root = groups.root();
    let mut links = HashMap::new();
    index_groups(groups.ranges()?, &mut links);
    let mut locations = HashMap::new();
    find_locations(root, &mut Vec::new(), &mut locations);
    let mut found = Vec::new();
    find_devices(root, ["-", "-"], &mut found);
    if let Some(only) = only {
        found.retain(|(_, element)| element.attribute("Id") == Some(only));
    }

    let mut catalog = Catalog::default();
    let master = if found.is_empty() {
        None
    } else {
        file("knx_master.xml")?
    };
    let manufacturers = master.as_ref().map(|d| manufacturers(&d.root));

    // Application programs can be large, so only one at a time is in memory.
    let mut by_program: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut devices = Vec::new();
    for (index, (address, element)) in found.iter().enumerate() {
        let id = element
            .attribute("Id")
            .ok_or_else(|| Error::InvalidAttribute {
                element: "DeviceInstance".to_owned(),
                attribute: "Id",
            })?;
        let text = |name| element.attribute(name).unwrap_or_default().to_owned();
        let product_id = text("ProductRefId");
        let manufacturer = product_id.split('_').next().unwrap_or_default().to_owned();
        catalog.load(&manufacturer, language, file)?;
        let product = catalog.products.get(&product_id).cloned();
        let (product, order_number) = product.unwrap_or_default();
        let application_id = catalog
            .programs
            .get(&text("Hardware2ProgramRefId"))
            .cloned()
            .unwrap_or_default();
        by_program
            .entry(application_id.clone())
            .or_default()
            .push(index);
        let names = manufacturers.as_ref();
        devices.push(Device {
            id: id.to_owned(),
            address: address.clone(),
            name: text("Name"),
            description: text("Description"),
            location: locations.get(id).cloned().unwrap_or_default(),
            manufacturer: names
                .and_then(|names| names.get(&manufacturer).cloned())
                .unwrap_or(manufacturer),
            product,
            order_number,
            application: String::new(),
            application_version: None,
            parameters: Vec::new(),
            objects: Vec::new(),
            has_product_data: false,
            filter_table: None,
            application_id,
            stored: HashMap::new(),
        });
    }

    for (id, indices) in by_program {
        let document = match id.split_once('_') {
            Some((manufacturer, _)) => file(&format!("{manufacturer}/{id}.xml"))?,
            None => None,
        };
        let program = document
            .as_ref()
            .and_then(|document| Program::new(&document.root, &id, language));
        for index in indices {
            fill_device(
                &mut devices[index],
                found[index].1,
                program.as_ref(),
                &links,
            )?;
            let system_type = program.as_ref().and_then(Program::system_type);
            if system_type.is_some_and(coupler::is_coupler) {
                let table = coupler::filter_table(groups, &devices[index].id)?;
                devices[index].filter_table = Some(table);
            }
        }
    }
    devices.sort_by_cached_key(|device| {
        let parts = device.address.split('.');
        parts
            .map(|part| part.parse().unwrap_or(u32::MAX))
            .collect::<Vec<_>>()
    });
    Ok(devices)
}

/// ETS shortens some of the IDs, but not all of them.
fn short(program: Option<&Program>, id: &str) -> String {
    program.map_or(id, |program| program.short(id)).to_owned()
}

fn entries<'a>(
    device: &'a Element,
    list: &'static str,
    name: &'static str,
) -> impl Iterator<Item = &'a Element> {
    device
        .elements()
        .filter(move |e| e.name == list)
        .flat_map(Element::elements)
        .filter(move |e| e.name == name)
}

/// The settings in a `DeviceInstance`.
pub(crate) fn stored(device: &Element, program: Option<&Program>) -> Stored {
    let mut stored = Stored::default();
    for value in entries(device, "ParameterInstanceRefs", "ParameterInstanceRef") {
        if let (Some(id), Some(value)) = (value.attribute("RefId"), value.attribute("Value")) {
            stored.values.insert(short(program, id), value.to_owned());
        }
    }
    for module in entries(device, "ModuleInstances", "ModuleInstance") {
        let id = module.attribute("Id");
        stored.modules.extend(id.map(|id| short(program, id)));
    }
    stored
}

fn fill_device(
    device: &mut Device,
    element: &Element,
    program: Option<&Program>,
    groups: &HashMap<String, LinkedGroup>,
) -> Result<(), Error> {
    let short = |id: &str| short(program, id);
    let stored = stored(element, program);
    let visible = match program {
        Some(program) => {
            device.has_product_data = true;
            device.application = program.name().to_owned();
            device.application_version = program.version();
            program.evaluate(&stored)?
        }
        None => Default::default(),
    };
    device.stored = stored.values;
    device.parameters = visible.parameters;

    let mut instances: Vec<(String, &Element)> =
        entries(element, "ComObjectInstanceRefs", "ComObjectInstanceRef")
            .filter_map(|e| Some((short(e.attribute("RefId")?), e)))
            .collect();
    for object in &visible.objects {
        let position = instances.iter().position(|(id, _)| *id == object.id);
        let instance = position.map(|position| instances.remove(position).1);
        device.objects.push(read_object(object, instance, groups));
    }
    // Links of hidden objects still exist, so they must not get lost.
    for (id, instance) in instances {
        let links = read_links(instance, groups);
        if !links.is_empty() {
            let text = |name| instance.attribute(name).unwrap_or_default().to_owned();
            let known = program.and_then(|program| program.reference(&id));
            let (flags, default_flags) = match known {
                Some((reference, base)) => (
                    Flags::read(&[instance, reference, base]),
                    Flags::read(&[reference, base]),
                ),
                None => (Flags::read(&[instance]), Flags::read(&[instance])),
            };
            device.objects.push(GroupObject {
                id,
                number: None,
                name: text("Text"),
                function: text("FunctionText"),
                size: String::new(),
                datapoint_type: datapoint_type(&[instance]),
                channel_id: instance.attribute("ChannelId").map(str::to_owned),
                description: text("Description"),
                links,
                flags,
                default_flags,
            });
        }
    }
    device
        .objects
        .sort_by_key(|object| object.number.unwrap_or(i64::MAX));
    Ok(())
}

fn read_object(
    object: &VisibleObject,
    instance: Option<&Element>,
    groups: &HashMap<String, LinkedGroup>,
) -> GroupObject {
    let default_flags = Flags::read(&[object.reference, object.base]);
    GroupObject {
        id: object.id.clone(),
        number: Some(object.number),
        name: object.name.clone(),
        function: object.function.clone(),
        size: [object.reference, object.base]
            .iter()
            .find_map(|e| e.attribute("ObjectSize"))
            .unwrap_or_default()
            .to_owned(),
        datapoint_type: match instance {
            Some(instance) => datapoint_type(&[instance, object.reference, object.base]),
            None => datapoint_type(&[object.reference, object.base]),
        },
        channel_id: object.channel.clone(),
        description: instance
            .and_then(|e| e.attribute("Description"))
            .unwrap_or_default()
            .to_owned(),
        links: instance.map_or_else(Vec::new, |e| read_links(e, groups)),
        flags: instance.map_or(default_flags, |instance| {
            Flags::read(&[instance, object.reference, object.base])
        }),
        default_flags,
    }
}

/// The first element with a type counts. Products can list several types, of
/// which the first is the main one.
fn datapoint_type(elements: &[&Element]) -> Option<String> {
    let types = elements.iter().filter_map(|e| e.attribute("DatapointType"));
    types
        .filter_map(|types| types.split_whitespace().next())
        .next()
        .map(str::to_owned)
}

/// `position` holds the numbers of the area and the line.
pub(crate) fn find_devices<'a>(
    element: &'a Element,
    position: [&'a str; 2],
    found: &mut Vec<(String, &'a Element)>,
) {
    for child in element.elements() {
        let number = child.attribute("Address").filter(|text| !text.is_empty());
        let number = number.unwrap_or("-");
        let [area, line] = position;
        match child.name.as_str() {
            "Area" => find_devices(child, [number, "-"], found),
            "Line" => find_devices(child, [area, number], found),
            "DeviceInstance" => found.push((format!("{area}.{line}.{number}"), child)),
            _ => find_devices(child, position, found),
        }
    }
}

fn find_locations(
    element: &Element,
    path: &mut Vec<String>,
    found: &mut HashMap<String, Vec<String>>,
) {
    for child in element.elements() {
        match child.name.as_str() {
            "Space" | "BuildingPart" => {
                path.push(child.attribute("Name").unwrap_or_default().to_owned());
                find_locations(child, path, found);
                path.pop();
            }
            "DeviceInstanceRef" if !path.is_empty() => {
                if let Some(id) = child.attribute("RefId") {
                    found.insert(id.to_owned(), path.clone());
                }
            }
            _ => find_locations(child, path, found),
        }
    }
}

fn manufacturers(master: &Element) -> HashMap<String, String> {
    let mut found = Vec::new();
    collect(master, "Manufacturer", &mut found);
    found
        .into_iter()
        .filter_map(|e| {
            Some((
                e.attribute("Id")?.to_owned(),
                e.attribute("Name")?.to_owned(),
            ))
        })
        .collect()
}

/// What the `Hardware.xml` files say about the products.
#[derive(Default)]
struct Catalog {
    loaded: Vec<String>,
    /// Name and order number by product ID.
    products: HashMap<String, (String, String)>,
    /// Application program by the ID that a device refers to.
    programs: HashMap<String, String>,
}

impl Catalog {
    fn load(
        &mut self,
        manufacturer: &str,
        language: &str,
        file: &mut ReadFile,
    ) -> Result<(), Error> {
        if manufacturer.is_empty() || self.loaded.iter().any(|id| id == manufacturer) {
            return Ok(());
        }
        self.loaded.push(manufacturer.to_owned());
        let Some(document) = file(&format!("{manufacturer}/Hardware.xml"))? else {
            return Ok(());
        };
        let translated: HashMap<_, _> =
            translations(&document.root, language).into_iter().collect();
        let mut elements = Vec::new();
        collect(&document.root, "Product", &mut elements);
        for product in elements {
            let Some(id) = product.attribute("Id") else {
                continue;
            };
            let name = translated.get(&(id, "Text")).copied();
            let name = name.or_else(|| product.attribute("Text"));
            let order_number = product.attribute("OrderNumber").unwrap_or_default();
            self.products.insert(
                id.to_owned(),
                (name.unwrap_or_default().to_owned(), order_number.to_owned()),
            );
        }
        let mut elements = Vec::new();
        collect(&document.root, "Hardware2Program", &mut elements);
        for link in elements {
            let program = link
                .elements()
                .find(|e| e.name == "ApplicationProgramRef")
                .and_then(|e| e.attribute("RefId"));
            if let (Some(id), Some(program)) = (link.attribute("Id"), program) {
                self.programs.insert(id.to_owned(), program.to_owned());
            }
        }
        Ok(())
    }
}
