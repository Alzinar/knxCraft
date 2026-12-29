use std::io::{Cursor, Write};

use knx_project::ProjectFile;
use knx_report::{Language, html};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

macro_rules! sample {
    ($name:literal) => {
        include_str!(concat!("../../knx-project/tests/fixtures/sample/", $name))
    };
}

fn open(devices: &str) -> ProjectFile {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, content) in [
        ("knx_master.xml", sample!("master.xml")),
        ("M-00FA/Hardware.xml", sample!("hardware.xml")),
        ("M-00FA/M-00FA_A-AF01-10-0000.xml", sample!("program.xml")),
        ("P-0001/project.xml", sample!("project.xml")),
        ("P-0001/0.xml", devices),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    ProjectFile::from_bytes(zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn marks_changes() {
    let devices = sample!("0.xml");
    let old = devices.replace(r#"P-3_R-1" Value="90""#, r#"P-3_R-1" Value="30""#);
    assert_ne!(old, devices);
    let (project, old) = (open(devices), open(&old));
    let page = html(&project, Some(&old), Language::German, "2026-12-29").unwrap();
    assert!(page.contains(
        "<tr class=\"c n\"><td>Dauer</td><td class=\"m\">00:01:30</td><td>00:00:30</td><td>00:01:00</td></tr>"
    ));
    assert_eq!(page.matches("<tr class=\"c").count(), 1);
    assert!(page.contains("geändert, 1 Änderung<"));
    assert!(page.contains("1/0/2 Flur<br>1/0/1 Zentral"));

    let page = html(&project, Some(&project), Language::English, "2026-12-29").unwrap();
    assert!(page.contains("All devices match the reference project."));
}

#[test]
fn text_from_the_project_cannot_become_markup() {
    let attack = "&lt;script&gt;alert(1)&lt;/script&gt;&quot;";
    let devices = sample!("0.xml").replace(r#"Value="Licht""#, &format!("Value=\"{attack}\""));
    let devices = devices.replace("Aktor Flur", attack);
    let page = html(&open(&devices), None, Language::German, "").unwrap();
    assert!(!page.contains("<script>alert"));
    assert!(page.contains("&lt;script&gt;alert(1)"));
    assert!(page.contains("<title>Geräteparameter – Haus &lt;Muster&gt;</title>"));
}
