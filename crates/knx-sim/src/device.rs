//! A device on the simulated bus, seen from its transport and application layer.
//!
//! It behaves like the system types 0x0701 and 0x0705 in the parts that are
//! needed for programming. What it does was derived from the KNX master data
//! and from recordings of ETS, not from a real device.

use std::collections::HashMap;

/// States of a load state machine.
pub const UNLOADED: u8 = 0;
pub const LOADED: u8 = 1;
pub const LOADING: u8 = 2;

const PID_OBJECT_TYPE: u8 = 1;
const PID_LOAD_STATE: u8 = 5;
const PID_PROGRAM_VERSION: u8 = 13;
const PID_DEVICE_CONTROL: u8 = 14;
/// Bit of the device control: answer memory writes with the new content.
const VERIFY_MODE: u8 = 4;
/// Individual address of a device that never got one, 15.15.255.
const NO_ADDRESS: u16 = 0xFFFF;
/// The load states of the objects 1 to 4 can also be read here.
const LOAD_STATE_MEMORY: usize = 0xB6EA;

pub struct SimulatedDevice {
    pub address: u16,
    pub mask_version: u16,
    pub memory: Vec<u8>,
    /// Values by object index and property ID.
    pub properties: HashMap<(u8, u8), Vec<u8>>,
    /// Load states of the objects 1 to 4: group addresses, associations,
    /// application, second application.
    pub load_states: [u8; 4],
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
        for (object, object_type) in [0_u8, 1, 2, 3, 4].into_iter().enumerate() {
            properties.insert((object as u8, PID_OBJECT_TYPE), vec![0, object_type]);
        }
        properties.insert((0, 11), vec![0, 0xFA, 0, 0, 0, 2]);
        properties.insert((0, PID_DEVICE_CONTROL), vec![0]);
        properties.insert((0, 56), vec![0, 15]);
        Self {
            address,
            mask_version,
            memory: vec![0; 0x1_0000],
            properties,
            load_states: [LOADED, LOADED, LOADED, UNLOADED],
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
            load_states: [UNLOADED; 4],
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
                self.memory[LOAD_STATE_MEMORY..][..4].copy_from_slice(&self.load_states);
                match self.memory.get(start..start + count) {
                    Some(data) => Some((0x240 | count as u16, [body, data].concat())),
                    None => Some((0x240, body.to_vec())),
                }
            }
            (0x280..=0x2BF, [high, low, data @ ..]) if data.len() == count => {
                let start = usize::from(u16::from_be_bytes([*high, *low]));
                // Tables and settings are protected unless they are being loaded.
                let allowed = start < 0x4000 || self.load_states.contains(&LOADING);
                if let (true, Some(target)) = (allowed, self.memory.get_mut(start..start + count)) {
                    target.copy_from_slice(data);
                }
                let control = &self.properties[&(0, PID_DEVICE_CONTROL)];
                let verify = control[0] & VERIFY_MODE != 0;
                let stored = self.memory.get(start..start + count)?;
                verify.then(|| (0x240 | count as u16, [&body[..2], stored].concat()))
            }
            (0x3D1, _) => Some((0x3D2, vec![0])),
            (0x3D5, [object, id, range @ ..]) => {
                let value = self.property(*object, *id);
                Some((0x3D6, property_answer(*object, *id, range, value)))
            }
            (0x3D7, [object, id, c, s, value @ ..]) => {
                let value = self.write_property(*object, *id, value);
                Some((0x3D6, property_answer(*object, *id, &[*c, *s], value)))
            }
            (0x3D8, [object, id, index]) => Some((0x3D9, self.description(*object, *id, *index))),
            _ => None,
        }
    }

    fn property(&self, object: u8, id: u8) -> Option<Vec<u8>> {
        match (object, id) {
            (1..=4, PID_LOAD_STATE) => Some(vec![self.load_states[usize::from(object) - 1]]),
            _ => self.properties.get(&(object, id)).cloned(),
        }
    }

    fn write_property(&mut self, object: u8, id: u8, value: &[u8]) -> Option<Vec<u8>> {
        if let (1..=4, PID_LOAD_STATE, Some(event)) = (object, id, value.first()) {
            let state = &mut self.load_states[usize::from(object) - 1];
            *state = match (*state, event) {
                (_, 4) => UNLOADED,
                (_, 1) => LOADING,
                (LOADING, 2) => LOADED,
                (state, _) => state,
            };
            let state = *state;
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

    fn description(&self, object: u8, id: u8, index: u8) -> Vec<u8> {
        let mut ids: Vec<u8> = self
            .properties
            .keys()
            .filter(|k| k.0 == object)
            .map(|k| k.1)
            .collect();
        if (1..=4).contains(&object) {
            ids.push(PID_LOAD_STATE);
        }
        ids.sort_unstable();
        let found = if id == 0 {
            ids.get(usize::from(index))
        } else {
            ids.iter().find(|i| **i == id)
        };
        match found {
            Some(id) => vec![object, *id, index, 0x80, 0, 1, 0x33],
            None => vec![object, id, index, 0, 0, 0, 0],
        }
    }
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
