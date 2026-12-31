use std::io::{Cursor, Write};
use std::sync::Arc;

use knx_project::{ProjectFile, differences};
use knx_report::{Language, comparison_html, html};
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

#[test]
fn compares_two_projects() {
    let new = sample!("0.xml")
        .replace(r#"P-3_R-1" Value="90""#, r#"P-3_R-1" Value="30""#)
        .replace(r#"Links="GA-2 GA-1""#, r#"Links="GA-1""#)
        .replace(r#"Name="Zentral""#, r#"Name="&lt;b&gt;Alles""#);
    let projects = [open(sample!("0.xml")), open(&new)];
    let [first, second] = &projects;
    let devices = [first, second].map(|project| {
        let devices = project.devices("de").unwrap();
        devices.into_iter().map(Arc::new).collect::<Vec<_>>()
    });
    let difference = differences((first, &devices[0]), (second, &devices[1])).unwrap();
    let files = [(first, "alt.knxproj"), (second, "neu.knxproj")];
    let page = comparison_html(&difference, files, Language::German, "2026-12-31");
    for expected in [
        "</b> neu.knxproj</td>",
        "<h2>Geräte (1)</h2>",
        "<h2>Gruppen (1)</h2>",
        "Dauer</td><td>00:01:30</td><td>00:00:30</td>",
        "<td>1/0/2 Flur<br>1/0/1 Zentral</td><td>1/0/1 &lt;b&gt;Alles</td>",
        "<td>Name</td><td>Zentral</td><td>&lt;b&gt;Alles</td>",
        "<b>1/0/1 &lt;b&gt;Alles</b>",
    ] {
        assert!(page.contains(expected), "{expected}\n{page}");
    }
    assert!(!page.contains("<b>Alles"));

    let same = differences((first, &devices[0]), (first, &devices[0])).unwrap();
    let page = comparison_html(&same, [(first, ""), (first, "")], Language::English, "");
    assert_eq!(page.matches("No differences.").count(), 2);
}
