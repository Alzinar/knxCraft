//! The tools that add, describe and delete devices in the project.

use knx_project::{Product, ProductFile, ProjectFile, Property};
use serde_json::{Value, json};

use crate::locations;
use crate::tools::{Arguments, Outcome, Server, find, group_object, text, tool};

pub fn list() -> Vec<Value> {
    let project = json!({ "type": "string", "description": "Handle from open_project" });
    let language = json!({
        "type": "string",
        "description": "Language of the product texts, such as de or en. Default: en"
    });
    let address = json!({
        "type": "string",
        "description": "Individual address of the device, such as 1.1.5, or its ID from \
            list_devices"
    });
    let product_file = json!({
        "type": "string",
        "description": "Path of a product file (.knxprod) of the manufacturer. Without it, the \
            products come from the project"
    });
    let location = json!({
        "type": "string",
        "description": "ID of the room or other location, from list_locations"
    });
    vec![
        tool(
            "list_products",
            "Lists the products that a new device can be made of: those of a product file \
             (.knxprod), or those that the project has product data for, because it has or had \
             such a device.",
            [true, false],
            json!({
                "project": project,
                "product_file": product_file,
                "search": {
                    "type": "string",
                    "description": "Only products that contain this text"
                },
                "language": language
            }),
            vec!["project"],
        ),
        tool(
            "add_device",
            "Adds a device with the default settings of its product to the opened project. \
             With product_file, it also copies the data of this product into the project. \
             Neither the files nor a real device change.",
            [false, false],
            json!({
                "project": project,
                "address": {
                    "type": "string",
                    "description": "Free individual address in an existing line, such as 1.1.7"
                },
                "product": { "type": "string", "description": "ID from list_products" },
                "program": {
                    "type": "string",
                    "description": "ID from list_products. Only needed if the product has \
                        several application programs"
                },
                "product_file": product_file,
                "name": { "type": "string" },
                "location": location
            }),
            vec!["project", "address", "product", "name"],
        ),
        tool(
            "edit_device",
            "Changes the name or description of a device in the opened project, or moves it to \
             another room. The real device is not affected.",
            [false, false],
            json!({
                "project": project,
                "address": address,
                "name": { "type": "string", "description": "New name" },
                "description": {
                    "type": "string",
                    "description": "New description. An empty text removes it"
                },
                "location": location
            }),
            vec!["project", "address"],
        ),
        tool(
            "delete_device",
            "Deletes a device with its settings and links from the opened project. This cannot \
             be undone, except by opening the file again. The group addresses stay. The real \
             device is not affected: it keeps its address and goes on working.",
            [false, true],
            json!({
                "project": project,
                "address": address,
                "remove_links": {
                    "type": "boolean",
                    "description": "The user agreed that the links of the device are deleted \
                        too. Only needed if it has links. Default: false"
                }
            }),
            vec!["project", "address"],
        ),
    ]
}

impl Server {
    pub(crate) fn list_products(&mut self, arguments: &Arguments) -> Outcome {
        let language = arguments.language()?;
        let search = arguments.optional("search")?.unwrap_or("").to_lowercase();
        let file = &self.project(arguments)?.file;
        let products = match product_file(arguments)? {
            Some(source) => source.products(language),
            None => file.products(language),
        };
        let products = products.map_err(text)?;
        let describe = |product: &Product| {
            json!({
                "product": product.id,
                "program": product.program_id,
                "manufacturer": product.manufacturer,
                "name": product.name,
                "order_number": product.order_number,
                "application": product.application,
                "application_version": product.application_version,
            })
        };
        let products = products.iter().map(describe);
        let products = products.filter(|p| p.to_string().to_lowercase().contains(&search));
        Ok(json!({ "products": products.collect::<Vec<_>>() }))
    }

    pub(crate) fn add_device(&mut self, arguments: &Arguments) -> Outcome {
        let address = arguments.text("address")?;
        let id = arguments.text("product")?;
        let program = arguments.optional("program")?;
        let name = arguments.text("name")?;
        let location = arguments.optional("location")?;
        let source = product_file(arguments)?;
        let project = &mut self.project(arguments)?.file;
        let products = match &source {
            Some(source) => source.products("en"),
            None => project.products("en"),
        };
        let mut products = products.map_err(text)?;
        products.retain(|p| p.id == id && program.is_none_or(|program| p.program_id == program));
        let product = match &products[..] {
            [product] => product,
            [] => return Err(format!("no product {id}, see list_products")),
            _ => return Err("the product has several programs, so program is needed".into()),
        };
        // A copy, so that nothing is added if a part is not possible.
        let mut file = project.clone();
        if let Some(source) = &source {
            file.import_product(source, product).map_err(text)?;
        }
        let id = file.add_device(address, product, name).map_err(text)?;
        if let Some(location) = location {
            place(&mut file, &id, location)?;
        }
        *project = file;
        Ok(json!({
            "added": address,
            "name": name,
            "product": product.name,
            "note": "The device exists only in the project. plan_commissioning loads it into a real \
                device.",
        }))
    }

    pub(crate) fn edit_device(&mut self, arguments: &Arguments) -> Outcome {
        let name = arguments.optional("name")?;
        let description = arguments.optional("description")?;
        let location = arguments.optional("location")?;
        if name.or(description).or(location).is_none() {
            return Err("name, description or location is needed".into());
        }
        let project = &mut self.project(arguments)?.file;
        let id = find(project, arguments.text("address")?, "en")?.id;
        // A copy, so that either all changes are made or none.
        let mut file = project.clone();
        for (property, value) in [(Property::Name, name), (Property::Description, description)] {
            if let Some(value) = value {
                file.set_property(&id, property, value).map_err(text)?;
            }
        }
        if let Some(location) = location {
            place(&mut file, &id, location)?;
        }
        let device = file.device(&id, "en").map_err(text)?;
        *project = file;
        Ok(json!({
            "address": device.address,
            "name": device.name,
            "description": device.description,
            "location": device.location.join(" / "),
        }))
    }

    pub(crate) fn delete_device(&mut self, arguments: &Arguments) -> Outcome {
        let removes_links = arguments.flag("remove_links")?;
        let file = &mut self.project(arguments)?.file;
        let device = find(file, arguments.text("address")?, "en")?;
        let style = file.groups().style();
        let linked = device.objects.iter().filter(|o| !o.links.is_empty());
        let links: Vec<Value> = linked.map(|object| group_object(object, style)).collect();
        if !links.is_empty() && !removes_links {
            let answer = json!({
                "problem": "Nothing was deleted. The device has links, and these would be \
                    deleted too. Ask the user, and then set remove_links.",
                "device": format!("{} {}", device.address, device.name),
                "group_objects": links,
            });
            return Err(format!("{answer:#}"));
        }
        file.remove_device(&device.id).map_err(text)?;
        self.forget_device(arguments.text("project")?, &device.id);
        Ok(json!({
            "deleted": format!("{} {}", device.address, device.name),
            "deleted_links": links,
            "note": "Only the project in memory has changed. The real device keeps its address, \
                settings and links until it is unloaded or taken off the bus.",
        }))
    }
}

fn product_file(arguments: &Arguments) -> Result<Option<ProductFile>, String> {
    let path = arguments.optional("product_file")?;
    let open = |path| ProductFile::open(path).map_err(|error| format!("{path}: {error}"));
    path.map(open).transpose()
}

fn place(file: &mut ProjectFile, device_id: &str, location: &str) -> Result<(), String> {
    locations::find(&file.buildings(), location)?;
    file.place_device(device_id, location).map_err(text)
}
