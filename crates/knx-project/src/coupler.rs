//! Which group addresses a line or area coupler lets through: its filter table.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::devices::find_devices;
use crate::links::{index_groups, last_part};
use crate::program::collect;
use crate::xml::Element;
use crate::{Error, GroupAddress, GroupAddresses, ProjectFile};

/// Group addresses in order, or the reason why they are not known.
pub type FilterTable = Result<Vec<GroupAddress>, String>;

/// Whether devices of this system type, such as `MV-0912`, are couplers between
/// two lines with twisted pair.
pub(crate) fn is_coupler(system_type: &str) -> bool {
    system_type.starts_with("MV-09")
}

impl ProjectFile {
    /// The group addresses that a coupler has to let through.
    pub fn filter_table(&self, device_id: &str) -> Result<FilterTable, Error> {
        filter_table(self.groups(), device_id)
    }
}

/// An address goes through if devices on both sides of the coupler use it, or if
/// the user has set that for it or for its main or middle group.
pub(crate) fn filter_table(groups: &GroupAddresses, device_id: &str) -> Result<FilterTable, Error> {
    let root = groups.root();
    let mut devices = Vec::new();
    find_devices(root, ["-", "-"], &mut devices);
    let id = |element: &Element| element.attribute("Id").map(str::to_owned);
    let coupler = devices
        .iter()
        .find(|(_, e)| id(e).as_deref() == Some(device_id));
    let (address, _) = coupler.ok_or_else(|| Error::NotFound(device_id.to_owned()))?;
    let parts: Vec<&str> = address.split('.').collect();
    // An area coupler is in the main line 0, and has all lines of its area below.
    let below = match parts[..] {
        [area, _, _] | [_, area, _] if area == "-" => None,
        [area, "0", "0"] if area != "0" => Some(format!("{area}.")),
        [area, line, "0"] if line != "0" => Some(format!("{area}.{line}.")),
        _ => None,
    };
    let Some(below) = below else {
        return Ok(Err(format!(
            "a coupler with the address {address}. Only the address 0 of a line is supported"
        )));
    };
    let mut additional = Vec::new();
    collect(root, "AdditionalGroupAddresses", &mut additional);
    if additional
        .iter()
        .any(|list| list.elements().next().is_some())
    {
        return Ok(Err(
            "group addresses that were added to a line by hand".to_owned()
        ));
    }

    let mut known = HashMap::new();
    index_groups(groups.ranges()?, &mut known);
    let mut sides = [HashSet::new(), HashSet::new()];
    // Devices without a line are on no side.
    for (address, device) in devices
        .iter()
        .filter(|(address, _)| !address.starts_with('-'))
    {
        linked(device, &mut sides[usize::from(address.starts_with(&below))]);
    }
    let mut passing = BTreeSet::new();
    unfiltered(root, false, &mut passing);
    let both = sides[0].intersection(&sides[1]).copied();
    let addresses: BTreeMap<u16, GroupAddress> = both
        .chain(passing)
        .filter_map(|id| known.get(id))
        .map(|group| (group.address.raw(), group.address))
        .collect();
    Ok(Ok(addresses.into_values().collect()))
}

/// The group addresses of all group objects and of the tunnels of an interface.
fn linked<'a>(element: &'a Element, found: &mut HashSet<&'a str>) {
    let links = element.attribute("Links").unwrap_or_default();
    let old = element.attribute("GroupAddressRefId");
    found.extend(links.split_whitespace().chain(old).map(last_part));
    element.elements().for_each(|child| linked(child, found));
}

/// The setting of a main or middle group counts for all addresses in it.
fn unfiltered<'a>(element: &'a Element, is_set: bool, found: &mut BTreeSet<&'a str>) {
    for child in element.elements() {
        let is_set = is_set || matches!(child.attribute("Unfiltered"), Some("true" | "1"));
        match (child.name.as_str(), child.attribute("Id")) {
            ("GroupAddress", Some(id)) if is_set => {
                found.insert(last_part(id));
            }
            _ => unfiltered(child, is_set, found),
        }
    }
}
