//! Changes one link between a group object and a group address and saves the
//! project as a new file.
//!
//! `cargo run --example link -- <in.knxproj> <out.knxproj> <add|remove|send> <device ID> <object ID> <group address ID>`

use knx_project::ProjectFile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [source, target, action, device, object, group] = &args[..] else {
        return Err("give input, output, action, device, object and group address".into());
    };
    if std::path::Path::new(target).exists() {
        return Err("the output file already exists".into());
    }
    let mut project = ProjectFile::open(source)?;
    match action.as_str() {
        "add" => project.add_link(device, object, group)?,
        "remove" => project.groups_mut().remove_link(device, object, group)?,
        "send" => project
            .groups_mut()
            .set_sending_link(device, object, group)?,
        _ => return Err("the action is add, remove or send".into()),
    }
    project.save(target)?;
    Ok(())
}
