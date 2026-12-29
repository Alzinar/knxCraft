//! Adds an address to an exported project and saves it as a new file.
//!
//! `cargo run --example edit -- <in.knxproj> <out.knxproj> <address> <name>`

use knx_project::{GroupAddress, ProjectFile};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [source, target, address, name] = &args[..] else {
        return Err("give input, output, address and name".into());
    };
    if std::path::Path::new(target).exists() {
        return Err("the output file already exists".into());
    }
    let mut project = ProjectFile::open(source)?;
    let address = GroupAddress::parse(address, project.groups().style())?;
    let id = project.groups_mut().add_group(address, name, None)?;
    project.save(target)?;
    println!("added {id}");
    Ok(())
}
