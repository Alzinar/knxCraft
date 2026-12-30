//! Lists the KNXnet/IP interfaces in the local network. Sends nothing to the bus.

fn main() -> Result<(), knx_ip::Error> {
    let mut last = Vec::new();
    knx_ip::search(&mut |found| last = found.to_vec())?;
    for found in last {
        let secure = match found.needs_secure {
            Some(true) => "with KNX IP Secure",
            Some(false) => "without KNX IP Secure",
            None => "does not tell about KNX IP Secure",
        };
        let (individual, name) = (&found.individual_address, &found.name);
        println!("{}  {individual}  {name}  {secure}", found.address);
    }
    Ok(())
}
