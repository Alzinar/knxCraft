use std::collections::HashSet;

use crate::rtf::plain_text;
use crate::xml::{Document, Element, Layout};
use crate::{DatapointType, Error, GroupAddress, GroupAddressStyle};

/// Element names of the two places where ETS keeps group addresses.
#[derive(Debug, Clone, Copy)]
struct Names {
    list: &'static str,
    range: &'static str,
    address: &'static str,
    /// Whether the same document contains the devices and their links.
    has_devices: bool,
}

/// File `G` of the local ETS6 project store.
const STORE: Names = Names {
    list: "GRs",
    range: "GR",
    address: "GA",
    has_devices: false,
};

/// `0.xml` in an exported project.
const EXPORT: Names = Names {
    list: "GroupRanges",
    range: "GroupRange",
    address: "GroupAddress",
    has_devices: true,
};

/// A main or middle group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRange {
    pub id: String,
    pub name: String,
    pub description: String,
    pub start: u16,
    pub end: u16,
    pub ranges: Vec<GroupRange>,
    pub groups: Vec<Group>,
}

/// One group address with its description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub description: String,
    pub address: GroupAddress,
    /// As stored. ETS may list several types, separated by spaces.
    pub datapoint_type: Option<String>,
}

/// A group address, or a main or middle group, with all its properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupEntry {
    pub id: String,
    /// 0 for a main group and so on. `None` for a group address.
    pub level: Option<usize>,
    /// The first and last address. Both are the same for a group address.
    pub start: u16,
    pub end: u16,
    pub name: String,
    pub description: String,
    pub comment: String,
    /// As stored. ETS may list several types, separated by spaces.
    pub datapoint_type: String,
    pub central: bool,
    /// Also if a group around it has this setting.
    pub unfiltered: bool,
    /// `Auto`, `On` or `Off`. `None` if the project does not say.
    pub security: Option<String>,
}

/// The group addresses of one project.
///
/// Editing changes only the elements concerned; the rest of the document stays
/// byte for byte the same. A failed operation changes nothing.
#[derive(Debug, Clone)]
pub struct GroupAddresses {
    doc: Document,
    names: Names,
    /// Depth of the list element, with the root at 0.
    list_depth: usize,
    style: GroupAddressStyle,
    installation_id: String,
    last_used_puid: u32,
    /// Highest numbers given to new elements since opening.
    last_range: u32,
    last_group: u32,
    last_device: u32,
    last_space: u32,
}

impl GroupAddresses {
    /// Opens `0.xml` of an exported project or the file `G` of the ETS6 store.
    ///
    /// `installation_id` starts every new ID, for example `P-04EE-0`.
    /// `style` and `last_used_puid` come from the project information, where
    /// ETS keeps them as `GroupAddressStyle` and `LastUsedPuid`.
    pub fn open(
        xml: &str,
        installation_id: &str,
        style: GroupAddressStyle,
        last_used_puid: u32,
    ) -> Result<Self, Error> {
        let doc = Document::parse(xml)?;
        let names = if doc.root.name == "GAs" {
            STORE
        } else {
            EXPORT
        };
        let mut depths = Vec::new();
        find_depths(&doc.root, names.list, 0, &mut depths);
        let [list_depth] = depths[..] else {
            return Err(Error::NoGroupAddressList);
        };
        let this = Self {
            doc,
            names,
            list_depth,
            style,
            installation_id: installation_id.to_owned(),
            last_used_puid,
            last_range: 0,
            last_group: 0,
            last_device: 0,
            last_space: 0,
        };
        this.ranges()?;
        Ok(this)
    }

    pub fn to_xml(&self) -> String {
        self.doc.to_xml()
    }

    /// Takes another version of the same document. The highest numbers given to
    /// new elements stay.
    pub(crate) fn replace_document(&mut self, xml: &str) -> Result<(), Error> {
        let mut new = Self::open(xml, &self.installation_id, self.style, self.last_used_puid)?;
        new.last_range = self.last_range;
        new.last_group = self.last_group;
        new.last_device = self.last_device;
        new.last_space = self.last_space;
        *self = new;
        Ok(())
    }

    pub(crate) fn root(&self) -> &Element {
        &self.doc.root
    }

    pub(crate) fn root_mut(&mut self) -> (&mut Element, &Layout) {
        (&mut self.doc.root, &self.doc.layout)
    }

    /// The group addresses as a file for "Import group addresses" in ETS.
    ///
    /// ETS does not ask for a signature here. The format has no place for
    /// devices, links, comments and security keys, so they are left out.
    ///
    /// ETS adds groups and replaces those with the same address. It deletes
    /// nothing, and `Central` stays on in ETS if it is missing here.
    pub fn to_ets_import(&self) -> Result<String, Error> {
        self.export(None)
    }

    /// Like [`Self::to_ets_import`], but only the group addresses and the main
    /// and middle groups with these IDs, and the groups around them.
    pub fn to_ets_import_of(&self, ids: &HashSet<&str>) -> Result<String, Error> {
        self.export(Some(ids))
    }

    fn export(&self, only: Option<&HashSet<&str>>) -> Result<String, Error> {
        let root = Element::new(
            "GroupAddress-Export",
            &[("xmlns", "http://knx.org/xml/ga-export/01")],
        );
        let mut doc = Document::new(root);
        let layout = doc.layout.clone();
        self.export_children(self.list(), &mut doc.root, 0, false, only, &layout)?;
        Ok(doc.to_xml())
    }

    fn export_children(
        &self,
        source: &Element,
        target: &mut Element,
        depth: usize,
        unfiltered: bool,
        only: Option<&HashSet<&str>>,
        layout: &Layout,
    ) -> Result<(), Error> {
        for element in source.elements() {
            // Like ETS, a group passes this setting on to everything inside it.
            let unfiltered = unfiltered || element.attribute("Unfiltered") == Some("true");
            let mut attributes = vec![("Name", text(element, "Name")?)];
            let is_range = element.name == self.names.range;
            // Name in the project and name in the exported file.
            let optional: &[(&str, &str)] = if is_range {
                for limit in ["RangeStart", "RangeEnd"] {
                    attributes.push((limit, number(element, limit)?.to_string()));
                }
                &[
                    ("Unfiltered", "Unfiltered"),
                    ("Description", "Description"),
                    ("Security", "Security"),
                ]
            } else if element.name == self.names.address {
                let address = read_group(element)?.address;
                attributes.push(("Address", address.format(self.style)));
                &[
                    ("Central", "Central"),
                    ("Unfiltered", "Unfiltered"),
                    ("Description", "Description"),
                    ("DatapointType", "DPTs"),
                    ("Security", "Security"),
                ]
            } else {
                continue;
            };
            for (from, to) in optional {
                let value = match *from {
                    "Unfiltered" if unfiltered => "true".to_owned(),
                    // ETS ignores the types unless commas separate them. It
                    // then takes the first one.
                    "DatapointType" => {
                        let types = element.attribute(from).unwrap_or_default();
                        types.split_whitespace().collect::<Vec<_>>().join(",")
                    }
                    _ => element.attribute(from).unwrap_or_default().to_owned(),
                };
                if !value.is_empty() {
                    attributes.push((to, value));
                }
            }
            let attributes: Vec<_> = attributes.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let name = if is_range {
                "GroupRange"
            } else {
                "GroupAddress"
            };
            let mut new = Element::new(name, &attributes);
            self.export_children(element, &mut new, depth + 1, unfiltered, only, layout)?;
            let id = element.attribute("Id").unwrap_or_default();
            if only.is_some_and(|ids| !ids.contains(id)) && new.elements().next().is_none() {
                continue;
            }
            target.append(new, depth, layout);
        }
        Ok(())
    }

    /// The value that belongs into `LastUsedPuid` of the project information.
    pub fn last_used_puid(&self) -> u32 {
        self.last_used_puid
    }

    pub fn style(&self) -> GroupAddressStyle {
        self.style
    }

    /// The main groups with everything below them, in file order.
    pub fn ranges(&self) -> Result<Vec<GroupRange>, Error> {
        read_ranges(self.list(), self.names)
    }

    /// All main and middle groups and group addresses with their properties.
    /// Each group is followed by what it contains.
    pub(crate) fn entries(&self) -> Result<Vec<GroupEntry>, Error> {
        let mut entries = Vec::new();
        self.collect_entries(self.list(), 0, false, &mut entries)?;
        Ok(entries)
    }

    fn collect_entries(
        &self,
        parent: &Element,
        level: usize,
        unfiltered: bool,
        found: &mut Vec<GroupEntry>,
    ) -> Result<(), Error> {
        let flag = |e: &Element, name| matches!(e.attribute(name), Some("true" | "1"));
        for element in parent.elements() {
            let (level, start, end) = if element.name == self.names.range {
                let limits = ("RangeStart", "RangeEnd");
                let (start, end) = (number(element, limits.0)?, number(element, limits.1)?);
                (Some(level), start, end)
            } else if element.name == self.names.address {
                let address = read_group(element)?.address.raw();
                (None, address, address)
            } else {
                continue;
            };
            let value = |name| element.attribute(name).unwrap_or_default().to_owned();
            // A group passes this setting on to everything inside it.
            let unfiltered = unfiltered || flag(element, "Unfiltered");
            found.push(GroupEntry {
                id: text(element, "Id")?,
                level,
                start,
                end,
                name: text(element, "Name")?,
                description: value("Description"),
                comment: plain_text(&value("Comment")),
                datapoint_type: value("DatapointType"),
                central: flag(element, "Central"),
                unfiltered,
                security: Some(value("Security")).filter(|s| !s.is_empty()),
            });
            if let Some(level) = level {
                self.collect_entries(element, level + 1, unfiltered, found)?;
            }
        }
        Ok(())
    }

    pub fn add_main_group(&mut self, main: u16, name: &str) -> Result<String, Error> {
        if main > 31 {
            return Err(Error::InvalidAddress(main.to_string()));
        }
        let start = main << 11;
        self.add_range(None, start.max(1), start + 2047, name)
    }

    pub fn add_middle_group(
        &mut self,
        main: u16,
        middle: u16,
        name: &str,
    ) -> Result<String, Error> {
        if main > 31 || middle > 7 {
            return Err(Error::InvalidAddress(format!("{main}/{middle}")));
        }
        let start = main << 11 | middle << 8;
        let parent = self
            .ranges()?
            .into_iter()
            .find(|range| (range.start..=range.end).contains(&start.max(1)))
            .ok_or(Error::NoRangeFor(start))?;
        self.add_range(Some(&parent.id), start.max(1), start + 255, name)
    }

    /// Adds a range at the top level or inside the range `parent`.
    pub fn add_range(
        &mut self,
        parent: Option<&str>,
        start: u16,
        end: u16,
        name: &str,
    ) -> Result<String, Error> {
        check_name(name)?;
        if start == 0 || start > end {
            return Err(Error::InvalidRange { start, end });
        }
        let top = self.ranges()?;
        let siblings = match parent {
            None => top,
            Some(id) => {
                let parent = find_range(&top, id).ok_or_else(|| Error::NotFound(id.into()))?;
                if start < parent.start || end > parent.end {
                    return Err(Error::InvalidRange { start, end });
                }
                parent.ranges.clone()
            }
        };
        if let Some(other) = siblings.iter().find(|r| start <= r.end && end >= r.start) {
            return Err(Error::RangeOverlaps(other.id.clone()));
        }
        let (id, puid) = self.new_ids("GR")?;
        let element = Element::new(
            self.names.range,
            &[
                ("Id", &id),
                ("RangeStart", &start.to_string()),
                ("RangeEnd", &end.to_string()),
                ("Name", name),
                ("Puid", &puid.to_string()),
            ],
        );
        self.append(parent, element);
        self.last_used_puid = puid;
        Ok(id)
    }

    /// Adds a group address to the group that contains it.
    pub fn add_group(
        &mut self,
        address: GroupAddress,
        name: &str,
        datapoint_type: Option<DatapointType>,
    ) -> Result<String, Error> {
        check_name(name)?;
        let top = self.ranges()?;
        check_free(&top, address)?;
        let parent = self.range_for(&top, address)?;
        let (id, puid) = self.new_ids("GA")?;
        let mut element = Element::new(
            self.names.address,
            &[
                ("Id", &id),
                ("Address", &address.raw().to_string()),
                ("Name", name),
                ("Puid", &puid.to_string()),
            ],
        );
        if let Some(datapoint_type) = datapoint_type {
            element.set_attribute("DatapointType", &datapoint_type.to_string(), "Puid");
        }
        self.append(Some(&parent), element);
        self.last_used_puid = puid;
        Ok(id)
    }

    /// Renames a group address, or a main or middle group.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), Error> {
        check_name(name)?;
        self.element_mut(id)?.set_attribute("Name", name, "Puid");
        Ok(())
    }

    /// Changes the description of a group address, or of a main or middle
    /// group. An empty one is removed, as in ETS.
    pub fn set_description(&mut self, id: &str, description: &str) -> Result<(), Error> {
        check_name(description)?;
        let element = self.element_mut(id)?;
        if description.is_empty() {
            element.remove_attribute("Description");
            return Ok(());
        }
        // ETS writes it behind the name.
        let next = [
            "Central",
            "Unfiltered",
            "DatapointType",
            "Security",
            "Comment",
            "Puid",
        ];
        let next = next.into_iter().find(|n| element.attribute(n).is_some());
        element.set_attribute("Description", description, next.unwrap_or_default());
        Ok(())
    }

    pub fn set_datapoint_type(
        &mut self,
        id: &str,
        datapoint_type: Option<DatapointType>,
    ) -> Result<(), Error> {
        self.group(id)?;
        let element = self.element_mut(id)?;
        match datapoint_type {
            Some(value) => element.set_attribute("DatapointType", &value.to_string(), "Puid"),
            None => element.remove_attribute("DatapointType"),
        }
        Ok(())
    }

    /// Gives a group another address and moves it to the matching group.
    pub fn set_address(&mut self, id: &str, address: GroupAddress) -> Result<(), Error> {
        let current = self.group(id)?.address;
        if current == address {
            return Ok(());
        }
        let top = self.ranges()?;
        check_free(&top, address)?;
        let new_parent = self.range_for(&top, address)?;
        let value = address.raw().to_string();
        if self.range_for(&top, current).ok().as_ref() == Some(&new_parent) {
            self.element_mut(id)?.set_attribute("Address", &value, "");
        } else {
            let mut element = self.take(id)?;
            element.set_attribute("Address", &value, "");
            self.append(Some(&new_parent), element);
        }
        self.unload_linked_devices(id);
        Ok(())
    }

    /// Removes a group address that nothing else in the document uses.
    ///
    /// The file `G` of the ETS6 store does not contain the devices. Whether an
    /// address is in use cannot be seen there, so this always fails for it.
    pub fn remove_group(&mut self, id: &str) -> Result<(), Error> {
        self.group(id)?;
        if !self.names.has_devices {
            return Err(Error::UsesUnknown(id.to_owned()));
        }
        if self.is_referenced(id) {
            return Err(Error::StillReferenced(id.to_owned()));
        }
        self.take(id).map(drop)
    }

    /// Removes an empty main or middle group.
    pub fn remove_range(&mut self, id: &str) -> Result<(), Error> {
        let top = self.ranges()?;
        let range = find_range(&top, id).ok_or_else(|| Error::NotFound(id.to_owned()))?;
        if !range.ranges.is_empty() || !range.groups.is_empty() {
            return Err(Error::RangeNotEmpty(id.to_owned()));
        }
        self.take(id).map(drop)
    }

    fn group(&self, id: &str) -> Result<Group, Error> {
        fn find(ranges: &[GroupRange], id: &str) -> Option<Group> {
            ranges.iter().find_map(|range| {
                let own = range.groups.iter().find(|group| group.id == id).cloned();
                own.or_else(|| find(&range.ranges, id))
            })
        }
        find(&self.ranges()?, id).ok_or_else(|| Error::NotFound(id.to_owned()))
    }

    /// ID of the range that takes the address in the style of this project.
    fn range_for(&self, top: &[GroupRange], address: GroupAddress) -> Result<String, Error> {
        let mut level = 0;
        let mut ranges = top;
        let mut found = None;
        while let Some(range) = ranges
            .iter()
            .find(|range| (range.start..=range.end).contains(&address.raw()))
        {
            level += 1;
            found = Some(range.id.clone());
            ranges = &range.ranges;
        }
        let complete = match self.style {
            GroupAddressStyle::ThreeLevel => level == 2,
            GroupAddressStyle::TwoLevel => level == 1,
            GroupAddressStyle::Free => level >= 1,
        };
        found
            .filter(|_| complete)
            .ok_or(Error::NoRangeFor(address.raw()))
    }

    /// Looks for links to the group address outside of the list itself: ETS6
    /// writes `Links="GA-1 GA-2"`, other places use the complete ID.
    fn is_referenced(&self, id: &str) -> bool {
        let short = id.rsplit_once('_').map_or(id, |(_, short)| short);
        self.doc.root.any(&mut |element| {
            element.attributes().any(|(name, value)| {
                name != "Id"
                    && name != "Name"
                    && value
                        .split_whitespace()
                        .any(|token| token == id || (name == "Links" && token == short))
            })
        })
    }

    /// Numbers that a link still mentions count as used. Otherwise a new group
    /// address could silently take over the links of a deleted one. Like ETS,
    /// this does not give out the number of a deleted element again.
    pub(crate) fn new_ids(&mut self, kind: &str) -> Result<(String, u32), Error> {
        let short = format!("{kind}-");
        let prefix = format!("{}_{short}", self.installation_id);
        let mut last = *self.last_number(kind);
        let mut puid = self.last_used_puid;
        self.doc.root.any(&mut |element| {
            for (name, value) in element.attributes().filter(|(name, _)| *name != "Name") {
                for token in value.split_whitespace() {
                    let number = token.strip_prefix(&prefix).or_else(|| {
                        let token = token.strip_prefix(&short);
                        token.filter(|_| name == "Links")
                    });
                    last = last.max(number.and_then(|n| n.parse().ok()).unwrap_or(0));
                }
            }
            let used = element.attribute("Puid").and_then(|p| p.parse().ok());
            puid = puid.max(used.unwrap_or(0));
            false
        });
        match (last.checked_add(1), puid.checked_add(1)) {
            (Some(number), Some(puid)) => {
                *self.last_number(kind) = number;
                Ok((format!("{prefix}{number}"), puid))
            }
            _ => Err(Error::IdsExhausted),
        }
    }

    /// Takes care that no new device gets the ID of a deleted one.
    pub(crate) fn keep_number_used(&mut self, device_id: &str) {
        let number = device_id.rsplit_once("_DI-").map(|(_, number)| number);
        if let Some(number) = number.and_then(|number| number.parse().ok()) {
            self.last_device = self.last_device.max(number);
        }
    }

    fn last_number(&mut self, kind: &str) -> &mut u32 {
        match kind {
            "GR" => &mut self.last_range,
            "DI" => &mut self.last_device,
            "BP" => &mut self.last_space,
            _ => &mut self.last_group,
        }
    }

    pub(crate) fn set_last_used_puid(&mut self, puid: u32) {
        self.last_used_puid = puid;
    }

    fn list(&self) -> &Element {
        find(&self.doc.root, &|e| e.name == self.names.list).expect("checked in open")
    }

    fn list_mut(&mut self) -> &mut Element {
        let name = self.names.list;
        find_mut(&mut self.doc.root, 0, &|e| e.name == name)
            .expect("checked in open")
            .0
    }

    pub(crate) fn element_mut(&mut self, id: &str) -> Result<&mut Element, Error> {
        find_mut(self.list_mut(), 0, &|e| e.attribute("Id") == Some(id))
            .map(|(element, _)| element)
            .ok_or_else(|| Error::NotFound(id.to_owned()))
    }

    /// `parent` must exist; the callers have looked it up.
    fn append(&mut self, parent: Option<&str>, element: Element) {
        let layout = self.doc.layout.clone();
        let list_depth = self.list_depth;
        let list = self.list_mut();
        match parent {
            None => list.append(element, list_depth, &layout),
            Some(id) => {
                let (parent, depth) =
                    find_mut(list, list_depth, &|e| e.attribute("Id") == Some(id))
                        .expect("the parent exists");
                parent.append(element, depth, &layout);
            }
        }
    }

    fn take(&mut self, id: &str) -> Result<Element, Error> {
        let is_wanted = |e: &Element| e.attribute("Id") == Some(id);
        find_mut(self.list_mut(), 0, &|e| e.elements().any(is_wanted))
            .and_then(|(parent, _)| parent.remove(is_wanted))
            .ok_or_else(|| Error::NotFound(id.to_owned()))
    }
}

pub(crate) fn check_name(name: &str) -> Result<(), Error> {
    let allowed = |c: char| {
        matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
    };
    if name.chars().all(allowed) {
        Ok(())
    } else {
        Err(Error::InvalidName(name.to_owned()))
    }
}

fn check_free(ranges: &[GroupRange], address: GroupAddress) -> Result<(), Error> {
    for range in ranges {
        if range.groups.iter().any(|group| group.address == address) {
            return Err(Error::AddressInUse(address.raw()));
        }
        check_free(&range.ranges, address)?;
    }
    Ok(())
}

fn find_range<'a>(ranges: &'a [GroupRange], id: &str) -> Option<&'a GroupRange> {
    ranges.iter().find_map(|range| {
        if range.id == id {
            Some(range)
        } else {
            find_range(&range.ranges, id)
        }
    })
}

fn find_depths(element: &Element, name: &str, depth: usize, found: &mut Vec<usize>) {
    if element.name == name {
        found.push(depth);
    }
    for child in element.elements() {
        find_depths(child, name, depth + 1, found);
    }
}

fn find<'a>(element: &'a Element, test: &dyn Fn(&Element) -> bool) -> Option<&'a Element> {
    if test(element) {
        return Some(element);
    }
    element.elements().find_map(|child| find(child, test))
}

/// Finds an element and its depth, counted from `depth` for `element`.
pub(crate) fn find_mut<'a>(
    element: &'a mut Element,
    depth: usize,
    test: &dyn Fn(&Element) -> bool,
) -> Option<(&'a mut Element, usize)> {
    if test(element) {
        return Some((element, depth));
    }
    element
        .elements_mut()
        .find_map(|child| find_mut(child, depth + 1, test))
}

fn read_ranges(parent: &Element, names: Names) -> Result<Vec<GroupRange>, Error> {
    parent
        .elements()
        .filter(|element| element.name == names.range)
        .map(|element| {
            let groups = element
                .elements()
                .filter(|child| child.name == names.address)
                .map(read_group)
                .collect::<Result<_, _>>()?;
            Ok(GroupRange {
                id: text(element, "Id")?,
                name: text(element, "Name")?,
                description: description(element),
                start: number(element, "RangeStart")?,
                end: number(element, "RangeEnd")?,
                ranges: read_ranges(element, names)?,
                groups,
            })
        })
        .collect()
}

fn read_group(element: &Element) -> Result<Group, Error> {
    let address =
        GroupAddress::new(number(element, "Address")?).map_err(|_| invalid(element, "Address"))?;
    Ok(Group {
        id: text(element, "Id")?,
        name: text(element, "Name")?,
        description: description(element),
        address,
        datapoint_type: element.attribute("DatapointType").map(str::to_owned),
    })
}

fn description(element: &Element) -> String {
    let description = element.attribute("Description");
    description.unwrap_or_default().to_owned()
}

fn invalid(element: &Element, attribute: &'static str) -> Error {
    let element = element.attribute("Id").unwrap_or(&element.name).to_owned();
    Error::InvalidAttribute { element, attribute }
}

fn text(element: &Element, attribute: &'static str) -> Result<String, Error> {
    element
        .attribute(attribute)
        .map(str::to_owned)
        .ok_or_else(|| invalid(element, attribute))
}

fn number(element: &Element, attribute: &'static str) -> Result<u16, Error> {
    element
        .attribute(attribute)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| invalid(element, attribute))
}
