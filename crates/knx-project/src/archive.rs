use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::Arc;

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

use crate::devices::{self, Device};
use crate::password::Password;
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
///
/// A project that was opened with a password is saved with the same password.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    /// Shared, because an edit works on a copy of the project.
    archive: Arc<Vec<u8>>,
    /// Set if the project is protected.
    protection: Option<Protection>,
    id: String,
    name: String,
    info_path: String,
    info: Document,
    installation_path: String,
    installation_xml: String,
    groups: GroupAddresses,
}

/// A protected project is an encrypted archive inside the exported one.
#[derive(Debug, Clone)]
struct Protection {
    /// Path of the encrypted archive, for example `P-04EE.zip`.
    path: String,
    password: Password,
}

impl ProjectFile {
    /// Opens a project without a password. A protected project gives
    /// [`Error::PasswordProtected`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::from_bytes(fs::read(path).map_err(io_error)?)
    }

    /// Opens a project with the password chosen in ETS. The password is not
    /// used if the project is not protected.
    pub fn open_with_password(path: impl AsRef<Path>, password: &str) -> Result<Self, Error> {
        Self::from_bytes_with_password(fs::read(path).map_err(io_error)?, password)
    }

    pub fn from_bytes(archive: Vec<u8>) -> Result<Self, Error> {
        Self::read(archive, None)
    }

    pub fn from_bytes_with_password(archive: Vec<u8>, password: &str) -> Result<Self, Error> {
        Self::read(archive, Some(password))
    }

    fn read(archive: Vec<u8>, password: Option<&str>) -> Result<Self, Error> {
        let mut zip = open_zip(&archive)?;
        let location = find_project(&zip)?;
        let id = location.id;
        let (protection, info_path, installation_path, info, installation_xml);
        if location.protected {
            // An empty password cannot protect a project in ETS.
            let password = password
                .filter(|password| !password.is_empty())
                .ok_or(Error::PasswordProtected)?;
            let password = Password::new(password);
            let inner = read_file(&mut zip, &location.path, None)?;
            let mut inner = open_zip(&inner)?;
            info_path = inner
                .file_names()
                .find(|name| name.eq_ignore_ascii_case("project.xml"))
                .ok_or(Error::NotAProject)?
                .to_owned();
            installation_path = "0.xml".to_owned();
            info = read_text(&mut inner, &info_path, Some(&password))?;
            installation_xml = read_text(&mut inner, &installation_path, Some(&password))?;
            protection = Some(Protection {
                path: location.path,
                password,
            });
        } else {
            info_path = location.path;
            installation_path = format!("{id}/0.xml");
            info = read_text(&mut zip, &info_path, None)?;
            installation_xml = read_text(&mut zip, &installation_path, None)?;
            protection = None;
        }
        drop(zip);

        let info = Document::parse(&info)?;
        let information = information(&info.root)?;
        let name = required(information, "Name")?.to_owned();
        let style: GroupAddressStyle = required(information, "GroupAddressStyle")?.parse()?;
        let last_used_puid = match information.attribute("LastUsedPuid") {
            Some(value) => value
                .parse()
                .map_err(|_| invalid(information, "LastUsedPuid"))?,
            None => 0,
        };

        let groups =
            GroupAddresses::open(&installation_xml, &format!("{id}-0"), style, last_used_puid)?;
        Ok(Self {
            archive: Arc::new(archive),
            protection,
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

    /// Whether the project is protected with a password.
    pub fn is_protected(&self) -> bool {
        self.protection.is_some()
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
        self.read_devices(language, None)
    }

    /// One device by its ID, for example `P-04EE-0_DI-3`. This is faster than
    /// reading all of them.
    pub fn device(&self, device_id: &str, language: &str) -> Result<Device, Error> {
        let devices = self.read_devices(language, Some(device_id))?;
        let device = devices.into_iter().next();
        device.ok_or_else(|| Error::NotFound(device_id.to_owned()))
    }

    /// A file outside the protected part, such as product data.
    pub(crate) fn document(&self, path: &str) -> Result<Option<Document>, Error> {
        document(&self.archive, path)
    }

    /// The files as they were opened, with the product data that was added.
    pub(crate) fn archive(&self) -> &Arc<Vec<u8>> {
        &self.archive
    }

    pub(crate) fn set_archive(&mut self, archive: Arc<Vec<u8>>) {
        self.archive = archive;
    }

    fn read_devices(&self, language: &str, only: Option<&str>) -> Result<Vec<Device>, Error> {
        let mut zip = open_zip(&self.archive)?;
        devices::read(&self.groups, language, only, &mut |path| {
            if zip.index_for_name(path).is_none() {
                return Ok(None);
            }
            Document::parse(&read_text(&mut zip, path, None)?).map(Some)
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
            return Ok(self.archive.to_vec());
        }
        let mut info = self.info.clone();
        let element = information_mut(&mut info.root)?;
        if element.attribute("LastUsedPuid").is_some() {
            let puid = self.groups.last_used_puid().to_string();
            element.set_attribute("LastUsedPuid", &puid, "");
        }
        let info = info.to_xml();

        let edited = [
            (self.installation_path.as_str(), installation.as_bytes()),
            (self.info_path.as_str(), info.as_bytes()),
        ];
        match &self.protection {
            None => replace_files(&self.archive, &edited, None),
            Some(Protection { path, password }) => {
                let inner = read_file(&mut open_zip(&self.archive)?, path, None)?;
                let inner = replace_files(&inner, &edited, Some(password))?;
                replace_files(&self.archive, &[(path, &inner)], None)
            }
        }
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

struct Location {
    id: String,
    /// The project information or, if protected, the encrypted archive.
    path: String,
    protected: bool,
}

fn find_project(zip: &Zip) -> Result<Location, Error> {
    let mut found = None;
    for name in zip.file_names() {
        let (id, protected) = match name.split_once('/') {
            Some((folder, file)) if file.eq_ignore_ascii_case("project.xml") => (folder, false),
            None if name.to_ascii_lowercase().ends_with(".zip") => (&name[..name.len() - 4], true),
            _ => continue,
        };
        if !id.starts_with("P-") {
            continue;
        }
        if found.is_some() {
            return Err(Error::NotAProject);
        }
        found = Some(Location {
            id: id.to_owned(),
            path: name.to_owned(),
            protected,
        });
    }
    found.ok_or(Error::NotAProject)
}

/// One file of an archive, if it is there.
pub(crate) fn document(archive: &[u8], path: &str) -> Result<Option<Document>, Error> {
    let text = text_file(archive, path)?;
    text.map(|text| Document::parse(&text)).transpose()
}

pub(crate) fn text_file(archive: &[u8], path: &str) -> Result<Option<String>, Error> {
    let mut zip = open_zip(archive)?;
    if zip.index_for_name(path).is_none() {
        return Ok(None);
    }
    read_text(&mut zip, path, None).map(Some)
}

pub(crate) fn file_names(archive: &[u8]) -> Result<Vec<String>, Error> {
    let zip = open_zip(archive)?;
    Ok(zip.file_names().map(str::to_owned).collect())
}

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn open_zip(archive: &[u8]) -> Result<Zip<'_>, Error> {
    ZipArchive::new(Cursor::new(archive)).map_err(zip_error)
}

/// Copies an archive and replaces the content of some files. Those that it does
/// not have yet are added. With a password, the new content is encrypted.
pub(crate) fn replace_files(
    archive: &[u8],
    replacements: &[(&str, &[u8])],
    password: Option<&Password>,
) -> Result<Vec<u8>, Error> {
    let mut source = open_zip(archive)?;
    let mut target = ZipWriter::new(Cursor::new(Vec::new()));
    let options = || {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        match password {
            Some(password) => {
                options.with_aes_encryption_bytes(AesMode::Aes256, password.aes_key())
            }
            None => options,
        }
    };
    let is_new = |path: &str| source.index_for_name(path).is_none();
    let new: Vec<_> = replacements
        .iter()
        .filter(|(path, _)| is_new(path))
        .collect();
    for index in 0..source.len() {
        let aes = is_aes(&mut source, index)?;
        let entry = source.by_index_raw(index).map_err(zip_error)?;
        let name = entry.name().to_owned();
        let time = entry.last_modified();
        let encrypted = entry.encrypted();
        let replacement = replacements.iter().find(|(path, _)| *path == name);
        let decrypted;
        let content = match replacement {
            Some((_, content)) => *content,
            // ETS 5 used an encryption that zip cannot copy.
            None if encrypted && !aes => {
                drop(entry);
                decrypted = read_file(&mut source, &name, password)?;
                &decrypted
            }
            None => {
                target.raw_copy_file(entry).map_err(zip_error)?;
                continue;
            }
        };
        let mut options = options();
        if let Some(time) = time {
            options = options.last_modified_time(time);
        }
        target.start_file(name, options).map_err(zip_error)?;
        target.write_all(content).map_err(io_error)?;
    }
    for (path, content) in new {
        target.start_file(*path, options()).map_err(zip_error)?;
        target.write_all(content).map_err(io_error)?;
    }
    Ok(target.finish().map_err(zip_error)?.into_inner())
}

/// ETS 6 encrypts with AES, ETS 4 and 5 with the older ZipCrypto.
fn is_aes(zip: &mut Zip, index: usize) -> Result<bool, Error> {
    let info = zip
        .get_aes_verification_key_and_salt(index)
        .map_err(zip_error)?;
    Ok(info.is_some())
}

fn read_file(zip: &mut Zip, path: &str, password: Option<&Password>) -> Result<Vec<u8>, Error> {
    let index = zip
        .index_for_name(path)
        .ok_or_else(|| Error::Archive(format!("{path} is missing")))?;
    let aes = is_aes(zip, index)?;
    let encrypted = zip.by_index_raw(index).map_err(zip_error)?.encrypted();
    let key = match password {
        Some(password) if encrypted => Some(if aes {
            password.aes_key()
        } else {
            password.zip_crypto_key()
        }),
        _ => None,
    };
    let entry = match key {
        Some(key) => zip.by_index_decrypt(index, key),
        None => zip.by_index(index),
    }
    .map_err(zip_error)?;
    let mut content = Vec::new();
    entry
        .take(MAX_UNPACKED + 1)
        .read_to_end(&mut content)
        .map_err(io_error)?;
    if content.len() as u64 > MAX_UNPACKED {
        return Err(Error::Archive(format!("{path} is too large")));
    }
    Ok(content)
}

fn read_text(zip: &mut Zip, path: &str, password: Option<&Password>) -> Result<String, Error> {
    String::from_utf8(read_file(zip, path, password)?)
        .map_err(|_| Error::Archive(format!("{path} is not valid UTF-8")))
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

fn zip_error(error: ZipError) -> Error {
    match error {
        ZipError::InvalidPassword => Error::WrongPassword,
        error => Error::Archive(error.to_string()),
    }
}

pub(crate) fn io_error(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}
