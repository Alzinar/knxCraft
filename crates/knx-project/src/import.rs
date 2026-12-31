//! Copies products from the files of the manufacturers (`.knxprod`) into a
//! project.
//!
//! A project carries the data of its products, outside the protected part. ETS
//! stores there what the product file has, in the same form: one file per
//! application program, and the hardware and the catalog of each manufacturer.
//! Only the entries of the chosen product are copied. Pictures and other files
//! that come with a product, and the signatures, are not.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::archive::{document, io_error, replace_files, text_file};
use crate::program::collect;
use crate::xml::{Document, Element, Layout};
use crate::{Error, Product, ProjectFile, products};

const MASTER: &str = "knx_master.xml";

/// A file with products of a manufacturer (`.knxprod`).
#[derive(Clone, PartialEq, Eq)]
pub struct ProductFile {
    archive: Vec<u8>,
}

impl std::fmt::Debug for ProductFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProductFile({} bytes)", self.archive.len())
    }
}

impl ProductFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::from_bytes(fs::read(path).map_err(io_error)?)
    }

    pub fn from_bytes(archive: Vec<u8>) -> Result<Self, Error> {
        let files = crate::archive::file_names(&archive)?;
        if !files.iter().any(|path| path.ends_with("/Hardware.xml")) {
            return Err(Error::NotAProductFile);
        }
        Ok(Self { archive })
    }

    /// The products in the file, by manufacturer and order number.
    pub fn products(&self, language: &str) -> Result<Vec<Product>, Error> {
        products::read(&self.archive, language)
    }
}

impl ProjectFile {
    /// Copies the data of a product from its file into the project, so that
    /// [`Self::add_device`] can use it. What the project has already stays.
    pub fn import_product(&mut self, file: &ProductFile, product: &Product) -> Result<(), Error> {
        let missing = || Error::NoProductData(product.program_id.clone());
        let (manufacturer, _) = product.id.split_once('_').ok_or_else(missing)?;
        let is_manufacturer = manufacturer.strip_prefix("M-").is_some_and(is_plain);
        if !is_manufacturer {
            return Err(missing());
        }
        let mut changed = Vec::new();

        let hardware_path = format!("{manufacturer}/Hardware.xml");
        let mut hardware = document(&file.archive, &hardware_path)?.ok_or_else(missing)?;
        keep_only(&mut hardware.root, product);
        let mut programs = Vec::new();
        collect(&hardware.root, "ApplicationProgramRef", &mut programs);
        let programs = programs.iter().filter_map(|e| e.attribute("RefId"));
        let programs: Vec<String> = programs.map(str::to_owned).collect();
        if programs.is_empty() {
            return Err(missing());
        }
        for program in programs {
            // The ID becomes the name of a file.
            let id = program.strip_prefix(manufacturer);
            if !id.is_some_and(is_plain) {
                return Err(missing());
            }
            let path = format!("{manufacturer}/{program}.xml");
            if text_file(self.archive(), &path)?.is_none() {
                let content = text_file(&file.archive, &path)?.ok_or_else(missing)?;
                changed.push((path, content));
            }
        }
        changed.extend(self.merged(&hardware_path, hardware)?);

        let catalog_path = format!("{manufacturer}/Catalog.xml");
        if let Some(mut catalog) = document(&file.archive, &catalog_path)? {
            keep_only(&mut catalog.root, product);
            changed.extend(self.merged(&catalog_path, catalog)?);
        }
        changed.extend(self.with_manufacturer(file, manufacturer)?);

        if !changed.is_empty() {
            let changed: Vec<_> = changed
                .iter()
                .map(|(path, content)| (path.as_str(), content.as_bytes()))
                .collect();
            let archive = replace_files(self.archive(), &changed, None)?;
            self.set_archive(Arc::new(archive));
        }
        Ok(())
    }

    /// The file of the project with the additional entries of `new`. `None` if
    /// it has them all.
    fn merged(&self, path: &str, new: Document) -> Result<Option<(String, String)>, Error> {
        let Some(mut old) = self.document(path)? else {
            return Ok(Some((path.to_owned(), new.to_xml())));
        };
        let layout = old.layout.clone();
        let is_changed = merge(&mut old.root, &new.root, 0, &layout);
        Ok(is_changed.then(|| (path.to_owned(), old.to_xml())))
    }

    /// The master data with the name of the manufacturer, if it is missing. A
    /// project without master data gets that of the product file.
    fn with_manufacturer(
        &self,
        file: &ProductFile,
        id: &str,
    ) -> Result<Option<(String, String)>, Error> {
        let Some(mut own) = self.document(MASTER)? else {
            // Only a project that KnxCraft has created has none.
            let master = text_file(&file.archive, MASTER)?;
            return Ok(master.map(|master| (MASTER.to_owned(), master)));
        };
        let Some(other) = document(&file.archive, MASTER)? else {
            return Ok(None);
        };
        let find = |root: &Element| {
            let mut found = Vec::new();
            collect(root, "Manufacturer", &mut found);
            let found = found.into_iter().find(|e| e.attribute("Id") == Some(id));
            found.cloned()
        };
        let (None, Some(new)) = (find(&own.root), find(&other.root)) else {
            return Ok(None);
        };
        let layout = own.layout.clone();
        let is_list = |e: &Element| e.name == "Manufacturers";
        let Some((list, depth)) = crate::groups::find_mut(&mut own.root, 0, &is_list) else {
            return Ok(None);
        };
        list.append(new, depth, &layout);
        Ok(Some((MASTER.to_owned(), own.to_xml())))
    }
}

/// Whether a part of an ID is safe in the name of a file.
fn is_plain(text: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    !text.is_empty() && text.chars().all(is_plain) && !text.contains("..")
}

/// Removes the entries of all other products from the hardware or the catalog.
fn keep_only(root: &mut Element, product: &Product) {
    remove_others(root, product);
    let mut ids = HashSet::new();
    root.any(&mut |e| {
        ids.extend(e.attribute("Id").map(str::to_owned));
        false
    });
    remove_translations(root, &ids);
}

fn remove_all(element: &mut Element, test: impl Fn(&Element) -> bool) {
    while element.remove(&test).is_some() {}
}

fn remove_others(element: &mut Element, product: &Product) {
    for child in element.elements_mut() {
        remove_others(child, product);
    }
    let is = |e: &Element, attribute, id: &str| e.attribute(attribute) == Some(id);
    remove_all(element, |e| match e.name.as_str() {
        "Product" => !is(e, "Id", &product.id),
        "Hardware2Program" => !is(e, "Id", &product.program_id),
        "Hardware" if e.attribute("Id").is_some() => !e.any(&mut |e| e.name == "Product"),
        "CatalogItem" => {
            !is(e, "ProductRefId", &product.id)
                || !is(e, "Hardware2ProgramRefId", &product.program_id)
        }
        "CatalogSection" => !e.any(&mut |e| e.name == "CatalogItem"),
        _ => false,
    });
}

fn remove_translations(element: &mut Element, ids: &HashSet<String>) {
    for child in element.elements_mut() {
        remove_translations(child, ids);
    }
    remove_all(element, |e| match e.name.as_str() {
        "TranslationElement" => !e.attribute("RefId").is_some_and(|id| ids.contains(id)),
        "TranslationUnit" | "Language" => e.elements().next().is_none(),
        _ => false,
    });
}

/// Adds the elements of `new` that `old` lacks. Returns whether there are any.
fn merge(old: &mut Element, new: &Element, depth: usize, layout: &Layout) -> bool {
    fn key(element: &Element) -> (&str, [Option<&str>; 4]) {
        let names = ["Id", "RefId", "Identifier", "AttributeName"];
        (&element.name, names.map(|name| element.attribute(name)))
    }
    let mut is_changed = false;
    for child in new.elements() {
        let same = old.elements_mut().find(|e| key(e) == key(child));
        is_changed |= match same {
            Some(same) => merge(same, child, depth + 1, layout),
            None => {
                old.append(child.clone(), depth, layout);
                true
            }
        };
    }
    is_changed
}
