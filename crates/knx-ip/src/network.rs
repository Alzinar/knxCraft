//! Finds new devices on the bus and gives them an individual address.

use std::time::{Duration, Instant};

use crate::cemi::{Data, INDICATION, to_all};
use crate::{Access, Device, Error, Tunnel};

/// Individual address of a device that never got one, 15.15.255.
pub const NO_ADDRESS: u16 = 0xFFFF;
/// How long devices have time to answer a question to all.
const ANSWER_TIME: Duration = Duration::from_secs(3);
/// How long a device may take to start.
const START_TIME: Duration = Duration::from_secs(60);

/// The addresses of the devices whose programming button was pressed. Two new
/// devices give the same address twice. Nothing in the devices can change.
pub fn in_programming_mode(tunnel: &mut Tunnel) -> Result<Vec<u16>, Error> {
    tunnel.send(&to_all(&[0x01, 0x00]))?;
    let end = Instant::now() + ANSWER_TIME;
    let mut found = Vec::new();
    while let Some(cemi) = tunnel.receive(end)? {
        if let Some(data) = Data::parse(&cemi)
            && data.message == INDICATION
            && data.to_group
            && data.destination == 0
            && data.tpdu == [0x01, 0x40]
        {
            found.push(data.source);
        }
    }
    Ok(found)
}

/// Whether a device answers at this address. Nothing in it can change.
pub fn is_used(tunnel: &mut Tunnel, address: u16) -> Result<bool, Error> {
    let result = Device::connect(tunnel, address, Access::ReadOnly)
        .and_then(|mut device| device.descriptor());
    match result {
        // A device that refuses the connection is there too.
        Ok(_) | Err(Error::DeviceDisconnected) => Ok(true),
        // Other timeouts are about the interface and say nothing about devices.
        Err(Error::Timeout(
            "device on the bus" | "acknowledgement of the device" | "answer of the device",
        )) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Gives the address to the only device in programming mode, which has to be a
/// new one, and ends its programming mode.
///
/// Repeats all checks first. If the device has the address already, only its
/// programming mode ends.
pub fn assign_address(tunnel: &mut Tunnel, address: u16) -> Result<(), Error> {
    check_new_device(&in_programming_mode(tunnel)?, address)?;
    let used = is_used(tunnel, address)?;
    // Asked last, so that there is little time for somebody to press a button.
    let found = in_programming_mode(tunnel)?;
    check_new_device(&found, address)?;
    if found != [address] {
        if used {
            return Err(Error::AddressInUse(address));
        }
        let [high, low] = address.to_be_bytes();
        tunnel.send(&to_all(&[0x00, 0xC0, high, low]))?;
        if in_programming_mode(tunnel)? != [address] {
            return Err(Error::Timeout("device with its new address"));
        }
    }
    let mut device = Device::connect(tunnel, address, Access::ReadWrite)?;
    device.descriptor()?;
    device.restart()?;
    let end = Instant::now() + START_TIME;
    while !is_used(tunnel, address)? {
        if Instant::now() > end {
            return Err(Error::Timeout("device after its restart"));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

/// Fails unless exactly one device is in programming mode, and has no address
/// yet or this one.
pub fn check_new_device(found: &[u16], address: u16) -> Result<(), Error> {
    match found {
        [] => Err(Error::Timeout("device in programming mode")),
        [one] if [NO_ADDRESS, address].contains(one) => Ok(()),
        [other] => Err(Error::NotNew(*other)),
        _ => Err(Error::SeveralDevices(found.len())),
    }
}
