//! Lists the devices of a project with their visible settings and objects.
//!
//! `cargo run --example devices -- <project.knxproj> [language]`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().ok_or("give the path of a project")?;
    let language = arguments.next().unwrap_or_else(|| "en".to_owned());
    for device in knx_project::ProjectFile::open(path)?.devices(&language)? {
        println!(
            "DEVICE\t{}\t{}\t{}",
            device.id, device.address, device.product
        );
        for p in &device.parameters {
            let path = p.path.join(" > ");
            println!(
                "P\t{}\t{path}\t{}\t{} {}",
                p.id,
                p.name,
                p.value_text(),
                p.suffix
            );
        }
        for o in &device.objects {
            let number = o.number.unwrap_or(-1);
            println!(
                "O\t{}\t{number}\t{}\t{}\t{}",
                o.id,
                o.name,
                o.function,
                o.links.len()
            );
        }
    }
    Ok(())
}
