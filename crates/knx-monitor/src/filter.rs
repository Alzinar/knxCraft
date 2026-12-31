//! Which telegrams the user wants to see.

use std::collections::{BTreeSet, HashSet};

use crate::{Column, Names, Row, Telegram};

/// All parts have to fit. An empty part fits everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// A text that the column has to contain, in the order of [`Column::ALL`].
    /// After `=`, it has to be the whole text. Case does not matter.
    pub columns: [String; 7],
    /// The telegram is for one of these group addresses.
    pub groups: BTreeSet<u16>,
    /// IDs of locations. A device in one of them has sent the telegram, or
    /// listens to its group address.
    pub places: BTreeSet<String>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn matcher(&self, names: &Names) -> Matcher {
        let patterns = Column::ALL.into_iter().filter_map(|column| {
            let text = self.columns[column as usize].trim().to_lowercase();
            let (text, is_exact) = match text.strip_prefix('=') {
                Some(exact) => (exact.trim_start().to_owned(), true),
                None => (text, false),
            };
            (is_exact || !text.is_empty()).then_some((column, text, is_exact))
        });
        let places = (!self.places.is_empty()).then(|| {
            let (mut devices, mut groups) = (HashSet::new(), HashSet::new());
            for members in names.members(&self.places) {
                devices.extend(&members.devices);
                groups.extend(&members.groups);
            }
            (devices, groups)
        });
        Matcher {
            patterns: patterns.collect(),
            groups: self.groups.iter().copied().collect(),
            places,
        }
    }
}

/// A filter that is ready for many telegrams.
pub struct Matcher {
    patterns: Vec<(Column, String, bool)>,
    groups: HashSet<u16>,
    /// Addresses of the devices and groups in the wanted places.
    places: Option<(HashSet<u16>, HashSet<u16>)>,
}

impl Matcher {
    pub fn accepts(&self, telegram: &Telegram, row: &Row) -> bool {
        let content = &telegram.content;
        let group = telegram.group();
        let is_in = |groups: &HashSet<u16>| group.is_some_and(|group| groups.contains(&group));
        if !self.groups.is_empty() && !is_in(&self.groups) {
            return false;
        }
        if let Some((devices, groups)) = &self.places {
            let is_for_device = !content.to_group && devices.contains(&content.destination);
            if !devices.contains(&content.source) && !is_for_device && !is_in(groups) {
                return false;
            }
        }
        self.patterns.iter().all(|(column, wanted, is_exact)| {
            let text = row.text(*column).trim().to_lowercase();
            if *is_exact {
                text == *wanted
            } else {
                text.contains(wanted)
            }
        })
    }
}
