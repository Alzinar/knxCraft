//! Writes a made-up project for trying the app.
//!
//! `cargo run -p knx-app --example demo_project -- <new.knxproj> [--protected]`

#[path = "../tests/common/mod.rs"]
mod common;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().ok_or("give the path of the new file")?;
    let is_protected = arguments.next().as_deref() == Some("--protected");
    let mut file = std::fs::File::create_new(&path)?;
    std::io::Write::write_all(&mut file, &common::project(is_protected))?;
    if is_protected {
        println!("{path}: {}", common::PASSWORD);
    }
    Ok(())
}
