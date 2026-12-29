//! The session of KNX IP Secure.

use std::fmt;

use x25519_dalek::{PublicKey, StaticSecret};

use crate::Error;

/// A user of the interface, with the keys from the ETS project.
#[derive(Clone)]
pub struct SecureUser {
    /// 1 is the management user. Tunnels have the users from 2.
    pub id: u8,
    /// From [`crypto::user_key`]. ETS calls it the hash of the password.
    pub key: crypto::Key,
    pub identity: Identity,
}

/// Whether the interface has to prove that it is the right one.
#[derive(Clone)]
pub enum Identity {
    /// With this key, from [`crypto::device_key`].
    Checked(crypto::Key),
    /// Another device in the network could pretend to be the interface.
    Unchecked,
}

/// Keeps the passwords out of logs.
impl fmt::Debug for SecureUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecureUser({}, ..)", self.id)
    }
}

/// The calculations of KNX IP Secure, also used by the simulated interface of
/// the tests.
pub mod crypto {
    use aes::Aes128;
    use aes::cipher::{BlockCipherEncrypt, KeyInit};
    use sha2::{Digest, Sha256};

    pub type Key = [u8; 16];

    const HANDSHAKE_COUNTER: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0];

    pub fn user_key(password: &str) -> Key {
        derive(password, b"user-password.1.secure.ip.knx.org")
    }

    pub fn device_key(password: &str) -> Key {
        derive(password, b"device-authentication-code.1.secure.ip.knx.org")
    }

    fn derive(password: &str, salt: &[u8]) -> Key {
        // Passwords are Latin-1. Other characters cannot occur in ETS.
        let password: Vec<u8> = password
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
            .collect();
        pbkdf2::pbkdf2_hmac_array::<Sha256, 16>(&password, salt, 65536)
    }

    pub fn session_key(shared_secret: &[u8; 32]) -> Key {
        let hash = Sha256::digest(shared_secret);
        let mut key = [0; 16];
        key.copy_from_slice(&hash[..16]);
        key
    }

    pub fn xor(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
        std::array::from_fn(|i| a[i] ^ b[i])
    }

    /// Message code of the two handshake frames.
    pub fn handshake_mac(key: &Key, head: &[u8], keys: &[u8; 32]) -> [u8; 16] {
        let mac = cbc_mac(key, &[0; 16], &[head, keys].concat(), &[]);
        let mut mac = mac;
        ctr(key, &HANDSHAKE_COUNTER, &mut mac, &mut []);
        mac
    }

    /// `nonce` is the sequence number, serial number and tag of the wrapper.
    pub fn seal(key: &Key, session: u16, nonce: &[u8; 14], frame: &[u8]) -> (Vec<u8>, [u8; 16]) {
        let mut mac = wrapper_mac(key, session, nonce, frame);
        let mut data = frame.to_vec();
        ctr(key, &counter(nonce), &mut mac, &mut data);
        (data, mac)
    }

    pub fn open(
        key: &Key,
        session: u16,
        nonce: &[u8; 14],
        data: &[u8],
        mac: &[u8; 16],
    ) -> Option<Vec<u8>> {
        let (mut mac, mut frame) = (*mac, data.to_vec());
        ctr(key, &counter(nonce), &mut mac, &mut frame);
        (mac == wrapper_mac(key, session, nonce, &frame)).then_some(frame)
    }

    fn wrapper_mac(key: &Key, session: u16, nonce: &[u8; 14], frame: &[u8]) -> [u8; 16] {
        let mut first = [0; 16];
        first[..14].copy_from_slice(nonce);
        first[14..].copy_from_slice(&(frame.len() as u16).to_be_bytes());
        let total = (6 + 2 + 14 + frame.len() + 16) as u16;
        let mut head = vec![0x06, 0x10, 0x09, 0x50];
        head.extend(total.to_be_bytes());
        head.extend(session.to_be_bytes());
        cbc_mac(key, &first, &head, frame)
    }

    fn counter(nonce: &[u8; 14]) -> [u8; 16] {
        let mut counter = [0; 16];
        counter[..14].copy_from_slice(nonce);
        counter[14] = 0xFF;
        counter
    }

    fn cbc_mac(key: &Key, first: &[u8; 16], head: &[u8], payload: &[u8]) -> [u8; 16] {
        let cipher = Aes128::new(&(*key).into());
        let mut text = first.to_vec();
        text.extend((head.len() as u16).to_be_bytes());
        text.extend(head);
        text.extend(payload);
        let mut state = [0; 16];
        for chunk in text.chunks(16) {
            for (byte, value) in state.iter_mut().zip(chunk) {
                *byte ^= value;
            }
            let mut block = state.into();
            cipher.encrypt_block(&mut block);
            state = block.into();
        }
        state
    }

    /// The first block of the key stream is for the message code.
    fn ctr(key: &Key, counter: &[u8; 16], mac: &mut [u8; 16], data: &mut [u8]) {
        let cipher = Aes128::new(&(*key).into());
        let mut counter = u128::from_be_bytes(*counter);
        for chunk in std::iter::once(&mut mac[..]).chain(data.chunks_mut(16)) {
            let mut block = counter.to_be_bytes().into();
            cipher.encrypt_block(&mut block);
            for (byte, value) in chunk.iter_mut().zip(block.iter()) {
                *byte ^= value;
            }
            counter = counter.wrapping_add(1);
        }
    }
}

type Exchange<'a> = &'a mut dyn FnMut(&[u8]) -> Result<Vec<u8>, Error>;

/// An encrypted session with the interface.
pub(crate) struct Session {
    id: u16,
    key: crypto::Key,
    sent: u64,
    /// Lowest sequence number that the next frame may have.
    expected: u64,
}

impl Session {
    /// Opens a session. `exchange` sends a frame and returns the answer.
    pub fn open(user: &SecureUser, exchange: Exchange) -> Result<Self, Error> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(|e| Error::Io(std::io::Error::other(e)))?;
        let secret = StaticSecret::from(secret);
        let public = PublicKey::from(&secret).to_bytes();
        let mut request = vec![0x08, 0x02, 0, 0, 0, 0, 0, 0];
        request.extend(public);
        let response = exchange(&frame(0x0951, &request))?;
        if service(&response) != 0x0952 || response.len() != 56 {
            return Err(Error::Protocol("no session response".into()));
        }
        let id = u16::from_be_bytes([response[6], response[7]]);
        if id == 0 {
            return Err(Error::Refused(0x24));
        }
        let mut server = [0; 32];
        server.copy_from_slice(&response[8..40]);
        let keys = crypto::xor(&public, &server);
        if let Identity::Checked(key) = &user.identity {
            let mac = crypto::handshake_mac(key, &response[..8], &keys);
            if mac != response[40..56] {
                return Err(Error::NotAuthentic);
            }
        }
        let shared = secret.diffie_hellman(&PublicKey::from(server)).to_bytes();
        let mut session = Self {
            id,
            key: crypto::session_key(&shared),
            sent: 0,
            expected: 0,
        };

        let mut authenticate = frame(0x0953, &[0, user.id]);
        // The length covers the message code that follows.
        authenticate[5] += 16;
        let mac = crypto::handshake_mac(&user.key, &authenticate, &keys);
        authenticate.extend(mac);
        let wrapped = session.wrap(&authenticate);
        let status = exchange(&wrapped)?;
        let status = session.unwrap(&status)?;
        match (service(&status), status.get(6)) {
            (0x0954, Some(0)) => Ok(session),
            (0x0954, Some(1)) => Err(Error::WrongCredentials),
            (0x0954, Some(code)) => Err(Error::Refused(*code)),
            _ => Err(Error::Protocol("no session status".into())),
        }
    }

    pub fn wrap(&mut self, inner: &[u8]) -> Vec<u8> {
        let mut nonce = [0; 14];
        nonce[..6].copy_from_slice(&self.sent.to_be_bytes()[2..]);
        // Serial number of the sender: manufacturer 00FA, not a real device.
        nonce[6..12].copy_from_slice(&[0x00, 0xFA, 0, 0, 0, 0]);
        self.sent += 1;
        let (data, mac) = crypto::seal(&self.key, self.id, &nonce, inner);
        let mut body = self.id.to_be_bytes().to_vec();
        body.extend(nonce);
        body.extend(data);
        body.extend(mac);
        frame(0x0950, &body)
    }

    pub fn unwrap(&mut self, outer: &[u8]) -> Result<Vec<u8>, Error> {
        if service(outer) != 0x0950 || outer.len() < 6 + 2 + 14 + 6 + 16 {
            return Err(Error::Protocol("a frame without encryption".into()));
        }
        let id = u16::from_be_bytes([outer[6], outer[7]]);
        let mut nonce = [0; 14];
        nonce.copy_from_slice(&outer[8..22]);
        let sequence = nonce[..6].iter().fold(0, |sum, b| sum << 8 | u64::from(*b));
        let (data, mac) = outer[22..].split_at(outer.len() - 22 - 16);
        let mac = mac.try_into().expect("split at 16");
        if id != self.id || sequence < self.expected {
            return Err(Error::Protocol("a frame of another session".into()));
        }
        let inner = crypto::open(&self.key, id, &nonce, data, mac)
            .ok_or_else(|| Error::Protocol("a frame with a wrong code".into()))?;
        self.expected = sequence + 1;
        Ok(inner)
    }
}

pub(crate) fn frame(service: u16, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x06, 0x10];
    frame.extend(service.to_be_bytes());
    frame.extend((6 + body.len() as u16).to_be_bytes());
    frame.extend(body);
    frame
}

pub(crate) fn service(frame: &[u8]) -> u16 {
    match frame {
        [0x06, 0x10, high, low, ..] => u16::from_be_bytes([*high, *low]),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        let digits: Vec<_> = hex.bytes().filter(|b| *b != b' ').collect();
        digits
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    /// The example in the KNX specification (AN159), also used by other
    /// implementations.
    #[test]
    fn handshake_matches_the_specification() {
        let secret = bytes("b8fabd62665d8b9e8a9d8b1f4bca42c8c2789a6110f50e9dd785b3ede883f378");
        let secret = StaticSecret::from(<[u8; 32]>::try_from(secret).unwrap());
        let client = PublicKey::from(&secret).to_bytes();
        assert_eq!(
            client.to_vec(),
            bytes("0aa227b4fd7a32319ba9960ac036ce0e5c4507b5ae55161f1078b1dcfb3cb631")
        );
        let server = bytes("bdf099909923143ef0a5de0b3be3687bc5bd3cf5f9e6f901699cd870ec1ff824");
        let keys = crypto::xor(&client, &server.try_into().unwrap());
        let mac = crypto::handshake_mac(
            &crypto::device_key("trustme"),
            &bytes("06 10 09 52 00 38 00 01"),
            &keys,
        );
        assert_eq!(mac.to_vec(), bytes("a922505aaa436163570bd5494c2df2a3"));
        let mac = crypto::handshake_mac(
            &crypto::user_key("secret"),
            &bytes("06 10 09 53 00 18 00 01"),
            &keys,
        );
        assert_eq!(mac.to_vec(), bytes("1f1d59ea9f12a152e5d9727f08462cde"));
    }

    #[test]
    fn only_unchanged_frames_are_accepted_once() {
        let new = || Session {
            id: 7,
            key: [3; 16],
            sent: 0,
            expected: 0,
        };
        let (mut sender, mut receiver) = (new(), new());
        let inner = frame(0x0420, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        let wrapped = sender.wrap(&inner);
        assert_eq!(receiver.unwrap(&wrapped).unwrap(), inner);
        assert!(receiver.unwrap(&wrapped).is_err());
        let mut changed = sender.wrap(&inner);
        changed[25] ^= 1;
        assert!(receiver.unwrap(&changed).is_err());
    }
}
