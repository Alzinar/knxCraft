//! Changes to the texts and flags that describe an entry of the project. No
//! device has them in its memory.

use crate::groups::{check_name, find_mut};
use crate::rtf::{plain_text, rich_text};
use crate::{Error, ProjectFile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Property {
    Name,
    /// The number that the user gives a room or another part of a building.
    Number,
    Description,
    Comment,
    InstallationHints,
    Central,
    Unfiltered,
}

impl Property {
    fn attribute(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Number => "Number",
            Self::Description => "Description",
            Self::Comment => "Comment",
            Self::InstallationHints => "InstallationHints",
            Self::Central => "Central",
            Self::Unfiltered => "Unfiltered",
        }
    }

    fn belongs_to(self, element: &str) -> bool {
        match element {
            "DeviceInstance" => matches!(
                self,
                Self::Name | Self::Description | Self::Comment | Self::InstallationHints
            ),
            "Space" | "BuildingPart" => matches!(
                self,
                Self::Name | Self::Number | Self::Description | Self::Comment
            ),
            "Area" | "Line" => matches!(self, Self::Name | Self::Description | Self::Comment),
            "GroupRange" => matches!(
                self,
                Self::Name | Self::Description | Self::Comment | Self::Unfiltered
            ),
            "GroupAddress" => !matches!(self, Self::Number | Self::InstallationHints),
            _ => false,
        }
    }
}

/// New attributes go in front of the next one of these.
const ORDER: [&str; 11] = [
    "Name",
    "Number",
    "Description",
    "ProductRefId",
    "Central",
    "Unfiltered",
    "DatapointType",
    "Security",
    "Comment",
    "InstallationHints",
    "Puid",
];

impl ProjectFile {
    /// Changes a property of a device, a part of a building, an area, a line, a
    /// group address, or a main or middle group. Flags are set with `1`. A
    /// comment loses its formatting if its text changes.
    pub fn set_property(&mut self, id: &str, property: Property, value: &str) -> Result<(), Error> {
        check_name(value)?;
        let not_found = || Error::NotFound(id.to_owned());
        let (root, _) = self.groups_mut().root_mut();
        let has_id = |element: &crate::xml::Element| {
            element.attribute("Id") == Some(id) && property.belongs_to(&element.name)
        };
        let (element, _) = find_mut(root, 0, &has_id).ok_or_else(not_found)?;
        let name = property.attribute();
        let old = element.attribute(name).unwrap_or_default();
        let new = match property {
            Property::Comment | Property::InstallationHints => {
                if plain_text(old) == value {
                    return Ok(());
                }
                rich_text(value)
            }
            Property::Central | Property::Unfiltered => match value {
                "1" => "true".to_owned(),
                _ => String::new(),
            },
            _ => value.to_owned(),
        };
        if new == old {
            return Ok(());
        }
        // ETS leaves out what is empty, except for names.
        if new.is_empty() && property != Property::Name {
            element.remove_attribute(name);
            return Ok(());
        }
        let next = ORDER.iter().skip_while(|n| **n != name).skip(1);
        let next = next.copied().find(|n| element.attribute(n).is_some());
        element.set_attribute(name, &new, next.unwrap_or_default());
        Ok(())
    }
}
