//! Reads group addresses and checks that nothing is lost. Prints counts only,
//! so that it can be used with a private project.
//!
//! `cargo run --example check -- <0.xml or store file G>`

use knx_project::{GroupAddressStyle, GroupAddresses, GroupRange};

fn count(ranges: &[GroupRange]) -> (usize, usize) {
    ranges.iter().fold((ranges.len(), 0), |(r, g), range| {
        let (inner_r, inner_g) = count(&range.ranges);
        (r + inner_r, g + inner_g + range.groups.len())
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("give the path of a file")?;
    let source = std::fs::read_to_string(path)?;
    let groups = GroupAddresses::open(&source, "P-0000-0", GroupAddressStyle::ThreeLevel, 0)?;
    let (ranges, addresses) = count(&groups.ranges()?);
    println!("groups: {ranges}, group addresses: {addresses}");
    println!("written back unchanged: {}", groups.to_xml() == source);
    Ok(())
}
