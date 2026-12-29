//! The tools for new devices in the project.

use knx_project::Product;
use serde_json::{Value, json};

use crate::tools::{Arguments, Outcome, Server, text, tool};

pub fn list() -> Vec<Value> {
    let project = json!({ "type": "string", "description": "Handle from open_project" });
    let language = json!({
        "type": "string",
        "description": "Language of the product texts, such as de or en. Default: en"
    });
    vec![
        tool(
            "list_products",
            "Lists the products that a new device can be made of. These are the ones that the \
             project has product data for, because it has or had such a device.",
            [true, false],
            json!({ "project": project, "language": language }),
            vec!["project"],
        ),
        tool(
            "add_device",
            "Adds a device with the default settings of its product to the opened project. \
             Neither the file nor a real device changes.",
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
                "name": { "type": "string" }
            }),
            vec!["project", "address", "product", "name"],
        ),
    ]
}

impl Server {
    pub(crate) fn list_products(&mut self, arguments: &Arguments) -> Outcome {
        let language = arguments.language()?;
        let products = self.project(arguments)?.file.products(language);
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
        Ok(json!({ "products": products.iter().map(describe).collect::<Vec<_>>() }))
    }

    pub(crate) fn add_device(&mut self, arguments: &Arguments) -> Outcome {
        let address = arguments.text("address")?;
        let id = arguments.text("product")?;
        let program = arguments.optional("program")?;
        let name = arguments.text("name")?;
        let file = &mut self.project(arguments)?.file;
        let mut products = file.products("en").map_err(text)?;
        products.retain(|p| p.id == id && program.is_none_or(|program| p.program_id == program));
        let product = match &products[..] {
            [product] => product,
            [] => return Err(format!("no product {id}, see list_products")),
            _ => return Err("the product has several programs, so program is needed".into()),
        };
        file.add_device(address, product, name).map_err(text)?;
        Ok(json!({
            "added": address,
            "name": name,
            "product": product.name,
            "note": "The device exists only in the project. Programming a new device is not \
                supported yet.",
        }))
    }
}
