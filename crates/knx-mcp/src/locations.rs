//! The tools for buildings, floors, rooms and other locations.

use std::collections::HashMap;

use knx_project::{Place, PlaceKind, Property, location_types};
use serde_json::{Value, json};

use crate::tools::{Arguments, Outcome, Server, text, tool};

const TYPES: [&str; 9] = [
    "Building",
    "BuildingPart",
    "Floor",
    "Room",
    "Corridor",
    "Stairway",
    "DistributionBoard",
    "Area",
    "Ground",
];

pub fn list() -> Vec<Value> {
    let project = json!({ "type": "string", "description": "Handle from open_project" });
    vec![
        tool(
            "list_locations",
            "Lists the buildings with their floors, rooms and other locations, and the devices \
             in them.",
            [true, false],
            json!({ "project": project }),
            vec!["project"],
        ),
        tool(
            "add_location",
            "Adds a building, floor, room or other location to the opened project. edit_device \
             moves devices into it.",
            [false, false],
            json!({
                "project": project,
                "type": { "type": "string", "enum": TYPES },
                "name": { "type": "string" },
                "parent": {
                    "type": "string",
                    "description": "ID of the location around it, from list_locations. Without \
                        it, the new location is at the top, which is possible for Building, Area \
                        and Ground"
                },
                "number": { "type": "string", "description": "For example a room number" },
                "description": { "type": "string" }
            }),
            vec!["project", "type", "name"],
        ),
        tool(
            "edit_location",
            "Changes the name, number or description of a building, floor, room or other location \
             in the opened project.",
            [false, false],
            json!({
                "project": project,
                "location": { "type": "string", "description": "ID from list_locations" },
                "name": { "type": "string", "description": "New name" },
                "number": {
                    "type": "string",
                    "description": "New number, for example of a room. An empty text removes it"
                },
                "description": {
                    "type": "string",
                    "description": "New description. An empty text removes it"
                }
            }),
            vec!["project", "location"],
        ),
    ]
}

impl Server {
    pub(crate) fn list_locations(&mut self, arguments: &Arguments) -> Outcome {
        let file = &self.project(arguments)?.file;
        let devices = file.devices("en").map_err(text)?;
        let names = devices
            .into_iter()
            .map(|device| (device.id, format!("{} {}", device.address, device.name)));
        let names: HashMap<String, String> = names.collect();
        let places = file.buildings();
        let places = places.iter().map(|place| describe(place, &names));
        Ok(json!({ "locations": places.collect::<Vec<_>>() }))
    }

    pub(crate) fn add_location(&mut self, arguments: &Arguments) -> Outcome {
        let kind = arguments.text("type")?;
        let name = arguments.text("name")?;
        let parent = arguments.optional("parent")?;
        let project = &mut self.project(arguments)?.file;
        let places = project.buildings();
        let around = parent.map(|id| find(&places, id)).transpose()?;
        let allowed = location_types(around.map(kind_of));
        if !allowed.contains(&kind) {
            let place = around.map_or("the top", |place| place.name.as_str());
            return Err(match allowed {
                [] => format!("{place} cannot contain other locations"),
                _ => format!(
                    "{kind} is not possible in {place}, only {}",
                    allowed.join(", ")
                ),
            });
        }
        // A copy, so that nothing is added if a part is not possible.
        let mut file = project.clone();
        let id = file.add_location(parent, kind, name).map_err(text)?;
        describe_location(&mut file, &id, arguments)?;
        *project = file;
        Ok(json!({ "added": id, "type": kind, "name": name }))
    }

    pub(crate) fn edit_location(&mut self, arguments: &Arguments) -> Outcome {
        let id = arguments.text("location")?;
        let project = &mut self.project(arguments)?.file;
        find(&project.buildings(), id)?;
        // A copy, so that either all changes are made or none.
        let mut file = project.clone();
        let mut is_changed = describe_location(&mut file, id, arguments)?;
        if let Some(name) = arguments.optional("name")? {
            file.set_property(id, Property::Name, name).map_err(text)?;
            is_changed = true;
        }
        if !is_changed {
            return Err("name, number or description is needed".into());
        }
        let places = file.buildings();
        let place = find(&places, id)?;
        let answer = json!({
            "id": id,
            "name": place.name,
            "number": place.number,
            "description": place.description,
        });
        *project = file;
        Ok(answer)
    }
}

/// Sets number and description. Returns whether one of them was given.
fn describe_location(
    file: &mut knx_project::ProjectFile,
    id: &str,
    arguments: &Arguments,
) -> Result<bool, String> {
    let mut is_given = false;
    for (name, property) in [
        ("number", Property::Number),
        ("description", Property::Description),
    ] {
        if let Some(value) = arguments.optional(name)? {
            file.set_property(id, property, value).map_err(text)?;
            is_given = true;
        }
    }
    Ok(is_given)
}

pub(crate) fn find<'a>(places: &'a [Place], id: &str) -> Result<&'a Place, String> {
    fn search<'a>(places: &'a [Place], id: &str) -> Option<&'a Place> {
        places.iter().find_map(|place| match place.id == id {
            true => Some(place),
            false => search(&place.places, id),
        })
    }
    search(places, id).ok_or_else(|| format!("no location {id}, see list_locations"))
}

fn kind_of(place: &Place) -> &str {
    match &place.kind {
        PlaceKind::Space(kind) => kind,
        PlaceKind::Area => "Area",
        PlaceKind::Line => "Line",
    }
}

fn describe(place: &Place, devices: &HashMap<String, String>) -> Value {
    let inside = place.places.iter().map(|place| describe(place, devices));
    let names = place.devices.iter().filter_map(|id| devices.get(id));
    json!({
        "id": place.id,
        "type": kind_of(place),
        "name": place.name,
        "number": place.number,
        "description": place.description,
        "devices": names.collect::<Vec<_>>(),
        "locations": inside.collect::<Vec<_>>(),
    })
}
