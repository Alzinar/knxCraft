//! Steps for undoing edits and making them again.

use std::sync::Arc;

use crate::{Error, ProjectFile};

/// The difference between two versions of a project. It holds only the part of
/// the document that differs, so that many steps need little memory.
#[derive(Debug, Clone)]
pub struct Step {
    start: usize,
    /// Length of the part that is replaced.
    length: usize,
    text: String,
    /// The other files, if product data was added.
    archive: Option<Arc<Vec<u8>>>,
}

impl Step {
    fn between(from: &str, to: &str) -> Self {
        let common = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
            a.take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum()
        };
        let start = common(&mut from.chars().zip(to.chars()));
        let (from, to) = (&from[start..], &to[start..]);
        let end = common(&mut from.chars().rev().zip(to.chars().rev()));
        Self {
            start,
            length: from.len() - end,
            text: to[..to.len() - end].to_owned(),
            archive: None,
        }
    }
}

impl ProjectFile {
    /// The step that leads from this version to `other`, which must come from
    /// the same file.
    pub fn step_to(&self, other: &Self) -> Step {
        let step = Step::between(&self.groups().to_xml(), &other.groups().to_xml());
        let is_same = Arc::ptr_eq(self.archive(), other.archive());
        Step {
            archive: (!is_same).then(|| other.archive().clone()),
            ..step
        }
    }

    /// Goes one step. The step must have been made for exactly this version.
    /// Afterwards, a new element does not get the ID of one that was undone.
    pub fn go(&mut self, step: &Step) -> Result<(), Error> {
        let mut xml = self.groups().to_xml();
        let part = step.start..step.start + step.length;
        if xml.get(part.clone()).is_none() {
            return Err(Error::Xml("the step belongs to another version".into()));
        }
        xml.replace_range(part, &step.text);
        self.groups_mut().replace_document(&xml)?;
        if let Some(archive) = &step.archive {
            self.set_archive(archive.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Step;

    #[test]
    fn steps_hold_only_the_difference() {
        for (from, to, text) in [
            ("aXb", "aYYb", "YY"),
            ("aa", "aaa", "a"),
            ("aaa", "aa", ""),
            ("same", "same", ""),
            ("xäy", "xöy", "ö"),
            ("", "a", "a"),
        ] {
            let step = Step::between(from, to);
            assert_eq!(step.text, text);
            let mut result = from.to_owned();
            result.replace_range(step.start..step.start + step.length, &step.text);
            assert_eq!(result, to);
        }
    }
}
