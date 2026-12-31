//! The tools for group addresses and their links.

use std::collections::HashMap;

use knx_project::{
    DatapointType, Device, Error, GroupAddress, GroupAddressStyle, GroupAddresses, GroupObject,
    GroupRange,
};
use serde_json::{Value, json};

use crate::tools::{Arguments, Outcome, Server, find, text, tool};

const NOT_PROGRAMMED: &str = "Only the project in memory has changed. The devices keep their old \
    group addresses until they are programmed, each device with its own plan.";

pub fn list() -> Vec<Value> {
    let project = json!({ "type": "string", "description": "Handle from open_project" });
    let group = json!({
        "type": "string",
        "description": "A group address in the style of the project, such as 1/2/3, or a main or \
            middle group, such as 1 or 1/2. In projects with free style, a group is a range such \
            as 1-2047"
    });
    let datapoint_type = json!({
        "type": "string",
        "description": "Such as 1.001 or DPT-1. Only for a group address"
    });
    let link = |more: &[(&str, Value)]| {
        let mut properties = json!({
            "project": project,
            "address": {
                "type": "string",
                "description": "Individual address of the device, such as 1.1.5"
            },
            "object": {
                "type": "string",
                "description": "Number or ID of the group object, from get_device"
            },
            "group_address": { "type": "string", "description": "Such as 1/2/3" }
        });
        for (name, schema) in more {
            properties[name] = schema.clone();
        }
        properties
    };
    vec![
        tool(
            "list_group_addresses",
            "Lists the main and middle groups and the group addresses, with the group objects \
             that are linked to them.",
            [true, false],
            json!({
                "project": project,
                "search": {
                    "type": "string",
                    "description": "Only group addresses that contain this text, also in their \
                        groups and linked group objects"
                },
                "language": {
                    "type": "string",
                    "description": "Language of the product texts, such as de or en. Default: en"
                }
            }),
            vec!["project"],
        ),
        tool(
            "add_group_address",
            "Adds a group address, or a main or middle group. The groups above it have to exist.",
            [false, false],
            json!({
                "project": project,
                "group": group,
                "name": { "type": "string" },
                "description": { "type": "string" },
                "datapoint_type": datapoint_type
            }),
            vec!["project", "group", "name"],
        ),
        tool(
            "edit_group_address",
            "Changes the name or description of a group address or of a main or middle group. For \
             a group address, it can also change the address or the datapoint type. Links stay.",
            [false, false],
            json!({
                "project": project,
                "group": group,
                "name": { "type": "string", "description": "New name" },
                "description": {
                    "type": "string",
                    "description": "New description. An empty text removes it"
                },
                "new_address": {
                    "type": "string",
                    "description": "New group address. The groups above it have to exist"
                },
                "datapoint_type": datapoint_type
            }),
            vec!["project", "group"],
        ),
        tool(
            "delete_group_address",
            "Deletes a group address without links, or an empty main or middle group.",
            [false, true],
            json!({ "project": project, "group": group }),
            vec!["project", "group"],
        ),
        tool(
            "link_group_object",
            "Links a group object of a device to a group address. Objects at the same address \
             need the same size. An object can have several addresses and sends to the first one.",
            [false, false],
            link(&[(
                "sending",
                json!({
                    "type": "boolean",
                    "description": "Make it the address that the object sends to. Also for an \
                        existing link. Default: false"
                }),
            )]),
            vec!["project", "address", "object", "group_address"],
        ),
        tool(
            "unlink_group_object",
            "Removes the link between a group object of a device and a group address. If the \
             object has sent to it, it sends to the next one.",
            [false, true],
            link(&[]),
            vec!["project", "address", "object", "group_address"],
        ),
    ]
}

impl Server {
    pub(crate) fn list_group_addresses(&mut self, arguments: &Arguments) -> Outcome {
        let search = arguments.optional("search")?.unwrap_or("").to_lowercase();
        let language = arguments.language()?;
        let file = &self.project(arguments)?.file;
        let mut linked: HashMap<String, Vec<String>> = HashMap::new();
        for device in file.devices(language).map_err(text)? {
            for object in &device.objects {
                for (position, link) in object.links.iter().enumerate() {
                    let mut line = format!("{} {}: ", device.address, device.name);
                    line += &object_name(object);
                    if position == 0 && object.links.len() > 1 {
                        line += " (sends here)";
                    }
                    linked.entry(link.id.clone()).or_default().push(line);
                }
            }
        }
        let groups = file.groups();
        let mut found = Vec::new();
        let ranges = groups.ranges().map_err(text)?;
        collect(&ranges, groups.style(), &linked, &search, "", &mut found);
        Ok(json!({ "groups": found }))
    }

    pub(crate) fn add_group_address(&mut self, arguments: &Arguments) -> Outcome {
        let name = arguments.text("name")?;
        let description = arguments.optional("description")?;
        let datapoint_type = datapoint_type(arguments)?;
        let file = &mut self.project(arguments)?.file;
        // A copy, so that nothing is added if a part is not possible.
        let mut groups = file.groups().clone();
        let written = arguments.text("group")?;
        let id = match Target::parse(written, groups.style())? {
            Target::Address(address) => groups
                .add_group(address, name, datapoint_type)
                .map_err(|error| explain(error, written))?,
            Target::Range { start, end } => {
                if datapoint_type.is_some() {
                    return Err("only a group address has a datapoint type".into());
                }
                let ranges = groups.ranges().map_err(text)?;
                let parent = match innermost(&ranges, start, end) {
                    Some(parent) => Some(parent.id.clone()),
                    None if written.contains('/') => {
                        return Err(explain(Error::NoRangeFor(start), written));
                    }
                    None => None,
                };
                groups
                    .add_range(parent.as_deref(), start, end, name)
                    .map_err(|error| explain(error, written))?
            }
        };
        if let Some(description) = description {
            groups.set_description(&id, description).map_err(text)?;
        }
        *file.groups_mut() = groups;
        Ok(json!({ "added": written, "name": name }))
    }

    pub(crate) fn edit_group_address(&mut self, arguments: &Arguments) -> Outcome {
        let written = arguments.text("group")?;
        let name = arguments.optional("name")?;
        let description = arguments.optional("description")?;
        let new_address = arguments.optional("new_address")?;
        let datapoint_type = datapoint_type(arguments)?;
        let file = &mut self.project(arguments)?.file;
        // A copy, so that either all changes are made or none.
        let mut groups = file.groups().clone();
        let id = id_of(&groups, written)?;
        let style = groups.style();
        let is_range = matches!(Target::parse(written, style)?, Target::Range { .. });
        if is_range && (new_address.is_some() || datapoint_type.is_some()) {
            return Err(format!(
                "{written} is a group, so only its name and description can change"
            ));
        }
        if name.or(description).or(new_address).is_none() && datapoint_type.is_none() {
            return Err("name, description, new_address or datapoint_type is needed".into());
        }
        if let Some(name) = name {
            groups.rename(&id, name).map_err(text)?;
        }
        if let Some(description) = description {
            groups.set_description(&id, description).map_err(text)?;
        }
        if datapoint_type.is_some() {
            groups
                .set_datapoint_type(&id, datapoint_type)
                .map_err(text)?;
        }
        let mut answer = json!({ "changed": written });
        if let Some(new) = new_address {
            let address = GroupAddress::parse(new, style).map_err(text)?;
            groups
                .set_address(&id, address)
                .map_err(|error| explain(error, new))?;
            answer["new_address"] = json!(new);
            answer["note"] = json!(NOT_PROGRAMMED);
        }
        *file.groups_mut() = groups;
        Ok(answer)
    }

    pub(crate) fn delete_group_address(&mut self, arguments: &Arguments) -> Outcome {
        let written = arguments.text("group")?;
        let groups = self.project(arguments)?.file.groups_mut();
        let id = id_of(groups, written)?;
        match Target::parse(written, groups.style())? {
            Target::Address(_) => groups.remove_group(&id),
            Target::Range { .. } => groups.remove_range(&id),
        }
        .map_err(|error| explain(error, written))?;
        Ok(json!({ "deleted": written }))
    }

    pub(crate) fn link_group_object(&mut self, arguments: &Arguments) -> Outcome {
        let sending = arguments.flag("sending")?;
        self.edit_link(arguments, |file, device, object, group| {
            file.add_link(device, object, group)?;
            if sending {
                file.groups_mut().set_sending_link(device, object, group)?;
            }
            Ok(())
        })
    }

    pub(crate) fn unlink_group_object(&mut self, arguments: &Arguments) -> Outcome {
        self.edit_link(arguments, |file, device, object, group| {
            file.groups_mut().remove_link(device, object, group)
        })
    }

    fn edit_link(
        &mut self,
        arguments: &Arguments,
        edit: impl FnOnce(&mut knx_project::ProjectFile, &str, &str, &str) -> Result<(), Error>,
    ) -> Outcome {
        let file = &mut self.project(arguments)?.file;
        let device = find(file, arguments.text("address")?, "en")?;
        let object = find_object(&device, arguments.text("object")?)?.id.clone();
        let written = arguments.text("group_address")?;
        let style = file.groups().style();
        GroupAddress::parse(written, style).map_err(text)?;
        let group = id_of(file.groups(), written)?;
        edit(file, &device.id, &object, &group).map_err(|error| match error {
            Error::NotFound(_) => format!("the group object is not linked to {written}"),
            error => text(error),
        })?;
        let device = file.device(&device.id, "en").map_err(text)?;
        let links = device.objects.iter().find(|o| o.id == object);
        let links = links.map_or(&[][..], |object| &object.links);
        Ok(json!({
            "group_addresses": links
                .iter()
                .map(|link| format!("{} {}", link.address.format(style), link.name))
                .collect::<Vec<_>>(),
            "note": NOT_PROGRAMMED,
        }))
    }
}

/// What a user calls a group: a group address, or a range of them.
pub(crate) enum Target {
    Address(GroupAddress),
    Range { start: u16, end: u16 },
}

impl Target {
    pub(crate) fn parse(written: &str, style: GroupAddressStyle) -> Result<Self, String> {
        let invalid = || format!("{written} is not a group address or group of this project");
        let parts: Vec<&str> = written.split(['/', '-']).collect();
        let number = |index: usize, max: u16| -> Result<u16, String> {
            let part: &str = parts[index];
            let is_number = part.bytes().all(|b| b.is_ascii_digit());
            let number = part.parse::<u16>().ok();
            number
                .filter(|n| is_number && *n <= max)
                .ok_or_else(invalid)
        };
        let has = |separator| written.matches(separator).count();
        let (start, end) = match (style, has('/'), has('-')) {
            (GroupAddressStyle::Free, 0, 1) => (number(0, u16::MAX)?, number(1, u16::MAX)?),
            (GroupAddressStyle::ThreeLevel | GroupAddressStyle::TwoLevel, 0, 0) => {
                let start = number(0, 31)? << 11;
                (start, start + 2047)
            }
            (GroupAddressStyle::ThreeLevel, 1, 0) => {
                let start = number(0, 31)? << 11 | number(1, 7)? << 8;
                (start, start + 255)
            }
            _ => {
                let address = GroupAddress::parse(written, style).map_err(|_| invalid())?;
                return Ok(Self::Address(address));
            }
        };
        let start = start.max(1);
        Ok(Self::Range { start, end })
    }
}

fn id_of(groups: &GroupAddresses, written: &str) -> Result<String, String> {
    fn address(ranges: &[GroupRange], wanted: GroupAddress) -> Option<&str> {
        ranges.iter().find_map(|range| {
            let own = range.groups.iter().find(|group| group.address == wanted);
            own.map(|group| group.id.as_str())
                .or_else(|| address(&range.ranges, wanted))
        })
    }
    fn range(ranges: &[GroupRange], start: u16, end: u16) -> Option<&str> {
        ranges.iter().find_map(|range_| {
            let is_wanted = range_.start.max(1) == start && range_.end == end;
            is_wanted
                .then_some(range_.id.as_str())
                .or_else(|| range(&range_.ranges, start, end))
        })
    }
    let ranges = groups.ranges().map_err(text)?;
    let id = match Target::parse(written, groups.style())? {
        Target::Address(wanted) => address(&ranges, wanted),
        Target::Range { start, end } => range(&ranges, start, end),
    };
    id.map(str::to_owned)
        .ok_or_else(|| format!("{written} does not exist in the project"))
}

/// The smallest group that contains all of these addresses and more.
fn innermost(ranges: &[GroupRange], start: u16, end: u16) -> Option<&GroupRange> {
    let range = ranges.iter().find(|range| {
        let own = (range.start.max(1), range.end);
        own.0 <= start && end <= own.1 && own != (start, end)
    })?;
    innermost(&range.ranges, start, end).or(Some(range))
}

fn find_object<'a>(device: &'a Device, wanted: &str) -> Result<&'a GroupObject, String> {
    let number = wanted.parse().ok();
    device
        .objects
        .iter()
        .find(|object| object.id == wanted || number.is_some() && object.number == number)
        .ok_or_else(|| format!("{} has no visible group object {wanted}", device.address))
}

fn object_name(object: &GroupObject) -> String {
    match object.number {
        Some(number) => format!("{number} {}, {}", object.name, object.function),
        None => format!("{} (hidden)", object.id),
    }
}

fn collect(
    ranges: &[GroupRange],
    style: GroupAddressStyle,
    linked: &HashMap<String, Vec<String>>,
    search: &str,
    above: &str,
    found: &mut Vec<Value>,
) {
    for range in ranges {
        let written = match style {
            GroupAddressStyle::Free => format!("{}-{}", range.start, range.end),
            GroupAddressStyle::ThreeLevel if range.end - range.start <= 255 => {
                format!("{}/{}", range.start >> 11, range.start >> 8 & 7)
            }
            _ => (range.start >> 11).to_string(),
        };
        let names = format!("{above}{written} {}\n{}\n", range.name, range.description);
        let groups: Vec<Value> = range
            .groups
            .iter()
            .map(|group| {
                json!({
                    "address": group.address.format(style),
                    "name": group.name,
                    "description": group.description,
                    "datapoint_type": group.datapoint_type,
                    "linked_objects": linked.get(&group.id).map_or(&[][..], Vec::as_slice),
                })
            })
            .filter(|group| {
                let all = format!("{names}{group}").to_lowercase();
                all.contains(search)
            })
            .collect();
        let position = found.len();
        collect(&range.ranges, style, linked, search, &names, found);
        // Groups without a match are left out, unless something in them matches.
        let is_wanted = found.len() > position || names.to_lowercase().contains(search);
        if is_wanted || !groups.is_empty() {
            found.insert(
                position,
                json!({
                    "group": written,
                    "name": range.name,
                    "description": range.description,
                    "group_addresses": groups,
                }),
            );
        }
    }
}

fn datapoint_type(arguments: &Arguments) -> Result<Option<DatapointType>, String> {
    let written = arguments.optional("datapoint_type")?;
    written.map(|t| t.parse().map_err(text)).transpose()
}

/// Names the address as the user writes it, instead of its number or ID.
fn explain(error: Error, written: &str) -> String {
    match error {
        Error::AddressInUse(_) => format!("{written} exists already"),
        Error::RangeOverlaps(_) => format!("{written} overlaps a group that exists already"),
        Error::NoRangeFor(_) => {
            format!("the project has no group for {written}, add it with add_group_address first")
        }
        Error::StillReferenced(_) => format!(
            "{written} is still in use. list_group_addresses shows the links, remove them first"
        ),
        Error::RangeNotEmpty(_) => format!("the group {written} is not empty"),
        error => text(error),
    }
}
