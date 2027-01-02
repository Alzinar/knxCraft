//! Links between the group objects of devices and group addresses.

use std::collections::HashMap;

use crate::devices::{Device, GroupObject, LinkedGroup};
use crate::groups::find_mut;
use crate::xml::Element;
use crate::{Error, Group, GroupAddresses, GroupRange, ProjectFile};

const LIST: &str = "ComObjectInstanceRefs";

/// First project schema that keeps links in the attribute `Links` (ETS 5.7).
const FIRST_SCHEMA: u32 = 20;

/// All group addresses of one group object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// ID of the device, for example `P-04EE-0_DI-3`.
    pub device_id: String,
    /// ID of the group object within the device, for example `O-1_R-1`.
    pub object_id: String,
    /// The first one is the address that the object sends to.
    pub groups: Vec<LinkedGroup>,
}

impl GroupAddresses {
    /// Every group object that has links, in file order.
    ///
    /// The file `G` of the ETS6 store does not contain the devices, so this
    /// fails for it instead of claiming that there are no links.
    pub fn links(&self) -> Result<Vec<Link>, Error> {
        self.check_devices()?;
        let mut groups = HashMap::new();
        index_groups(self.ranges()?, &mut groups);
        let mut found = Vec::new();
        collect_links(self.root(), &groups, &mut found);
        Ok(found)
    }

    /// Removes one link. Removing the sending address makes the next one send.
    pub fn remove_link(
        &mut self,
        device_id: &str,
        object_id: &str,
        group_id: &str,
    ) -> Result<(), Error> {
        self.edit_links(device_id, object_id, None, |links| {
            let position = position(links, group_id)?;
            links.remove(position);
            Ok(())
        })
    }

    /// Makes a linked address the one that the object sends to.
    pub fn set_sending_link(
        &mut self,
        device_id: &str,
        object_id: &str,
        group_id: &str,
    ) -> Result<(), Error> {
        self.edit_links(device_id, object_id, None, |links| {
            let position = position(links, group_id)?;
            links[..=position].rotate_right(1);
            Ok(())
        })
    }

    /// Adds a link behind the existing ones. The caller has checked that the
    /// device has this object.
    fn add_link(
        &mut self,
        device_id: &str,
        object: &GroupObject,
        group_id: &str,
    ) -> Result<(), Error> {
        let mut is_new = false;
        self.edit_links(device_id, &object.id, Some(object), |links| {
            is_new = position(links, group_id).is_err();
            if is_new {
                links.push(last_part(group_id).to_owned());
            }
            Ok(())
        })?;
        // Like ETS, give the address the type of the object if it has none.
        if let Some(datapoint_type) = object.datapoint_type.as_deref().filter(|_| is_new) {
            let group = self.element_mut(group_id)?;
            if group.attribute("DatapointType").is_none() {
                group.set_attribute("DatapointType", datapoint_type, "Puid");
            }
        }
        Ok(())
    }

    fn check_devices(&self) -> Result<(), Error> {
        if self.root().name == "KNX" {
            Ok(())
        } else {
            Err(Error::NoDevices)
        }
    }

    /// Whether devices can be edited in this document.
    pub(crate) fn check_format(&self) -> Result<(), Error> {
        self.check_devices()?;
        let schema = self.root().attribute("xmlns").unwrap_or_default();
        let version = schema.rsplit('/').next().and_then(|v| v.parse().ok());
        if version.is_none_or(|version: u32| version < FIRST_SCHEMA) {
            return Err(Error::OldFormat(schema.to_owned()));
        }
        Ok(())
    }

    /// `create` is the object to add an entry for if the device has none yet.
    fn edit_links(
        &mut self,
        device_id: &str,
        object_id: &str,
        create: Option<&GroupObject>,
        edit: impl FnOnce(&mut Vec<String>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check_format()?;

        let (root, layout) = self.root_mut();
        let is_device =
            |e: &Element| e.name == "DeviceInstance" && e.attribute("Id") == Some(device_id);
        let (device, depth) =
            find_mut(root, 0, &is_device).ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
        let is_object = |e: &Element| is_instance(e, object_id);
        let exists = device.any(&mut |e| is_object(e));

        let mut links: Vec<String> = if exists {
            let (object, _) = find_mut(device, 0, &is_object).expect("just found");
            let links = object.attribute("Links").unwrap_or_default();
            links.split_whitespace().map(str::to_owned).collect()
        } else if create.is_some() {
            Vec::new()
        } else {
            return Err(Error::NotFound(object_id.to_owned()));
        };
        let before = links.clone();
        edit(&mut links)?;
        if links == before {
            return Ok(());
        }

        let links = links.join(" ");
        if exists {
            let (object, _) = find_mut(device, 0, &is_object).expect("just found");
            if links.is_empty() {
                object.remove_attribute("Links");
                remove_unused(device, object_id);
            } else {
                object.set_attribute("Links", &links, "");
            }
        } else {
            let mut attributes = vec![("RefId", object_id)];
            let channel = create.and_then(|object| object.channel_id.as_deref());
            attributes.extend(channel.map(|id| ("ChannelId", id)));
            attributes.push(("Links", &links));
            let new = Element::new("ComObjectInstanceRef", &attributes);
            if !device.elements().any(|e| e.name == LIST) {
                let list = Element::new(LIST, &[]);
                device.insert_after(&["ParameterInstanceRefs"], list, depth, layout);
            }
            let list = device.elements_mut().find(|e| e.name == LIST);
            list.expect("just added").append(new, depth + 1, layout);
        }
        unload(device);
        Ok(())
    }

    /// Notes that the devices with links to a group address have to be
    /// programmed, because the address has changed.
    pub(crate) fn unload_linked_devices(&mut self, group_id: &str) {
        fn visit(element: &mut Element, group: &str) {
            if element.name != "DeviceInstance" {
                element.elements_mut().for_each(|child| visit(child, group));
                return;
            }
            let is_linked = element.any(&mut |e| {
                let links = e.attribute("Links").unwrap_or_default();
                let old = e.attribute("GroupAddressRefId");
                let mut ids = links.split_whitespace().chain(old);
                ids.any(|id| last_part(id) == group)
            });
            if is_linked {
                unload(element);
            }
        }
        visit(self.root_mut().0, last_part(group_id));
    }
}

impl ProjectFile {
    /// Links a visible group object to a group address. The first address of an
    /// object is the one it sends to; a new one goes to the end.
    ///
    /// All objects of a group address must have the same size. An address
    /// without datapoint type takes the type of the object.
    pub fn add_link(
        &mut self,
        device_id: &str,
        object_id: &str,
        group_id: &str,
    ) -> Result<(), Error> {
        let devices = self.devices("en")?;
        self.add_link_among(devices.iter(), device_id, object_id, group_id)
    }

    /// Like [`Self::add_link`], but faster: `devices` are all devices of this
    /// version of the project, which the caller has read already.
    pub fn add_link_among<'a>(
        &mut self,
        devices: impl Iterator<Item = &'a Device> + Clone,
        device_id: &str,
        object_id: &str,
        group_id: &str,
    ) -> Result<(), Error> {
        let not_found = |id: &str| Error::NotFound(id.to_owned());
        let mut groups = HashMap::new();
        index_groups(self.groups().ranges()?, &mut groups);
        if !groups.values().any(|group| group.id == group_id) {
            return Err(not_found(group_id));
        }
        let device = devices.clone().find(|device| device.id == device_id);
        let device = device.ok_or_else(|| not_found(device_id))?;
        // Hidden objects have no number.
        let object = device
            .objects
            .iter()
            .find(|object| object.id == object_id && object.number.is_some())
            .ok_or_else(|| not_found(object_id))?;
        let other = devices
            .flat_map(|device| &device.objects)
            .filter(|other| other.links.iter().any(|link| link.id == group_id))
            .find(|other| {
                let known = !other.size.is_empty() && !object.size.is_empty();
                known && !other.size.eq_ignore_ascii_case(&object.size)
            });
        if let Some(other) = other {
            return Err(Error::SizeMismatch {
                object: object.size.clone(),
                group: other.size.clone(),
            });
        }
        self.groups_mut().add_link(device_id, object, group_id)
    }
}

/// The device itself still has the old links until it is programmed.
fn unload(device: &mut Element) {
    if device.attribute("CommunicationPartLoaded") == Some("true") {
        device.set_attribute("CommunicationPartLoaded", "false", "");
    }
}

/// ETS 5.7 and later write `Links="GA-1 GA-2"`, older versions a list of
/// `Send` and `Receive` elements.
pub(crate) fn read_links(
    instance: &Element,
    groups: &HashMap<String, LinkedGroup>,
) -> Vec<LinkedGroup> {
    let links = instance.attribute("Links").unwrap_or_default();
    let connectors = instance
        .elements()
        .filter(|e| e.name == "Connectors")
        .flat_map(Element::elements)
        .filter_map(|e| e.attribute("GroupAddressRefId"));
    links
        .split_whitespace()
        .chain(connectors)
        .filter_map(|id| groups.get(last_part(id)).cloned())
        .collect()
}

/// Group addresses by the short form of their ID, for example `GA-7`.
pub(crate) fn index_groups(ranges: Vec<GroupRange>, links: &mut HashMap<String, LinkedGroup>) {
    for range in ranges {
        for Group {
            id, name, address, ..
        } in range.groups
        {
            let short = last_part(&id).to_owned();
            links.insert(short, LinkedGroup { id, address, name });
        }
        index_groups(range.ranges, links);
    }
}

fn collect_links(element: &Element, groups: &HashMap<String, LinkedGroup>, found: &mut Vec<Link>) {
    if element.name != "DeviceInstance" {
        for child in element.elements() {
            collect_links(child, groups, found);
        }
        return;
    }
    let objects = element
        .elements()
        .filter(|e| e.name == "ComObjectInstanceRefs")
        .flat_map(Element::elements);
    for object in objects {
        let groups = read_links(object, groups);
        if !groups.is_empty() {
            let reference = object.attribute("RefId").unwrap_or_default();
            found.push(Link {
                device_id: element.attribute("Id").unwrap_or_default().to_owned(),
                object_id: without_program(reference).to_owned(),
                groups,
            });
        }
    }
}

/// Like ETS, removes the entry of an object that has neither links nor any
/// change by the user, and the list when nothing is left in it.
fn remove_unused(device: &mut Element, object_id: &str) {
    let Some(list) = device.elements_mut().find(|e| e.name == LIST) else {
        return;
    };
    list.remove(|e| {
        let mut attributes = e.attributes();
        is_instance(e, object_id)
            && e.elements().next().is_none()
            && attributes.all(|(name, _)| matches!(name, "RefId" | "ChannelId"))
    });
    if list.elements().next().is_none() {
        device.remove(|e| e.name == LIST);
    }
}

fn is_instance(element: &Element, object_id: &str) -> bool {
    element.name == "ComObjectInstanceRef"
        && element.attribute("RefId").map(without_program) == Some(object_id)
}

/// ETS 4 puts the ID of the application program in front, `M-0001_A-1_O-1_R-1`.
fn without_program(id: &str) -> &str {
    match id.splitn(3, '_').collect::<Vec<_>>()[..] {
        [manufacturer, program, rest]
            if manufacturer.starts_with("M-") && program.starts_with("A-") =>
        {
            rest
        }
        _ => id,
    }
}

fn position(links: &[String], group_id: &str) -> Result<usize, Error> {
    links
        .iter()
        .position(|link| last_part(link) == last_part(group_id))
        .ok_or_else(|| Error::NotFound(group_id.to_owned()))
}

pub(crate) fn last_part(id: &str) -> &str {
    id.rsplit_once('_').map_or(id, |(_, last)| last)
}
