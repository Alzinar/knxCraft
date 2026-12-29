use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::devices::{self, Device};
use crate::xml::{Document, Element};
use crate::{Error, GroupAddressStyle, GroupAddresses};

/// Limit for one unpacked file, so that a damaged or hostile archive cannot
/// use up the memory.
const MAX_UNPACKED: u64 = 1 << 30;

/// An exported ETS project (`.knxproj`).
///
/// Saving copies every file of the archive that was not edited in its original
/// compressed form.
///
/// ETS signs exported projects. The signature is copied unchanged and does not
/// match an edited project, so ETS 6.4.1 refuses to import the result.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    archive: Vec<u8>,
    id: String,
    name: String,
    info_path: String,
    info: Document,
    installation_path: String,
    installation_xml: String,
    groups: GroupAddresses,
}

impl ProjectFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::from_bytes(fs::read(path).map_err(io_error)?)
    }

    pub fn from_bytes(archive: Vec<u8>) -> Result<Self, Error> {
        let mut zip = ZipArchive::new(Cursor::new(archive.as_slice())).map_err(zip_error)?;
        let (info_path, id) = find_project(&zip)?;
        let installation_path = format!("{id}/0.xml");

        let info = Document::parse(&read_text(&mut zip, &info_path)?)?;
        let information = information(&info.root)?;
        let name = required(information, "Name")?.to_owned();
        let style: GroupAddressStyle = required(information, "GroupAddressStyle")?.parse()?;
        let last_used_puid = match information.attribute("LastUsedPuid") {
            Some(value) => value
                .parse()
                .map_err(|_| invalid(information, "LastUsedPuid"))?,
            None => 0,
        };

        let installation_xml = read_text(&mut zip, &installation_path)?;
        let groups =
            GroupAddresses::open(&installation_xml, &format!("{id}-0"), style, last_used_puid)?;
        drop(zip);
        Ok(Self {
            archive,
            id,
            name,
            info_path,
            info,
            installation_path,
            installation_xml,
            groups,
        })
    }

    /// Project ID, for example `P-04EE`.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn groups(&self) -> &GroupAddresses {
        &self.groups
    }

    pub fn groups_mut(&mut self) -> &mut GroupAddresses {
        &mut self.groups
    }

    /// The devices with their settings, in the order of their addresses.
    ///
    /// Texts of the products are given in `language`, a code such as `de`, if
    /// the manufacturer has translated them.
    pub fn devices(&self, language: &str) -> Result<Vec<Device>, Error> {
        let mut zip = ZipArchive::new(Cursor::new(self.archive.as_slice())).map_err(zip_error)?;
        devices::read(&self.groups, language, &mut |path| {
            if zip.index_for_name(path).is_none() {
                return Ok(None);
            }
            Document::parse(&read_text(&mut zip, path)?).map(Some)
        })
    }

    /// Whether both files hold a version of the same ETS project.
    pub(crate) fn is_version_of(&self, other: &Self) -> bool {
        let guid = |project: &Self| -> Option<String> {
            let information = information(&project.info.root).ok()?;
            information.attribute("Guid").map(str::to_owned)
        };
        match (guid(self), guid(other)) {
            (Some(own), Some(other)) => own == other,
            _ => self.id == other.id,
        }
    }

    /// The archive with all edits. Without edits these are the original bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let installation = self.groups.to_xml();
        if installation == self.installation_xml {
            return Ok(self.archive.clone());
        }
        let mut info = self.info.clone();
        let element = information_mut(&mut info.root)?;
        if element.attribute("LastUsedPuid").is_some() {
            let puid = self.groups.last_used_puid().to_string();
            element.set_attribute("LastUsedPuid", &puid, "");
        }
        let info = info.to_xml();

        let mut source =
            ZipArchive::new(Cursor::new(self.archive.as_slice())).map_err(zip_error)?;
        let mut target = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..source.len() {
            let entry = source.by_index_raw(index).map_err(zip_error)?;
            let name = entry.name().to_owned();
            let content = if name == self.installation_path {
                &installation
            } else if name == self.info_path {
                &info
            } else {
                target.raw_copy_file(entry).map_err(zip_error)?;
                continue;
            };
            let mut options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            if let Some(time) = entry.last_modified() {
                options = options.last_modified_time(time);
            }
            target.start_file(name, options).map_err(zip_error)?;
            target.write_all(content.as_bytes()).map_err(io_error)?;
        }
        Ok(target.finish().map_err(zip_error)?.into_inner())
    }

    /// Saves the project. An existing file is replaced only after everything
    /// has been written.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let bytes = self.to_bytes()?;
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(format!(".{}.tmp", std::process::id()));
        let result = fs::File::create_new(&temporary)
            .and_then(|mut file| {
                file.write_all(&bytes)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            // The first error matters more than a failed clean-up.
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(io_error)
    }
}

/// Finds the path of the project information and the project ID.
fn find_project<R: Read + std::io::Seek>(zip: &ZipArchive<R>) -> Result<(String, String), Error> {
    let mut found = None;
    let mut locked = false;
    for name in zip.file_names() {
        match name.split_once('/') {
            Some((folder, file))
                if folder.starts_with("P-") && file.eq_ignore_ascii_case("project.xml") =>
            {
                if found.is_some() {
                    return Err(Error::NotAProject);
                }
                found = Some((name.to_owned(), folder.to_owned()));
            }
            None if name.starts_with("P-") && name.to_ascii_lowercase().ends_with(".zip") => {
                locked = true;
            }
            _ => {}
        }
    }
    match found {
        Some(found) => Ok(found),
        None if locked => Err(Error::PasswordProtected),
        None => Err(Error::NotAProject),
    }
}

fn read_text<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    path: &str,
) -> Result<String, Error> {
    let entry = zip.by_name(path).map_err(zip_error)?;
    let mut text = String::new();
    entry
        .take(MAX_UNPACKED + 1)
        .read_to_string(&mut text)
        .map_err(io_error)?;
    if text.len() as u64 > MAX_UNPACKED {
        return Err(Error::Archive(format!("{path} is too large")));
    }
    Ok(text)
}

fn information(root: &Element) -> Result<&Element, Error> {
    root.elements()
        .filter(|element| element.name == "Project")
        .flat_map(Element::elements)
        .find(|element| element.name == "ProjectInformation")
        .ok_or(Error::NotAProject)
}

fn information_mut(root: &mut Element) -> Result<&mut Element, Error> {
    root.elements_mut()
        .filter(|element| element.name == "Project")
        .flat_map(Element::elements_mut)
        .find(|element| element.name == "ProjectInformation")
        .ok_or(Error::NotAProject)
}

fn required<'a>(element: &'a Element, attribute: &'static str) -> Result<&'a str, Error> {
    element
        .attribute(attribute)
        .ok_or_else(|| invalid(element, attribute))
}

fn invalid(element: &Element, attribute: &'static str) -> Error {
    Error::InvalidAttribute {
        element: element.name.clone(),
        attribute,
    }
}

fn zip_error(error: zip::result::ZipError) -> Error {
    Error::Archive(error.to_string())
}

fn io_error(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}
