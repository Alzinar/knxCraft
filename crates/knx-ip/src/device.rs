//! A connection to one device on the bus.

use std::time::{Duration, Instant};

use crate::cemi::{CONFIRMATION, Data, INDICATION, to_device};
use crate::{Error, Tunnel, hex};

const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);
const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(6);
const ATTEMPTS: usize = 4;
/// Every device takes this many bytes of memory in one telegram.
const BLOCK: usize = 12;
/// The same for addresses above 0xFFFF, and for the filter table of a coupler.
pub const USER_BLOCK: usize = 11;
/// The same for the extended memory services.
const EXTENDED_BLOCK: usize = 10;
/// Property of a coupler that clears its filter table.
const PID_FILTER_CONTROL: u8 = 56;

/// What a connection may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Nothing in the device can change. Writes fail before anything is sent.
    ReadOnly,
    ReadWrite,
}

/// The connection is closed when it is dropped.
pub struct Device<'t> {
    tunnel: &'t mut Tunnel,
    address: u16,
    access: Access,
    sent: u8,
    received: u8,
    is_open: bool,
    has_extended_memory: bool,
    /// Answers that came before the acknowledgement of their request.
    early: Vec<Vec<u8>>,
}

impl<'t> Device<'t> {
    pub fn connect(tunnel: &'t mut Tunnel, address: u16, access: Access) -> Result<Self, Error> {
        let mut device = Self {
            tunnel,
            address,
            access,
            sent: 0,
            received: 0,
            is_open: true,
            has_extended_memory: false,
            early: Vec::new(),
        };
        device.send_confirmed(&[0x80])?;
        Ok(device)
    }

    /// From now on, [`Self::read_long_memory`] and
    /// [`Self::write_long_memory_verified`] use the extended memory services.
    /// Only newer devices have them. They need no verify mode.
    pub fn use_extended_memory(&mut self) {
        self.has_extended_memory = true;
    }

    /// The system type of the device, for example `0x0701`.
    pub fn descriptor(&mut self) -> Result<u16, Error> {
        let answer = self.request(0x300, &[], 0x340, &|_| true)?;
        match answer[..] {
            [high, low] => Ok(u16::from_be_bytes([high, low])),
            _ => Err(Error::Protocol(hex(&answer))),
        }
    }

    pub fn read_property(&mut self, object: u8, property: u8, count: u8) -> Result<Vec<u8>, Error> {
        let head = [object, property, count << 4, 1];
        let answer = self.request(0x3D5, &head, 0x3D6, &|a| a.starts_with(&head[..2]))?;
        property_value(object, property, &answer)
    }

    /// Writes a property and returns the value that the device answers.
    pub fn write_property(
        &mut self,
        object: u8,
        property: u8,
        count: u8,
        value: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.check_write()?;
        let head = [object, property, count << 4, 1];
        let request = [&head, value].concat();
        let answer = self.request(0x3D7, &request, 0x3D6, &|a| a.starts_with(&head[..2]))?;
        property_value(object, property, &answer)
    }

    /// Like [`Self::write_property`], for the element at `start` of a list. The
    /// first one is 1.
    pub fn write_property_element(
        &mut self,
        object: u8,
        property: u8,
        start: u8,
        value: &[u8],
    ) -> Result<(), Error> {
        self.check_write()?;
        let head = [object, property, 1 << 4, start];
        let request = [&head, value].concat();
        let fits = |answer: &[u8]| answer.starts_with(&head[..2]) && answer.get(3) == Some(&start);
        let answer = self.request(0x3D7, &request, 0x3D6, &fits)?;
        property_value(object, property, &answer).map(|_| ())
    }

    /// The data type of a property, or `None` if the device does not have it.
    pub fn property_type(&mut self, object: u8, property: u8) -> Result<Option<u8>, Error> {
        let head = [object, property];
        let request = [object, property, 0];
        let answer = self.request(0x3D8, &request, 0x3D9, &|a| a.starts_with(&head))?;
        match answer[..] {
            [_, _, _, _, high, low, _] if [high & 15, low] == [0, 0] => Ok(None),
            [_, _, _, kind, _, _, _] => Ok(Some(kind & 0x3F)),
            _ => Err(Error::Protocol(hex(&answer))),
        }
    }

    /// Like [`Self::read_memory`], also for addresses above 0xFFFF.
    pub fn read_long_memory(&mut self, address: u32, length: usize) -> Result<Vec<u8>, Error> {
        if self.has_extended_memory {
            let mut found = Vec::with_capacity(length);
            while found.len() < length {
                let count = (length - found.len()).min(EXTENDED_BLOCK);
                let head = extended_memory(address as usize + found.len(), count)?;
                let answer = self.extended_request(0x1FD, &head, 0x1FE)?;
                if answer.len() != count {
                    return Err(Error::DeviceRefused(format!("memory {}", hex(&head[1..]))));
                }
                found.extend(answer);
            }
            return Ok(found);
        }
        if let Some(address) = short_address(address, length) {
            return self.read_memory(address, length);
        }
        let mut found = Vec::with_capacity(length);
        while found.len() < length {
            let count = (length - found.len()).min(USER_BLOCK);
            let head = user_memory(address as usize + found.len(), count)?;
            let answer = self.request(0x2C0, &head, 0x2C1, &|a| a.starts_with(&head))?;
            if answer.len() != head.len() + count {
                return Err(Error::DeviceRefused(format!("memory {}", hex(&head))));
            }
            found.extend(&answer[head.len()..]);
        }
        Ok(found)
    }

    /// Like [`Self::write_memory_verified`], for any length and also for
    /// addresses above 0xFFFF.
    pub fn write_long_memory_verified(&mut self, address: u32, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if self.has_extended_memory {
            for (index, block) in data.chunks(EXTENDED_BLOCK).enumerate() {
                let start = address as usize + index * EXTENDED_BLOCK;
                let head = extended_memory(start, block.len())?;
                self.extended_request(0x1FB, &[&head[..], block].concat(), 0x1FC)?;
            }
            return Ok(());
        }
        if let Some(address) = short_address(address, data.len()) {
            for (index, block) in data.chunks(BLOCK).enumerate() {
                self.write_memory_verified(offset_address(address, index * BLOCK)?, block)?;
            }
            return Ok(());
        }
        for (index, block) in data.chunks(USER_BLOCK).enumerate() {
            let head = user_memory(address as usize + index * USER_BLOCK, block.len())?;
            let body = [&head[..], block].concat();
            let answer = self.request(0x2C2, &body, 0x2C1, &|a| a.starts_with(&head))?;
            if answer != body {
                return Err(Error::DeviceRefused(format!("memory {}", hex(&head))));
            }
        }
        Ok(())
    }

    /// The answer has a return code in the place of the number of bytes. 0 is a
    /// success, also 1, which comes with a checksum of what was written.
    fn extended_request(
        &mut self,
        service: u16,
        body: &[u8],
        response: u16,
    ) -> Result<Vec<u8>, Error> {
        let address = &body[1..4];
        let answer = self.request(service, body, response, &|a| a.get(1..4) == Some(address))?;
        match answer[0] {
            0 | 1 => Ok(answer[4..].to_vec()),
            code => Err(Error::DeviceRefused(format!(
                "memory {}, code {code:02X}",
                hex(address)
            ))),
        }
    }

    pub fn read_memory(&mut self, address: u16, length: usize) -> Result<Vec<u8>, Error> {
        let mut found = Vec::with_capacity(length);
        while found.len() < length {
            let count = (length - found.len()).min(BLOCK);
            let start = offset_address(address, found.len())?;
            let head = start.to_be_bytes();
            let service = 0x200 | count as u16;
            let answer = self.request(service, &head, 0x240, &|a| a.starts_with(&head))?;
            if answer.len() != 2 + count {
                return Err(Error::DeviceRefused(format!("memory 0x{start:04X}")));
            }
            found.extend(&answer[2..]);
        }
        Ok(found)
    }

    /// Writes memory and reads it back. Fails if the device has other bytes.
    pub fn write_memory(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        for (index, block) in data.chunks(BLOCK).enumerate() {
            let start = offset_address(address, index * BLOCK)?;
            self.write_memory_unverified(start, block)?;
            if self.read_memory(start, block.len())? != block {
                return Err(Error::DeviceRefused(format!("memory 0x{start:04X}")));
            }
        }
        Ok(())
    }

    /// Writes up to 12 bytes without reading them back, for memory that starts
    /// an action.
    pub fn write_memory_unverified(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > BLOCK {
            return Err(Error::Protocol("length of a memory write".into()));
        }
        let body = [&address.to_be_bytes()[..], data].concat();
        self.send_data(0x280 | data.len() as u16, &body)
    }

    /// Writes up to 12 bytes to a device in verify mode, which answers with what
    /// it has stored. Fails if that differs.
    pub fn write_memory_verified(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > BLOCK {
            return Err(Error::Protocol("length of a memory write".into()));
        }
        let head = address.to_be_bytes();
        let body = [&head[..], data].concat();
        let service = 0x280 | data.len() as u16;
        let answer = self.request(service, &body, 0x240, &|a| a.starts_with(&head))?;
        if answer != body {
            return Err(Error::DeviceRefused(format!("memory 0x{address:04X}")));
        }
        Ok(())
    }

    /// Clears the filter table of a coupler. `object` is the one with its settings.
    pub fn clear_filter_table(&mut self, object: u8) -> Result<(), Error> {
        self.check_write()?;
        let request = [object, PID_FILTER_CONTROL, 0, 1];
        let answer = self.request(0x2C7, &request, 0x2C9, &|a| a.starts_with(&request[..2]))?;
        match answer[..] {
            [_, _, 0, ..] => Ok(()),
            _ => Err(Error::DeviceRefused("clearing the filter table".into())),
        }
    }

    /// Opens the filter table of a coupler for writing.
    pub fn open_filter_table(&mut self) -> Result<(), Error> {
        self.check_write()?;
        self.send_data(0x3C0, &[])
    }

    /// Writes up to 11 bytes of the filter table of a coupler in verify mode, which
    /// answers with what it has stored. Fails if that differs.
    pub fn write_filter_table(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > USER_BLOCK {
            return Err(Error::Protocol("length of a filter table write".into()));
        }
        let [high, low] = address.to_be_bytes();
        let head = [data.len() as u8, high, low];
        let body = [&head[..], data].concat();
        let answer = self.request(0x3C3, &body, 0x3C2, &|a| a.get(1..3) == Some(&head[1..]))?;
        if answer != body {
            return Err(Error::DeviceRefused(format!(
                "filter table 0x{address:04X}"
            )));
        }
        Ok(())
    }

    /// The same for a coupler that does not answer. The caller has to read them again.
    pub fn write_filter_table_unverified(
        &mut self,
        address: u16,
        data: &[u8],
    ) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > USER_BLOCK {
            return Err(Error::Protocol("length of a filter table write".into()));
        }
        let [high, low] = address.to_be_bytes();
        let head = [data.len() as u8, high, low];
        self.send_data(0x3C3, &[&head[..], data].concat())
    }

    /// Reads up to 11 bytes of the filter table of a coupler.
    pub fn read_filter_table(&mut self, address: u16, length: usize) -> Result<Vec<u8>, Error> {
        let length = length.min(USER_BLOCK);
        let [high, low] = address.to_be_bytes();
        let head = [length as u8, high, low];
        let answer = self.request(0x3C1, &head, 0x3C2, &|a| a.get(1..3) == Some(&head[1..]))?;
        if answer.len() != head.len() + length {
            return Err(Error::DeviceRefused(format!(
                "filter table 0x{address:04X}"
            )));
        }
        Ok(answer[head.len()..].to_vec())
    }

    /// Reads up to 11 bytes of the second bus coupling unit of an old coupler.
    pub fn read_second_memory(&mut self, address: u16, length: usize) -> Result<Vec<u8>, Error> {
        let length = length.min(USER_BLOCK);
        let [high, low] = address.to_be_bytes();
        let head = [length as u8, high, low];
        let answer = self.request(0x3C8, &head, 0x3C9, &|a| a.get(1..3) == Some(&head[1..]))?;
        if answer.len() != head.len() + length {
            let place = format!("memory 0x{address:04X} of the second bus coupling unit");
            return Err(Error::DeviceRefused(place));
        }
        Ok(answer[head.len()..].to_vec())
    }

    /// Writes up to 11 bytes of the second bus coupling unit of an old coupler. The
    /// caller has to read them again.
    pub fn write_second_memory(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > USER_BLOCK {
            return Err(Error::Protocol("length of a memory write".into()));
        }
        let [high, low] = address.to_be_bytes();
        let head = [data.len() as u8, high, low];
        self.send_data(0x3CA, &[&head[..], data].concat())
    }

    /// The same in verify mode, which answers with what is stored. Fails if that
    /// differs.
    pub fn write_second_memory_verified(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        self.check_write()?;
        if data.is_empty() || data.len() > USER_BLOCK {
            return Err(Error::Protocol("length of a memory write".into()));
        }
        let [high, low] = address.to_be_bytes();
        let head = [data.len() as u8, high, low];
        let body = [&head[..], data].concat();
        let answer = self.request(0x3CA, &body, 0x3C9, &|a| a.get(1..3) == Some(&head[1..]))?;
        if answer != body {
            let place = format!("memory 0x{address:04X} of the second bus coupling unit");
            return Err(Error::DeviceRefused(place));
        }
        Ok(())
    }

    /// Presents the key that opens a protected device, and returns the access
    /// level: 0 is the highest, 15 the lowest. Nothing in the device changes.
    pub fn authorize(&mut self, key: u32) -> Result<u8, Error> {
        let body = [&[0], &key.to_be_bytes()[..]].concat();
        let answer = self.request(0x3D1, &body, 0x3D2, &|_| true)?;
        match answer[..] {
            [level] => Ok(level),
            _ => Err(Error::Protocol(hex(&answer))),
        }
    }

    /// Restarts the device, which also ends the connection.
    pub fn restart(mut self) -> Result<(), Error> {
        self.check_write()?;
        // The device may restart before it acknowledges.
        let sequence = self.sent;
        self.send_confirmed(&tpdu(sequence, 0x380, &[]))?;
        self.wait(ACK_TIMEOUT, |data| data.tpdu == [0xC2 | sequence << 2])
            .map(|_| ())
            .or_else(|error| match error {
                Error::Timeout(_) | Error::DeviceDisconnected => Ok(()),
                error => Err(error),
            })?;
        // ETS leaves the device this time before it disconnects.
        std::thread::sleep(Duration::from_secs(1));
        Ok(())
    }

    fn check_write(&self) -> Result<(), Error> {
        match self.access {
            Access::ReadWrite => Ok(()),
            Access::ReadOnly => Err(Error::ReadOnly),
        }
    }

    /// Sends a request and returns the data of the answer.
    fn request(
        &mut self,
        service: u16,
        body: &[u8],
        answer: u16,
        fits: &dyn Fn(&[u8]) -> bool,
    ) -> Result<Vec<u8>, Error> {
        self.send_data(service, body)?;
        // Only the memory services have a number of bytes in the last bits.
        let mask = if answer & 0x3C0 == 0x3C0 || answer & 0x3C0 == 0x2C0 {
            0x3FF
        } else {
            0x3C0
        };
        let end = Instant::now() + RESPONSE_TIMEOUT;
        loop {
            let tpdu = match self.early.pop() {
                Some(tpdu) => tpdu,
                None => {
                    let left = end.saturating_duration_since(Instant::now());
                    let data = self.wait(left, |data| data.tpdu[0] & 0xC0 == 0x40);
                    let data = data.map_err(|error| match error {
                        Error::Timeout(_) => Error::Timeout("answer of the device"),
                        error => error,
                    })?;
                    match self.accept(&data.tpdu)? {
                        Some(tpdu) => tpdu,
                        None => continue,
                    }
                }
            };
            let [first, second, body @ ..] = &tpdu[..] else {
                continue;
            };
            let service = u16::from(first & 3) << 8 | u16::from(*second);
            if service & mask == answer & mask && fits(body) {
                return Ok(body.to_vec());
            }
        }
    }

    /// Acknowledges data of the device. `None` for a repeated telegram.
    fn accept(&mut self, tpdu: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let sequence = tpdu[0] >> 2 & 15;
        let is_new = sequence == self.received;
        if !is_new && sequence != self.received.wrapping_sub(1) & 15 {
            return Err(Error::Protocol("sequence number of the device".into()));
        }
        self.send_confirmed(&[0xC2 | sequence << 2])?;
        if is_new {
            self.received = (self.received + 1) & 15;
        }
        Ok(is_new.then(|| tpdu.to_vec()))
    }

    /// Sends numbered data until the device acknowledges it.
    fn send_data(&mut self, service: u16, body: &[u8]) -> Result<(), Error> {
        let sequence = self.sent;
        let tpdu = tpdu(sequence, service, body);
        self.early.clear();
        for _ in 0..ATTEMPTS {
            self.send_confirmed(&tpdu)?;
            let end = Instant::now() + ACK_TIMEOUT;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let data = match self.wait(left, |_| true) {
                    Ok(data) => data,
                    Err(Error::Timeout(_)) => break,
                    Err(error) => return Err(error),
                };
                if data.tpdu == [0xC2 | sequence << 2] {
                    self.sent = (self.sent + 1) & 15;
                    return Ok(());
                }
                if data.tpdu == [0xC3 | sequence << 2] {
                    break;
                }
                if data.tpdu[0] & 0xC0 == 0x40
                    && let Some(answer) = self.accept(&data.tpdu)?
                {
                    self.early.push(answer);
                }
            }
        }
        Err(Error::Timeout("acknowledgement of the device"))
    }

    /// Sends one telegram and waits until it was on the bus.
    fn send_confirmed(&mut self, tpdu: &[u8]) -> Result<(), Error> {
        self.tunnel.send(&to_device(self.address, tpdu))?;
        let end = Instant::now() + CONFIRM_TIMEOUT;
        let mut later = Vec::new();
        let result = loop {
            let Some(cemi) = self.tunnel.receive(end)? else {
                break Err(Error::Timeout("confirmation of the interface"));
            };
            match Data::parse(&cemi) {
                Some(data)
                    if data.message == CONFIRMATION
                        && data.destination == self.address
                        && data.tpdu == tpdu =>
                {
                    break if data.failed {
                        Err(Error::Timeout("device on the bus"))
                    } else {
                        Ok(())
                    };
                }
                _ => later.push(cemi),
            }
        };
        self.tunnel.put_back(later);
        result
    }

    /// The next telegram of this device to us that passes the test.
    fn wait(&mut self, timeout: Duration, test: impl Fn(&Data) -> bool) -> Result<Data, Error> {
        let end = Instant::now() + timeout;
        while let Some(cemi) = self.tunnel.receive(end)? {
            let Some(data) = Data::parse(&cemi) else {
                continue;
            };
            if data.message != INDICATION || data.to_group || data.source != self.address {
                continue;
            }
            if data.tpdu == [0x81] {
                self.is_open = false;
                return Err(Error::DeviceDisconnected);
            }
            if test(&data) {
                return Ok(data);
            }
        }
        Err(Error::Timeout("device"))
    }
}

impl Drop for Device<'_> {
    fn drop(&mut self) {
        if self.is_open {
            let _ = self.send_confirmed(&[0x81]);
        }
    }
}

fn tpdu(sequence: u8, service: u16, body: &[u8]) -> Vec<u8> {
    let first = 0x40 | sequence << 2 | (service >> 8) as u8;
    let mut tpdu = vec![first, service as u8];
    tpdu.extend(body);
    tpdu
}

fn offset_address(address: u16, offset: usize) -> Result<u16, Error> {
    u16::try_from(usize::from(address) + offset)
        .map_err(|_| Error::Protocol("memory address above 0xFFFF".into()))
}

/// The address, if the services with 16 bits reach the whole range.
fn short_address(address: u32, length: usize) -> Option<u16> {
    (address as usize + length <= 0x1_0000).then_some(address as u16)
}

/// What a user memory service starts with: 4 bits of the address, the number of
/// bytes, and the rest of the address.
fn user_memory(address: usize, count: usize) -> Result<[u8; 3], Error> {
    if address + count > 0x10_0000 {
        return Err(Error::Protocol("memory address above 0xFFFFF".into()));
    }
    let [_, high, middle, low] = (address as u32).to_be_bytes();
    Ok([high << 4 | count as u8, middle, low])
}

/// What an extended memory service starts with: the number of bytes and 24 bits
/// of the address.
fn extended_memory(address: usize, count: usize) -> Result<[u8; 4], Error> {
    if address + count > 0x100_0000 {
        return Err(Error::Protocol("memory address above 0xFFFFFF".into()));
    }
    let [_, high, middle, low] = (address as u32).to_be_bytes();
    Ok([count as u8, high, middle, low])
}

fn property_value(object: u8, property: u8, answer: &[u8]) -> Result<Vec<u8>, Error> {
    match answer {
        // A count of zero means that the access failed.
        [_, _, count, _, value @ ..] if count >> 4 != 0 => Ok(value.to_vec()),
        _ => Err(Error::DeviceRefused(format!(
            "property {property} of object {object}"
        ))),
    }
}
