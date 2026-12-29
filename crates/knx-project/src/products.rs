//! The products that the project has data for, and new devices of them.

use std::collections::HashMap;

use crate::archive::ProjectFile;
use crate::devices::find_devices;
use crate::groups::find_mut;
use crate::program::{collect, translations};
use crate::xml::Element;
use crate::{Error, GroupAddresses};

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
        let master = self.document("knx_master.xml")?;
        let mut names = HashMap::new();
        if let Some(master) = &master {
            let mut found = Vec::new();
            collect(&master.root, "Manufacturer", &mut found);
            for element in found {
                if let (Some(id), Some(name)) = (element.attribute("Id"), element.attribute("Name"))
                {
                    names.insert(id.to_owned(), name.to_owned());
                }
            }
        }
        let files = self.file_names()?;
        let mut products = Vec::new();
        let mut applications = HashMap::new();
        for path in &files {
            let Some(manufacturer) = path.strip_suffix("/Hardware.xml") else {
                continue;
            };
            let Some(document) = self.document(path)? else {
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
                    let (Some(program_id), Some(application)) =
                        (program.attribute("Id"), reference)
                    else {
                        continue;
                    };
                    let file = format!("{manufacturer}/{application}.xml");
                    if !files.contains(&file) {
                        continue;
                    }
                    if !applications.contains_key(application) {
                        let known = self.application(&file, application)?;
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
    fn application(&self, path: &str, id: &str) -> Result<Option<(String, Option<u32>)>, Error> {
        let Some(document) = self.document(path)? else {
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
}

impl GroupAddresses {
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
        let mut devices = Vec::new();
        find_devices(self.root(), ["-", "-"], &mut devices);
        let in_use = devices.iter().any(|(used, device)| {
            let (used_line, _) = used.rsplit_once('.').unwrap_or_default();
            // Interfaces have more addresses, for their tunnels.
            let mut more = Vec::new();
            collect(device, "Address", &mut more);
            *used == address
                || used_line == format!("{area}.{line}")
                    && more
                        .iter()
                        .any(|e| e.attribute("Address") == Some(&number.to_string()))
        });
        if in_use {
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
