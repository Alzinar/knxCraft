//! Writes the group addresses of an exported project to a file that ETS reads
//! with "Import group addresses".
//!
//! `cargo run --example export_groups -- <in.knxproj> <out.xml>`

use std::io::Write;

use knx_project::ProjectFile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [source, target] = &args[..] else {
        return Err("give input and output".into());
    };
    let xml = ProjectFile::open(source)?.groups().to_ets_import()?;
    // An existing file is not overwritten.
    std::fs::File::create_new(target)?.write_all(xml.as_bytes())?;
    Ok(())
}
