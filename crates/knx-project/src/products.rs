//! The products that the project has data for, and new devices of them.

use std::collections::{HashMap, HashSet};

use crate::archive::{ProjectFile, document, file_names};
use crate::devices::find_devices;
use crate::groups::find_mut;
use crate::program::{collect, translations};
use crate::xml::Element;
use crate::{Error, GroupAddresses, Place};

const SPACES: [&str; 2] = ["Space", "BuildingPart"];

/// A product together with an application program that it can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    pub id: String,
    /// ID of the combination of hardware and application program.
    pub program_id: String,
    pub manufacturer: String,
    pub name: String,
    pub order_number: String,
    /// Name of the application program, and its version.
    pub application: String,
    pub application_version: Option<u32>,
    /// Bus media such as `MT-0` for twisted pair. Empty if unknown.
    pub(crate) media: Vec<String>,
}

impl ProjectFile {
    /// The products whose data is complete in the project, by manufacturer and
    /// order number. These are the ones of its devices.
    pub fn products(&self, language: &str) -> Result<Vec<Product>, Error> {
        read(self.archive(), language)
    }

    /// Adds a device with the default settings of the product and returns its ID.
    ///
    /// `address` is an individual address such as `1.1.7`. Its line has to exist.
    /// The real device is not involved.
    pub fn add_device(
        &mut self,
        address: &str,
        product: &Product,
        name: &str,
    ) -> Result<String, Error> {
        self.groups_mut().add_device(address, product, name)
    }

    /// Puts a device into a part of a building, and takes it out of the one where
    /// it was. `place_id` is the ID of a [`Place`](crate::Place).
    pub fn place_device(&mut self, device_id: &str, place_id: &str) -> Result<(), Error> {
        self.groups().check_format()?;
        let (root, layout) = self.groups_mut().root_mut();
        if !root.any(&mut |e| is_device(e, device_id)) {
            return Err(Error::NotFound(device_id.to_owned()));
        }
        let is_place =
            |e: &Element| SPACES.contains(&&*e.name) && e.attribute("Id") == Some(place_id);
        let not_found = || Error::NotFound(place_id.to_owned());
        let (place, _) = find_mut(root, 0, &is_place).ok_or_else(not_found)?;
        if place.elements().any(|e| is_reference(e, device_id)) {
            return Ok(());
        }
        remove_references(root, device_id, &|parent| SPACES.contains(&&*parent.name));
        let (place, depth) = find_mut(root, 0, &is_place).ok_or_else(not_found)?;
        let reference = Element::new("DeviceInstanceRef", &[("RefId", device_id)]);
        let before = [SPACES[0], SPACES[1], "DeviceInstanceRef"];
        place.insert_after(&before, reference, depth, layout);
        Ok(())
    }

    /// Removes a device with its settings and links from the project. Its group
    /// addresses and the product data stay. The real device is not involved.
    pub fn remove_device(&mut self, device_id: &str) -> Result<(), Error> {
        self.groups_mut().remove_device(device_id)
    }

    /// An individual address for a new device in this part of a building, or
    /// anywhere: the lowest free one of the line that most devices there use.
    pub fn free_address(&self, place_id: Option<&str>) -> Option<String> {
        let topology = self.topology();
        let lines = topology.iter().flat_map(|area| {
            let lines = area.places.iter();
            lines.map(|line| (format!("{}.{}", area.number, line.number), line))
        });
        let buildings = self.buildings();
        let near: HashSet<&str> = place_id
            .and_then(|id| find_place(&buildings, id))
            .map(|place| place.devices.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let mut lines: Vec<_> = lines
            .map(|(number, line)| {
                let here = line.devices.iter().filter(|id| near.contains(id.as_str()));
                let is_pair = line.medium.as_deref() == Some("MT-0");
                (here.count(), line.devices.len(), is_pair, number)
            })
            .collect();
        // Stable, so that the first line wins if several are the same.
        lines.sort_by_key(|(here, all, is_pair, _)| std::cmp::Reverse((*here, *all, *is_pair)));
        let used = self.groups().used_addresses();
        lines.iter().find_map(|(.., line)| {
            let mut addresses = (1..=255_u8).map(|number| format!("{line}.{number}"));
            addresses.find(|address| !used.contains(address))
        })
    }
}

fn is_device(element: &Element, id: &str) -> bool {
    element.name == "DeviceInstance" && element.attribute("Id") == Some(id)
}

/// Whether the element says that the device is at this place.
fn is_reference(element: &Element, device_id: &str) -> bool {
    element.name == "DeviceInstanceRef" && element.attribute("RefId") == Some(device_id)
}

/// Takes the device out of all elements that pass the test.
fn remove_references(element: &mut Element, device_id: &str, test: &dyn Fn(&Element) -> bool) {
    if test(element) {
        while element.remove(|e| is_reference(e, device_id)).is_some() {}
    }
    for child in element.elements_mut() {
        remove_references(child, device_id, test);
    }
}

/// Whether something else than its place refers to the device or to a part of it.
fn is_used_elsewhere(element: &Element, device_id: &str) -> bool {
    if is_device(element, device_id) || is_reference(element, device_id) {
        return false;
    }
    let is_part = |token: &str| {
        let rest = token.strip_prefix(device_id);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
    };
    let mut attributes = element.attributes();
    attributes.any(|(name, value)| {
        !matches!(name, "Name" | "Description" | "Comment") && value.split_whitespace().any(is_part)
    }) || element.elements().any(|e| is_used_elsewhere(e, device_id))
}

fn find_place<'a>(places: &'a [Place], id: &str) -> Option<&'a Place> {
    places.iter().find_map(|place| match place.id == id {
        true => Some(place),
        false => find_place(&place.places, id),
    })
}

impl GroupAddresses {
    /// The individual addresses of all devices, with those of their tunnels.
    fn used_addresses(&self) -> HashSet<String> {
        let mut devices = Vec::new();
        find_devices(self.root(), ["-", "-"], &mut devices);
        let mut used = HashSet::new();
        for (address, device) in devices {
            let (line, _) = address.rsplit_once('.').unwrap_or_default();
            let mut more = Vec::new();
            collect(device, "Address", &mut more);
            let numbers = more.iter().filter_map(|e| e.attribute("Address"));
            used.extend(numbers.map(|number| format!("{line}.{number}")));
            used.insert(address);
        }
        used
    }

    fn remove_device(&mut self, device_id: &str) -> Result<(), Error> {
        self.check_format()?;
        let (root, _) = self.root_mut();
        if is_used_elsewhere(root, device_id) {
            return Err(Error::DeviceStillReferenced(device_id.to_owned()));
        }
        let is_wanted = |e: &Element| is_device(e, device_id);
        find_mut(root, 0, &|e| e.elements().any(is_wanted))
            .and_then(|(parent, _)| parent.remove(is_wanted))
            .ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
        remove_references(root, device_id, &|_| true);
        self.keep_number_used(device_id);
        Ok(())
    }

    fn add_device(
        &mut self,
        address: &str,
        product: &Product,
        name: &str,
    ) -> Result<String, Error> {
        self.check_format()?;
        crate::groups::check_name(name)?;
        let invalid = || Error::InvalidDeviceAddress(address.to_owned());
        let parts: Vec<u8> = address
            .split('.')
            .map(|part| part.parse().map_err(|_| invalid()))
            .collect::<Result<_, _>>()?;
        // The number 0 is for couplers.
        let [area @ 0..=15, line @ 0..=15, number @ 1..=255] = parts[..] else {
            return Err(invalid());
        };
        let address = format!("{area}.{line}.{number}");
        if self.used_addresses().contains(&address) {
            return Err(Error::DeviceAddressInUse(address));
        }

        let (id, puid) = self.new_ids("DI")?;
        let (root, layout) = self.root_mut();
        let no_line = || Error::NotFound(format!("line {area}.{line}"));
        let has_number = |e: &Element, name: &str, number: u8| {
            e.name == name && e.attribute("Address") == Some(&number.to_string())
        };
        let (area, depth) =
            find_mut(root, 0, &|e| has_number(e, "Area", area)).ok_or_else(no_line)?;
        let (line, depth) =
            find_mut(area, depth, &|e| has_number(e, "Line", line)).ok_or_else(no_line)?;
        // Since ETS 6 the devices are in the segments of a line.
        let has_segment = line.elements().any(|e| e.name == "Segment");
        let (parent, depth) = if has_segment {
            let segment = line.elements_mut().find(|e| e.name == "Segment");
            (segment.expect("just found"), depth + 1)
        } else {
            (line, depth)
        };
        let medium = parent.attribute("MediumTypeRefId");
        if let Some(medium) = medium.filter(|_| !product.media.is_empty())
            && !product.media.iter().any(|m| m == medium)
        {
            return Err(Error::WrongMedium(address));
        }
        let device = Element::new(
            "DeviceInstance",
            &[
                ("Id", &id),
                ("Address", &number.to_string()),
                ("Name", name),
                ("ProductRefId", &product.id),
                ("Hardware2ProgramRefId", &product.program_id),
                ("Puid", &puid.to_string()),
            ],
        );
        parent.insert_after(&["DeviceInstance"], device, depth, layout);
        self.set_last_used_puid(puid);
        Ok(id)
    }
}

/// The products whose data is complete in an archive, a project or a product file.
pub(crate) fn read(archive: &[u8], language: &str) -> Result<Vec<Product>, Error> {
    let master = document(archive, "knx_master.xml")?;
    let mut names = HashMap::new();
    if let Some(master) = &master {
        let mut found = Vec::new();
        collect(&master.root, "Manufacturer", &mut found);
        for element in found {
            if let (Some(id), Some(name)) = (element.attribute("Id"), element.attribute("Name")) {
                names.insert(id.to_owned(), name.to_owned());
            }
        }
    }
    let files = file_names(archive)?;
    let mut products = Vec::new();
    let mut applications = HashMap::new();
    for path in &files {
        let Some(manufacturer) = path.strip_suffix("/Hardware.xml") else {
            continue;
        };
        let Some(document) = document(archive, path)? else {
            continue;
        };
        let translated: HashMap<_, _> =
            translations(&document.root, language).into_iter().collect();
        let mut all = Vec::new();
        collect(&document.root, "Hardware", &mut all);
        for hardware in all {
            let list = |list: &'static str, name: &'static str| {
                let lists = hardware.elements().filter(move |e| e.name == list);
                let entries = lists.flat_map(Element::elements);
                entries.filter(move |e| e.name == name)
            };
            for program in list("Hardware2Programs", "Hardware2Program") {
                let reference = program
                    .elements()
                    .find(|e| e.name == "ApplicationProgramRef")
                    .and_then(|e| e.attribute("RefId"));
                let (Some(program_id), Some(application)) = (program.attribute("Id"), reference)
                else {
                    continue;
                };
                let file = format!("{manufacturer}/{application}.xml");
                if !files.contains(&file) {
                    continue;
                }
                if !applications.contains_key(application) {
                    let known = application_name(archive, &file, application)?;
                    applications.insert(application.to_owned(), known);
                }
                let Some((application, version)) = applications[application].clone() else {
                    continue;
                };
                let media = program.attribute("MediumTypes").unwrap_or_default();
                for product in list("Products", "Product") {
                    let Some(id) = product.attribute("Id") else {
                        continue;
                    };
                    let name = translated.get(&(id, "Text")).copied();
                    let name = name.or_else(|| product.attribute("Text"));
                    products.push(Product {
                        id: id.to_owned(),
                        program_id: program_id.to_owned(),
                        manufacturer: names
                            .get(manufacturer)
                            .map_or(manufacturer, String::as_str)
                            .to_owned(),
                        name: name.unwrap_or_default().to_owned(),
                        order_number: product
                            .attribute("OrderNumber")
                            .unwrap_or_default()
                            .to_owned(),
                        application: application.clone(),
                        application_version: version,
                        media: media.split_whitespace().map(str::to_owned).collect(),
                    });
                }
            }
        }
    }
    products.sort_by(|a, b| {
        let key = |p: &Product| (p.manufacturer.clone(), p.order_number.clone());
        key(a).cmp(&key(b))
    });
    Ok(products)
}

/// Name and version of an application program.
fn application_name(
    archive: &[u8],
    path: &str,
    id: &str,
) -> Result<Option<(String, Option<u32>)>, Error> {
    let Some(document) = document(archive, path)? else {
        return Ok(None);
    };
    let mut found = Vec::new();
    collect(&document.root, "ApplicationProgram", &mut found);
    let program = found.into_iter().find(|e| e.attribute("Id") == Some(id));
    Ok(program.map(|program| {
        let version = program.attribute("ApplicationVersion");
        (
            program.attribute("Name").unwrap_or_default().to_owned(),
            version.and_then(|version| version.parse().ok()),
        )
    }))
}
