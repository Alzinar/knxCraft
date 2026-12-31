//! Creates an empty project.

use std::hash::{BuildHasher, RandomState};
use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::archive::io_error;
use crate::groups::check_name;
use crate::xml::{Document, Element, Layout};
use crate::{Error, GroupAddressStyle, ProjectFile};

const SCHEMA: &str = "http://knx.org/xml/project/23";

impl ProjectFile {
    /// A project with one building of the same name and the line 1.1, which is
    /// for twisted pair.
    ///
    /// It has no KNX master data, because that belongs to the KNX Association.
    /// [`Self::import_product`] takes it from the first product file.
    pub fn new(name: &str, style: GroupAddressStyle) -> Result<Self, Error> {
        check_name(name)?;
        let (high, low) = (random(), random());
        let id = format!("P-{:04X}", high >> 48);
        let guid = format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            high as u32,
            high >> 32 & 0xFFFF,
            low >> 48 & 0xFFF,
            low >> 60 & 0x3 | 0x8000,
            low & 0xFFFF_FFFF_FFFF,
        );
        let own = |kind: &str| format!("{id}-0_{kind}-1");
        let (area, line, segment, building) = (own("A"), own("L"), own("S"), own("BP"));

        let information = Element::new(
            "ProjectInformation",
            &[
                ("Name", name),
                ("GroupAddressStyle", style.name()),
                ("LastUsedPuid", "4"),
                ("Guid", &guid),
            ],
        );
        let topology = nested(vec![
            Element::new("Topology", &[]),
            Element::new(
                "Area",
                &[("Id", &area), ("Address", "1"), ("Name", ""), ("Puid", "1")],
            ),
            Element::new(
                "Line",
                &[("Id", &line), ("Address", "1"), ("Name", ""), ("Puid", "2")],
            ),
            Element::new(
                "Segment",
                &[
                    ("Id", &segment),
                    ("Number", "0"),
                    ("MediumTypeRefId", "MT-0"),
                    ("Puid", "3"),
                ],
            ),
        ]);
        let locations = nested(vec![
            Element::new("Locations", &[]),
            Element::new(
                "Space",
                &[
                    ("Type", "Building"),
                    ("Id", &building),
                    ("Name", name),
                    ("Puid", "4"),
                ],
            ),
        ]);
        let groups = nested(vec![
            Element::new("GroupAddresses", &[]),
            Element::new("GroupRanges", &[]),
        ]);
        let installation = Element::new(
            "Installation",
            &[
                ("Name", ""),
                ("BCUKey", "4294967295"),
                ("DefaultLine", &line),
            ],
        );
        let installation = with_children(installation, vec![topology, locations, groups]);
        let installation = with_children(Element::new("Installations", &[]), vec![installation]);

        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (file, content) in [("project.xml", information), ("0.xml", installation)] {
            let project = with_children(Element::new("Project", &[("Id", &id)]), vec![content]);
            let root = with_children(Element::new("KNX", &[("xmlns", SCHEMA)]), vec![project]);
            let failed = |error: zip::result::ZipError| Error::Archive(error.to_string());
            let path = format!("{id}/{file}");
            let options = SimpleFileOptions::default();
            archive.start_file(path, options).map_err(failed)?;
            let content = Document::new(root).to_xml();
            archive.write_all(content.as_bytes()).map_err(io_error)?;
        }
        let archive = archive.finish();
        let archive = archive.map_err(|error| Error::Archive(error.to_string()))?;
        Self::from_bytes(archive.into_inner())
    }
}

/// Different each time. It only has to tell projects apart.
fn random() -> u64 {
    RandomState::new().hash_one(std::time::SystemTime::now())
}

fn with_children(mut parent: Element, children: Vec<Element>) -> Element {
    let layout = Layout::default();
    for child in children {
        parent.append(child, 0, &layout);
    }
    parent
}

/// Each element inside the one before it.
fn nested(elements: Vec<Element>) -> Element {
    let mut elements = elements.into_iter().rev();
    let inner = elements.next().expect("there is at least one element");
    elements.fold(inner, |inner, outer| with_children(outer, vec![inner]))
}
