//! Adds products from a made-up product file to the made-up sample project.

use std::io::{Cursor, Write};

use knx_project::{Error, GroupAddressStyle, Product, ProductFile, ProjectFile};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const DEVICES: &str = include_str!("fixtures/sample/0.xml");
const HARDWARE: &str = include_str!("fixtures/sample/hardware.xml");
const MASTER: &str = include_str!("fixtures/sample/master.xml");
const PROGRAM: &str = include_str!("fixtures/sample/program.xml");
const ROOM: &str = "P-0001-0_BP-2";

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn project(devices: &str) -> ProjectFile {
    let archive = zip(&[
        ("knx_master.xml", MASTER),
        ("M-00FA/Hardware.xml", HARDWARE),
        ("M-00FA/M-00FA_A-AF01-10-0000.xml", PROGRAM),
        (
            "P-0001/project.xml",
            include_str!("fixtures/sample/project.xml"),
        ),
        ("P-0001/0.xml", devices),
    ]);
    ProjectFile::from_bytes(archive).unwrap()
}

/// Two products of another manufacturer, each with a program of its own.
fn product_file() -> ProductFile {
    let hardware = |number: &str| {
        let start = HARDWARE.find("<Hardware Id").unwrap();
        let end = HARDWARE.find("</Hardware></Hardware>").unwrap();
        renamed(&HARDWARE[start..end], number) + "</Hardware>"
    };
    let unit = |number: &str| {
        let start = HARDWARE.find("<TranslationUnit").unwrap();
        let end = HARDWARE.find("</Language>").unwrap();
        renamed(&HARDWARE[start..end], number)
    };
    let hardware = format!(
        "<KNX xmlns=\"http://knx.org/xml/project/11\"><ManufacturerData><Manufacturer RefId=\"M-00FB\">\n\
         <Hardware>{}{}</Hardware><Languages><Language Identifier=\"de-DE\">{}{}</Language></Languages>\n\
         </Manufacturer></ManufacturerData></KNX>",
        hardware("1"),
        hardware("2"),
        unit("1"),
        unit("2")
    );
    let item = |n: &str| {
        format!(
            "<CatalogSection Id=\"M-00FB_CS-{n}\" Name=\"Section {n}\"><CatalogItem Id=\"M-00FB_CI-{n}\" \
             ProductRefId=\"M-00FB_H-{n}-1_P-SW{n}\" Hardware2ProgramRefId=\"M-00FB_H-{n}-1_HP-AF0{n}-10-0000\" />\
             </CatalogSection>"
        )
    };
    let catalog = format!(
        "<KNX><ManufacturerData><Manufacturer RefId=\"M-00FB\"><Catalog>{}{}</Catalog></Manufacturer>\
         </ManufacturerData></KNX>",
        item("1"),
        item("2")
    );
    let master = MASTER.replace("M-00FA", "M-00FB").replace("Muster", "Neu");
    let archive = zip(&[
        ("knx_master.xml", &master),
        ("M-00FB/Hardware.xml", &hardware),
        ("M-00FB/Catalog.xml", &catalog),
        (
            "M-00FB/M-00FB_A-AF01-10-0000.xml",
            &PROGRAM.replace("M-00FA", "M-00FB"),
        ),
        ("M-00FB/M-00FB_A-AF02-10-0000.xml", &renamed(PROGRAM, "2")),
    ]);
    ProductFile::from_bytes(archive).unwrap()
}

fn renamed(text: &str, number: &str) -> String {
    text.replace("M-00FA", "M-00FB")
        .replace("H-1-1", &format!("H-{number}-1"))
        .replace("AF01", &format!("AF0{number}"))
        .replace("P-SW2", &format!("P-SW{number}"))
        .replace("SW-2", &format!("SW-{number}"))
}

fn products(file: &ProductFile) -> Vec<Product> {
    file.products("de").unwrap()
}

#[test]
fn adds_a_device_from_a_product_file() {
    let file = product_file();
    let found = products(&file);
    let names: Vec<_> = found.iter().map(|p| p.order_number.as_str()).collect();
    assert_eq!(names, ["SW-1", "SW-2"]);
    assert_eq!(found[0].manufacturer, "Neu & Söhne");
    assert_eq!(found[0].name, "Schaltaktor");

    let original = project(DEVICES);
    let mut edited = original.clone();
    edited.import_product(&file, &found[0]).unwrap();
    // As it is after saving and opening
    let mut edited = ProjectFile::from_bytes(edited.to_bytes().unwrap()).unwrap();
    // Only the chosen product comes along.
    let known = edited.products("de").unwrap();
    assert_eq!(known.len(), 2);
    assert_eq!(known[1], found[0]);
    let id = edited.add_device("1.1.7", &found[0], "Neu").unwrap();
    edited.place_device(&id, ROOM).unwrap();
    let read = ProjectFile::from_bytes(edited.to_bytes().unwrap()).unwrap();
    let device = read.device(&id, "de").unwrap();
    assert!(device.has_product_data && !device.parameters.is_empty());
    assert_eq!(device.manufacturer, "Neu & Söhne");
    assert_eq!(device.location, ["Haus", "Flur"]);
    assert_eq!(read.buildings()[0].places[0].devices.len(), 2);

    // The second one is added to the files that are there now.
    edited.import_product(&file, &found[1]).unwrap();
    assert_eq!(edited.products("de").unwrap()[1..], found[..]);
    // Nothing is added twice.
    let before = edited.to_bytes().unwrap();
    edited.import_product(&file, &found[1]).unwrap();
    assert_eq!(edited.to_bytes().unwrap(), before);
}

#[test]
fn undoing_removes_the_product_data_too() {
    let file = product_file();
    let product = &products(&file)[1];
    let original = project(DEVICES);
    let mut edited = original.clone();
    edited.import_product(&file, product).unwrap();
    edited.add_device("1.1.7", product, "").unwrap();
    let (back, forward) = (edited.step_to(&original), original.step_to(&edited));
    let mut project = edited.clone();
    project.go(&back).unwrap();
    assert_eq!(project.to_bytes(), original.to_bytes());
    project.go(&forward).unwrap();
    assert_eq!(project.products("de"), edited.products("de"));
}

#[test]
fn refuses_other_files_and_unsafe_names() {
    let result = ProductFile::from_bytes(zip(&[("a.txt", "")]));
    assert_eq!(result.unwrap_err(), Error::NotAProductFile);

    // The names of the files in the project come from the IDs in the product.
    let hardware = HARDWARE.replace("M-00FA_A-AF01-10-0000", "M-00FA_A-/../../x");
    let file = ProductFile::from_bytes(zip(&[
        ("M-00FA/Hardware.xml", &hardware),
        (
            "M-00FA/M-00FA_A-/../../x.xml",
            &PROGRAM.replace("M-00FA_A-AF01-10-0000", "M-00FA_A-/../../x"),
        ),
    ]));
    let file = file.unwrap();
    let mut project = project(DEVICES);
    let result = project.import_product(&file, &products(&file)[0]);
    assert!(matches!(result, Err(Error::NoProductData(_))), "{result:?}");
}

#[test]
fn suggests_a_free_address() {
    // The second line has more devices, but none in the room.
    let line = "<Line Id=\"P-0001-0_L-2\" Address=\"2\"><Segment Number=\"0\">\
        <DeviceInstance Id=\"P-0001-0_DI-3\" Address=\"1\" />\
        <DeviceInstance Id=\"P-0001-0_DI-4\" Address=\"2\"><AdditionalAddresses>\
        <Address Address=\"3\" /></AdditionalAddresses></DeviceInstance>\
        <DeviceInstance Id=\"P-0001-0_DI-5\" Address=\"5\" /></Segment></Line></Area>";
    let project = project(&DEVICES.replace("</Area>", line));
    assert_eq!(project.free_address(Some(ROOM)).as_deref(), Some("1.1.1"));
    assert_eq!(project.free_address(None).as_deref(), Some("1.2.4"));
}

#[test]
fn a_device_needs_an_existing_place() {
    let mut project = project(DEVICES);
    let result = project.place_device("P-0001-0_DI-2", "P-0001-0_L-1");
    assert_eq!(result, Err(Error::NotFound("P-0001-0_L-1".to_owned())));
}

#[test]
fn starts_with_an_empty_project() {
    let name = "Haus <Neu> & \"mehr\"";
    let style = GroupAddressStyle::TwoLevel;
    let mut project = ProjectFile::new(name, style).unwrap();
    assert_eq!((project.name(), project.groups().style()), (name, style));
    assert!(
        project.devices("de").unwrap().is_empty() && project.products("de").unwrap().is_empty()
    );
    assert_ne!(project.id(), "");
    assert_eq!(project.free_address(None).as_deref(), Some("1.1.1"));
    let building = project.buildings().remove(0);
    assert_eq!(building.name, name);

    let file = product_file();
    for product in &products(&file) {
        project.import_product(&file, product).unwrap();
        let address = project.free_address(Some(&building.id)).unwrap();
        let id = project.add_device(&address, product, "").unwrap();
        project.place_device(&id, &building.id).unwrap();
    }
    project.groups_mut().add_main_group(1, "Licht").unwrap();
    let project = ProjectFile::from_bytes(project.to_bytes().unwrap()).unwrap();
    let devices = project.devices("de").unwrap();
    let addresses: Vec<_> = devices.iter().map(|d| d.address.as_str()).collect();
    assert_eq!(addresses, ["1.1.1", "1.1.2"]);
    assert_eq!(devices[0].manufacturer, "Neu & Söhne");
    assert_eq!(project.groups().ranges().unwrap().len(), 1);

    assert!(ProjectFile::new("\u{1}", style).is_err());
}
