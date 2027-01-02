//! A device on the simulated bus, seen from its transport and application layer.
//!
//! It behaves like the system types 0x0021, 0x0701 and 0x0705 in the parts that are
//! needed for programming. What it does was derived from the KNX master data
//! and from recordings of ETS, not from a real device.
//!
//! It also behaves like the system type 0x07B0 (System B), where the device
//! decides where each table and the settings are stored. ETS 6.4.1 has loaded a
//! product of that type into this simulation.

use std::collections::HashMap;
use std::ops::Range;

/// States of a load state machine.
pub const UNLOADED: u8 = 0;
pub const LOADED: u8 = 1;
pub const LOADING: u8 = 2;
pub const LOAD_ERROR: u8 = 3;

const SYSTEM_B: u16 = 0x07B0;
const INTERFACE: u16 = 0x0012;
const COUPLER: u16 = 0x0912;
/// System type that is loaded through its memory.
const MEMORY_CONTROL: u16 = 0x0701;
/// Return codes of the extended memory services.
const SUCCESS: u8 = 0;
const ACCESS_DENIED: u8 = 0xFC;
const NO_SUCH_ADDRESS: u8 = 0xFD;

const PID_OBJECT_TYPE: u8 = 1;
const PID_LOAD_STATE: u8 = 5;
const PID_TABLE_REFERENCE: u8 = 7;
const PID_PROGRAM_VERSION: u8 = 13;
const PID_DEVICE_CONTROL: u8 = 14;
const PID_TABLE: u8 = 23;
const PID_STAMP: u8 = 27;
/// Property of an object of the type 6 that clears the filter table of a coupler.
const PID_FILTER_CONTROL: u8 = 56;
const FILTER_TABLE: Range<usize> = 0x0200..0x2200;
/// Object with the associations.
const ASSOCIATIONS: u8 = 2;
/// Data type of elements with 4 bytes: two for the address, two for the object.
const FOUR_BYTES: u8 = 0x14;
/// Bit of the device control: answer memory writes with the new content.
const VERIFY_MODE: u8 = 4;
/// Individual address of a device that never got one, 15.15.255.
const NO_ADDRESS: u16 = 0xFFFF;
/// The load states of the objects 1 to 4 can also be read here.
const LOAD_STATE_MEMORY: usize = 0xB6EA;
/// Where System B has room for the content of the objects 1 to 5. A real device
/// may choose other places.
const AREAS: [Range<usize>; 5] = [
    0x4000..0x5000,
    0x5000..0x6000,
    0x6000..0x1_0000,
    0x1_0000..0xF_0000,
    0xF_0000..0x10_0000,
];

pub struct SimulatedDevice {
    pub address: u16,
    pub mask_version: u16,
    pub memory: Vec<u8>,
    /// Values by object index and property ID.
    pub properties: HashMap<(u8, u8), Vec<u8>>,
    /// Load states of the objects from 1 on: group addresses, associations,
    /// application, second application. In System B, the group objects come
    /// before the application. Other system types do not use the last one.
    pub load_states: [u8; 5],
    /// Bytes that System B has reserved for the objects 1 to 5.
    pub reserved: [usize; 5],
    /// What was written to the stamps of the objects 1 to 5 in System B. Each
    /// element is about one part of the reserved memory.
    stamps: [Vec<Vec<u8>>; 5],
    /// A coupler with its settings in the memory, as all before 0x0912 are. Some
    /// products of 0x0912 use it like that too.
    pub is_old_coupler: bool,
    /// Memory of the second bus coupling unit in such a coupler.
    pub second_memory: Vec<u8>,
    /// Whether such a coupler clears its filter table when it restarts. It is not known
    /// what real ones do.
    pub clears_filter_table: bool,
    pub restarts: usize,
    /// As after pressing the programming button. Ends with a restart.
    pub programming_mode: bool,
    connected_to: Option<u16>,
    sent: u8,
    received: u8,
}

impl SimulatedDevice {
    /// A device that has been programmed completely.
    pub fn new(address: u16, mask_version: u16) -> Self {
        let mut properties = HashMap::new();
        let is_system_b = mask_version == SYSTEM_B;
        let object_types: &[u8] = if is_system_b {
            &[0, 1, 2, 9, 3, 4]
        } else if mask_version == COUPLER {
            &[0, 6]
        } else {
            &[0, 1, 2, 3, 4]
        };
        for (object, &object_type) in object_types.iter().enumerate() {
            properties.insert((object as u8, PID_OBJECT_TYPE), vec![0, object_type]);
        }
        properties.insert((0, 11), vec![0, 0xFA, 0, 0, 0, 2]);
        properties.insert((0, PID_DEVICE_CONTROL), vec![0]);
        properties.insert((0, 56), vec![0, 15]);
        if mask_version == COUPLER {
            for id in [52, 53, 54, 55, 57, 201] {
                properties.insert((1, id), vec![0]);
            }
        }
        if is_system_b {
            properties.insert((4, PID_PROGRAM_VERSION), vec![0; 5]);
            properties.insert((5, PID_PROGRAM_VERSION), vec![0; 5]);
            // Order number, version, programming mode and type of the hardware.
            for (id, size) in [(15, 10), (25, 2), (54, 1), (78, 6)] {
                properties.insert((0, id), vec![0; size]);
            }
        }
        Self {
            address,
            mask_version,
            memory: vec![0; if is_system_b { 0x10_0000 } else { 0x1_0000 }],
            properties,
            load_states: if is_system_b {
                [LOADED, LOADED, LOADED, LOADED, UNLOADED]
            } else {
                [LOADED, LOADED, LOADED, UNLOADED, UNLOADED]
            },
            reserved: if is_system_b { [2, 2, 2, 2, 0] } else { [0; 5] },
            stamps: Default::default(),
            is_old_coupler: matches!(mask_version, 0x0900..0x0912),
            second_memory: vec![0; 0x0200],
            clears_filter_table: false,
            restarts: 0,
            programming_mode: false,
            connected_to: None,
            sent: 0,
            received: 0,
        }
    }

    /// A new device without address and application, with the programming button
    /// pressed.
    pub fn empty(mask_version: u16) -> Self {
        Self {
            load_states: [UNLOADED; 5],
            reserved: [0; 5],
            programming_mode: true,
            ..Self::new(NO_ADDRESS, mask_version)
        }
    }

    /// Handles a telegram to all devices and returns the answer, which also goes
    /// to all devices.
    pub fn handle_broadcast(&mut self, tpdu: &[u8]) -> Option<Vec<u8>> {
        if !self.programming_mode {
            return None;
        }
        match *tpdu {
            [0x01, 0x00] => Some(vec![0x01, 0x40]),
            [0x00, 0xC0, high, low] => {
                self.address = u16::from_be_bytes([high, low]);
                self.connected_to = None;
                None
            }
            _ => None,
        }
    }

    /// Handles a telegram from `source` and returns the answers.
    pub fn handle(&mut self, source: u16, tpdu: &[u8]) -> Vec<Vec<u8>> {
        match *tpdu {
            [0x80] => {
                self.connected_to = Some(source);
                (self.sent, self.received) = (0, 0);
                return Vec::new();
            }
            [0x81] => {
                self.connected_to = None;
                return Vec::new();
            }
            [_] => return Vec::new(),
            _ => {}
        }
        let service = u16::from(tpdu[0] & 3) << 8 | u16::from(tpdu[1]);
        let body = &tpdu[2..];
        if tpdu[0] & 0xC0 == 0 {
            // Without a connection.
            let answer = self.answer(service, body);
            return answer
                .map(|(service, body)| encode(0, service, &body))
                .into_iter()
                .collect();
        }
        if self.connected_to != Some(source) {
            return vec![vec![0x81]];
        }
        let sequence = tpdu[0] >> 2 & 15;
        let ack = vec![0xC2 | sequence << 2];
        if sequence != self.received {
            return vec![ack];
        }
        self.received = (self.received + 1) & 15;
        let mut answers = vec![ack];
        if service == 0x380 {
            self.restarts += 1;
            if self.clears_filter_table {
                self.memory[FILTER_TABLE].fill(0);
            }
            self.programming_mode = false;
            self.connected_to = None;
            self.properties.insert((0, PID_DEVICE_CONTROL), vec![0]);
            return answers;
        }
        if let Some((service, body)) = self.answer(service, body) {
            answers.push(encode(0x40 | self.sent << 2, service, &body));
            self.sent = (self.sent + 1) & 15;
        }
        answers
    }

    fn answer(&mut self, service: u16, body: &[u8]) -> Option<(u16, Vec<u8>)> {
        let count = usize::from(service & 0x3F);
        match (service, body) {
            (0x300..=0x33F, _) => Some((0x340, self.mask_version.to_be_bytes().to_vec())),
            (0x200..=0x23F, [high, low]) => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                if !self.is_system_b() {
                    self.memory[LOAD_STATE_MEMORY..][..4].copy_from_slice(&self.load_states[..4]);
                }
                match self.memory.get(start..start + count) {
                    Some(data) => Some((0x240 | count as u16, [body, data].concat())),
                    None => Some((0x240, body.to_vec())),
                }
            }
            // Here 0x0701 takes what others get as the property for the load state.
            // The object is in the upper half of the first byte, the event in the
            // lower half. The third byte is not used.
            (0x280..=0x2BF, [0x01, 0x04, control, kind, _, rest @ ..])
                if self.mask_version == MEMORY_CONTROL =>
            {
                let event = [&[control & 0x0F, *kind], rest].concat();
                self.write_property(control >> 4, PID_LOAD_STATE, &event);
                None
            }
            (0x280..=0x2BF, [high, low, data @ ..]) if data.len() == count => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                let allowed = self.may_write(start..start + count);
                if let (true, Some(target)) = (allowed, self.memory.get_mut(start..start + count)) {
                    target.copy_from_slice(data);
                }
                let control = &self.properties[&(0, PID_DEVICE_CONTROL)];
                let verify = control[0] & VERIFY_MODE != 0;
                let stored = self.memory.get(start..start + count)?;
                verify.then(|| (0x240 | count as u16, [&body[..2], stored].concat()))
            }
            // Extended memory services, with addresses of 24 bits.
            (0x1FB, [count, a, b, c, data @ ..]) if self.has_extended_memory() => {
                let start = u32::from_be_bytes([0, *a, *b, *c]) as usize;
                let range = start..start + data.len();
                let mut code = SUCCESS;
                if data.len() != usize::from(*count) || !self.may_write(range.clone()) {
                    code = ACCESS_DENIED;
                } else if let Some(target) = self.memory.get_mut(range) {
                    target.copy_from_slice(data);
                } else {
                    code = NO_SUCH_ADDRESS;
                }
                Some((0x1FC, vec![code, *a, *b, *c]))
            }
            (0x1FD, [count, a, b, c]) if self.has_extended_memory() => {
                let start = u32::from_be_bytes([0, *a, *b, *c]) as usize;
                let answer = match self.memory.get(start..start + usize::from(*count)) {
                    Some(data) => [&[SUCCESS, *a, *b, *c], data].concat(),
                    None => vec![NO_SUCH_ADDRESS, *a, *b, *c],
                };
                Some((0x1FE, answer))
            }
            // User memory services: 4 bits of the address come before the count.
            (0x2C0, [head, a, b]) if self.is_system_b() => {
                let data = self.memory.get(user_memory(*head, *a, *b))?;
                Some((0x2C1, [body, data].concat()))
            }
            (0x2C2, [head, a, b, data @ ..]) if self.is_system_b() => {
                let range = user_memory(*head, *a, *b);
                let is_allowed = data.len() == range.len() && self.may_write(range.clone());
                if let (true, Some(target)) = (is_allowed, self.memory.get_mut(range.clone())) {
                    target.copy_from_slice(data);
                }
                let control = &self.properties[&(0, PID_DEVICE_CONTROL)];
                let verify = control[0] & VERIFY_MODE != 0;
                let stored = self.memory.get(range)?;
                verify.then(|| (0x2C1, [&body[..3], stored].concat()))
            }
            // A function of a coupler. The answer has a return code.
            (0x2C7, [object, PID_FILTER_CONTROL, _, service @ ..])
                if self.properties.get(&(*object, PID_OBJECT_TYPE)) == Some(&vec![0, 6]) =>
            {
                if service.first() == Some(&1) {
                    self.memory[FILTER_TABLE].fill(0);
                }
                let head = [*object, PID_FILTER_CONTROL, 0];
                Some((0x2C9, [&head, service].concat()))
            }
            // The filter table of a coupler.
            (0x3C1, [count, high, low]) => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                let data = self.memory.get(start..start + usize::from(*count))?;
                Some((0x3C2, [body, data].concat()))
            }
            (0x3C3, [count, high, low, data @ ..]) if data.len() == usize::from(*count) => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                let is_allowed = self.is_old_coupler || self.load_states.contains(&LOADING);
                let target = self.memory.get_mut(start..start + data.len())?;
                if is_allowed {
                    target.copy_from_slice(data);
                }
                let control = &self.properties[&(0, PID_DEVICE_CONTROL)];
                let verify = control[0] & VERIFY_MODE != 0;
                let stored = self.memory.get(start..start + data.len())?;
                verify.then(|| (0x3C2, [&body[..3], stored].concat()))
            }
            // The second bus coupling unit of an old coupler.
            (0x3C8, [count, high, low]) if self.is_old_coupler => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                let data = self.second_memory.get(start..start + usize::from(*count))?;
                Some((0x3C9, [body, data].concat()))
            }
            (0x3CA, [count, high, low, data @ ..])
                if self.is_old_coupler && data.len() == usize::from(*count) =>
            {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                let target = self.second_memory.get_mut(start..start + data.len())?;
                target.copy_from_slice(data);
                let control = &self.properties[&(0, PID_DEVICE_CONTROL)];
                let verify = control[0] & VERIFY_MODE != 0;
                verify.then(|| (0x3C9, body.to_vec()))
            }
            // Its state.
            (0x3CD, _) if self.is_old_coupler => Some((0x3CE, vec![0])),
            (0x3D1, _) => Some((0x3D2, vec![0])),
            (0x3D5, [object, id, range @ ..]) => {
                let value = match self.stamp(*object, *id, range) {
                    Some(stamp) => stamp,
                    None => self.property(*object, *id),
                };
                Some((0x3D6, property_answer(*object, *id, range, value)))
            }
            (0x3D7, [object, id, c, s, value @ ..]) => {
                let value = match self.loadable(*object) {
                    Some(index) if *id == PID_STAMP && self.is_system_b() => {
                        self.write_stamp(index, &[*c, *s], value)
                    }
                    _ => self.write_property(*object, *id, value),
                };
                Some((0x3D6, property_answer(*object, *id, &[*c, *s], value)))
            }
            (0x3D8, [object, id, index]) => Some((0x3D9, self.description(*object, *id, *index))),
            _ => None,
        }
    }

    /// Interfaces of the system type 0x0012 have these services too.
    fn has_extended_memory(&self) -> bool {
        self.is_system_b() || self.mask_version == INTERFACE
    }

    fn is_system_b(&self) -> bool {
        self.mask_version == SYSTEM_B
    }

    /// Position in `load_states`, if the object can be loaded.
    fn loadable(&self, object: u8) -> Option<usize> {
        let last = if self.is_system_b() { 5 } else { 4 };
        (1..=last)
            .contains(&object)
            .then(|| usize::from(object) - 1)
    }

    /// Tables and settings are protected unless they are being loaded.
    fn may_write(&self, range: Range<usize>) -> bool {
        if range.start < 0x4000 {
            return true;
        }
        if !self.is_system_b() {
            return self.load_states.contains(&LOADING);
        }
        (0..AREAS.len()).any(|index| {
            let area = self.area(index);
            self.load_states[index] == LOADING && area.start <= range.start && range.end <= area.end
        })
    }

    /// The memory that System B has reserved for an object.
    fn area(&self, index: usize) -> Range<usize> {
        let start = AREAS[index].start;
        start..start + self.reserved[index]
    }

    fn property(&self, object: u8, id: u8) -> Option<Vec<u8>> {
        let index = self.loadable(object);
        match (index, id) {
            (Some(index), PID_LOAD_STATE) => Some(vec![self.load_states[index]]),
            (Some(index), PID_TABLE_REFERENCE) if self.is_system_b() => {
                let area = self.area(index);
                let start = if area.is_empty() { 0 } else { area.start };
                Some((start as u32).to_be_bytes().to_vec())
            }
            _ => self.properties.get(&(object, id)).cloned(),
        }
    }

    /// The elements of a stamp, or the outer `None` for any other property. They
    /// come back as they were written: it is not known what a real device adds.
    fn stamp(&self, object: u8, id: u8, range: &[u8]) -> Option<Option<Vec<u8>>> {
        let index = self.loadable(object)?;
        if id != PID_STAMP || !self.is_system_b() {
            return None;
        }
        let (count, start) = elements(range);
        let mut stamps = self.stamps[index].clone();
        if stamps.is_empty() {
            let data = &self.memory[self.area(index)];
            let mut stamp = (data.len() as u32).to_be_bytes().to_vec();
            stamp.extend([0, 0xFF]);
            stamp.extend(checksum(data).to_be_bytes());
            stamps.push(stamp);
        }
        if start == 0 {
            return Some(Some((stamps.len() as u16).to_be_bytes().to_vec()));
        }
        let found = stamps.get(start - 1..start - 1 + count);
        Some(found.map(<[_]>::concat))
    }

    fn write_stamp(&mut self, index: usize, range: &[u8], value: &[u8]) -> Option<Vec<u8>> {
        let (count, start) = elements(range);
        if count == 0 || start == 0 || value.is_empty() || !value.len().is_multiple_of(count) {
            return None;
        }
        let stamps = &mut self.stamps[index];
        if stamps.len() < start - 1 + count {
            stamps.resize(start - 1 + count, Vec::new());
        }
        for (stamp, element) in stamps[start - 1..]
            .iter_mut()
            .zip(value.chunks(value.len() / count))
        {
            *stamp = element.to_vec();
        }
        Some(value.to_vec())
    }

    fn write_property(&mut self, object: u8, id: u8, value: &[u8]) -> Option<Vec<u8>> {
        let index = self.loadable(object);
        if let (Some(index), PID_LOAD_STATE, Some(event)) = (index, id, value.first()) {
            let state = &mut self.load_states[index];
            *state = match (*state, event) {
                (_, 4) => UNLOADED,
                (_, 1) => LOADING,
                (LOADING, 2) => LOADED,
                (state, _) => state,
            };
            if self.is_system_b() {
                self.reserve(index, value);
                return Some(vec![self.load_states[index]]);
            }
            let state = self.load_states[index];
            // The task segment names the application the content belongs to.
            if let (LOADING, [3, 2, _, _, _, application @ ..]) = (state, value) {
                let key = (object, PID_PROGRAM_VERSION);
                self.properties.insert(key, application.to_vec());
            }
            return Some(vec![state]);
        }
        let stored = self.properties.get_mut(&(object, id))?;
        *stored = value.to_vec();
        Some(value.to_vec())
    }

    /// Frees the memory of an unloaded object, or reserves some while loading.
    fn reserve(&mut self, index: usize, value: &[u8]) {
        match (self.load_states[index], value) {
            (UNLOADED, _) => {
                self.reserved[index] = 0;
                self.stamps[index].clear();
            }
            (LOADING, [3, 0x0B, a, b, c, d, mode, fill, ..]) => {
                let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
                if size > AREAS[index].len() {
                    self.load_states[index] = LOAD_ERROR;
                    return;
                }
                self.reserved[index] = size;
                if *mode == 1 {
                    let area = self.area(index);
                    self.memory[area].fill(*fill);
                }
            }
            (LOADING, [3, ..]) => self.load_states[index] = LOAD_ERROR,
            _ => {}
        }
    }

    fn description(&self, object: u8, id: u8, index: u8) -> Vec<u8> {
        let mut ids: Vec<u8> = self
            .properties
            .keys()
            .filter(|k| k.0 == object)
            .map(|k| k.1)
            .collect();
        if self.loadable(object).is_some() {
            ids.push(PID_LOAD_STATE);
            if self.is_system_b() {
                ids.extend([PID_TABLE_REFERENCE, PID_STAMP]);
                if object == ASSOCIATIONS {
                    ids.push(PID_TABLE);
                }
            }
        }
        ids.sort_unstable();
        let found = if id == 0 {
            ids.get(usize::from(index))
        } else {
            ids.iter().find(|i| **i == id)
        };
        match found {
            Some(id) => {
                // ETS wants to know the size of the associations.
                let (kind, count) = match *id {
                    PID_TABLE => (FOUR_BYTES, 255),
                    PID_STAMP => (0, 255),
                    _ => (0, 1),
                };
                vec![object, *id, index, 0x80 | kind, 0, count, 0x33]
            }
            None => vec![object, id, index, 0, 0, 0, 0],
        }
    }
}

/// The bytes that a user memory service is about.
fn user_memory(head: u8, high: u8, low: u8) -> Range<usize> {
    let start = u32::from_be_bytes([0, head >> 4, high, low]) as usize;
    start..start + usize::from(head & 15)
}

/// Number of elements and the first one, which counts from 1.
fn elements(range: &[u8]) -> (usize, usize) {
    match range {
        [count, start, ..] => (
            usize::from(count >> 4),
            usize::from(count & 15) << 8 | usize::from(*start),
        ),
        _ => (0, 0),
    }
}

/// CRC-16 with the polynomial 0x1021, as open source KNX software calculates it.
fn checksum(data: &[u8]) -> u16 {
    data.iter().fold(0x1D0F, |start, byte| {
        (0..8).fold(start ^ u16::from(*byte) << 8, |crc, _| {
            let shifted = crc << 1;
            if crc & 0x8000 == 0 {
                shifted
            } else {
                shifted ^ 0x1021
            }
        })
    })
}

fn encode(control: u8, service: u16, body: &[u8]) -> Vec<u8> {
    let mut tpdu = vec![control | (service >> 8) as u8, service as u8];
    tpdu.extend(body);
    tpdu
}

/// `range` holds the number of elements and the start.
fn property_answer(object: u8, id: u8, range: &[u8], value: Option<Vec<u8>>) -> Vec<u8> {
    let count = range.first().copied().unwrap_or(0);
    let start = range.get(1).copied().unwrap_or(0);
    match value {
        Some(value) => [&[object, id, count, start], &value[..]].concat(),
        None => vec![object, id, count & 0x0F, start],
    }
}
