//! A simulated KNXnet/IP interface with one device behind it.
//!
//! It listens on the own computer only and is not connected to any bus. It
//! takes one connection at a time, over UDP or over TCP with KNX IP Secure.

mod device;

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use knx_ip::{crypto, read_until};
use x25519_dalek::{PublicKey, StaticSecret};

pub use device::{LOAD_ERROR, LOADED, LOADING, SimulatedDevice, UNLOADED};

/// Individual address of the interface, 15.15.250.
const INTERFACE: u16 = 0xFFFA;
/// Address that a tunnel gets, 15.15.251.
const TUNNEL: u16 = 0xFFFB;
/// Kind of a telegram from the bus.
const INDICATION: u8 = 0x29;
const TUNNEL_TYPE: u8 = 4;
const MANAGEMENT_TYPE: u8 = 3;

/// Called with every telegram: `true` for one sent by the client.
pub type Recorder = Box<dyn FnMut(bool, &[u8]) + Send>;

pub struct Simulator {
    pub device: SimulatedDevice,
    pub recorder: Option<Recorder>,
    /// Open connections: channel, type, next number to send, expected number.
    channels: Vec<Channel>,
    /// Frames that wait until the server can send them.
    waiting: Vec<Vec<u8>>,
}

struct Channel {
    id: u8,
    kind: u8,
    sent: u8,
    received: u8,
}

/// The passwords for KNX IP Secure.
#[derive(Clone)]
pub struct Passwords {
    pub user: u8,
    pub user_password: String,
    pub device_authentication: String,
}

pub type Shared = Arc<Mutex<Simulator>>;

pub fn lock(simulator: &Shared) -> MutexGuard<'_, Simulator> {
    simulator.lock().unwrap_or_else(|e| e.into_inner())
}

impl Simulator {
    pub fn new(device: SimulatedDevice) -> Shared {
        Arc::new(Mutex::new(Self {
            device,
            recorder: None,
            channels: Vec::new(),
            waiting: Vec::new(),
        }))
    }

    /// Whether a client has a tunnel now.
    pub fn has_tunnel(&self) -> bool {
        self.channels.iter().any(|c| c.kind == TUNNEL_TYPE)
    }

    /// Another device sends a telegram to a group address. Only over UDP.
    pub fn send_to_group(&mut self, source: u16, group: u16, tpdu: &[u8]) {
        let mut cemi = vec![INDICATION, 0, 0xBC, 0xE0];
        cemi.extend(source.to_be_bytes());
        cemi.extend(group.to_be_bytes());
        cemi.push(tpdu.len() as u8 - 1);
        cemi.extend(tpdu);
        for channel in self.channels.iter_mut().filter(|c| c.kind == TUNNEL_TYPE) {
            let head = [4, channel.id, channel.sent, 0];
            self.waiting.push(build(0x0420, &[&head, &cemi]));
            channel.sent = channel.sent.wrapping_add(1);
        }
    }

    /// The interface ends all connections by itself. Only over UDP.
    pub fn hang_up(&mut self) {
        for channel in self.channels.drain(..) {
            let request = build(0x0209, &[&[channel.id, 0], &[8, 1, 0, 0, 0, 0, 0, 0]]);
            self.waiting.push(request);
        }
    }

    /// Handles a frame and returns the answers. `local` is the own endpoint.
    fn handle(&mut self, frame: &[u8], local: SocketAddr, is_tcp: bool) -> Vec<Vec<u8>> {
        let [0x06, 0x10, high, low, _, _, body @ ..] = frame else {
            return Vec::new();
        };
        match (u16::from_be_bytes([*high, *low]), body) {
            (0x0201, _) => vec![build(
                0x0202,
                &[&endpoint(local, is_tcp)[..], &description()],
            )],
            (0x020B, _) => vec![build(
                0x020C,
                &[&endpoint(local, is_tcp)[..], &description()],
            )],
            (0x0203, _) => vec![build(0x0204, &[&description()])],
            (0x0205, [_, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, _, kind, ..]) => {
                if ![TUNNEL_TYPE, MANAGEMENT_TYPE].contains(kind) {
                    return vec![build(0x0206, &[&[0, 0x22]])];
                }
                // A new tunnel replaces one that was not closed.
                self.channels.retain(|channel| channel.kind != *kind);
                let used = |id: &u8| self.channels.iter().any(|channel| channel.id == *id);
                let id = (1..=255).find(|id| !used(id)).unwrap_or(1);
                self.channels.push(Channel {
                    id,
                    kind: *kind,
                    sent: 0,
                    received: 0,
                });
                let mut data = vec![2, *kind];
                if *kind == TUNNEL_TYPE {
                    data = vec![4, *kind, (TUNNEL >> 8) as u8, TUNNEL as u8];
                }
                vec![build(0x0206, &[&[id, 0], &endpoint(local, is_tcp), &data])]
            }
            (0x0207, [id, ..]) => {
                let known = self.channels.iter().any(|channel| channel.id == *id);
                vec![build(0x0208, &[&[*id, if known { 0 } else { 0x21 }]])]
            }
            (0x0209, [id, ..]) => {
                self.channels.retain(|channel| channel.id != *id);
                vec![build(0x020A, &[&[*id, 0]])]
            }
            (service @ (0x0310 | 0x0420), [4, id, sequence, _, cemi @ ..]) => {
                self.data(service, *id, *sequence, cemi, is_tcp)
            }
            _ => Vec::new(),
        }
    }

    fn data(
        &mut self,
        service: u16,
        id: u8,
        sequence: u8,
        cemi: &[u8],
        is_tcp: bool,
    ) -> Vec<Vec<u8>> {
        let mut answers = Vec::new();
        let Some(position) = self.channels.iter().position(|channel| channel.id == id) else {
            return vec![build(service + 1, &[&[4, id, sequence, 0x21]])];
        };
        if !is_tcp {
            answers.push(build(service + 1, &[&[4, id, sequence, 0]]));
            let channel = &mut self.channels[position];
            if sequence != channel.received {
                return answers;
            }
            channel.received = channel.received.wrapping_add(1);
        }
        let replies = if service == 0x0420 {
            self.telegram(cemi)
        } else {
            management(cemi, &self.device).into_iter().collect()
        };
        for reply in replies {
            if service == 0x0420
                && let Some(recorder) = &mut self.recorder
            {
                recorder(false, &reply);
            }
            let channel = &mut self.channels[position];
            answers.push(build(service, &[&[4, id, channel.sent, 0], &reply]));
            channel.sent = channel.sent.wrapping_add(1);
        }
        answers
    }

    /// Confirms a telegram and passes it to the device.
    fn telegram(&mut self, cemi: &[u8]) -> Vec<Vec<u8>> {
        if let Some(recorder) = &mut self.recorder {
            recorder(true, cemi);
        }
        let [0x11, 0, _, control, s1, s2, d1, d2, _, tpdu @ ..] = cemi else {
            return Vec::new();
        };
        let mut source = u16::from_be_bytes([*s1, *s2]);
        if source == 0 {
            source = TUNNEL;
        }
        let mut confirmation = cemi.to_vec();
        confirmation[0] = 0x2E;
        confirmation[2] &= 0xFE;
        confirmation[4..6].copy_from_slice(&source.to_be_bytes());
        let to_group = control & 0x80 != 0;
        let destination = u16::from_be_bytes([*d1, *d2]);
        let is_ours = !to_group && destination == self.device.address;
        if !to_group && !is_ours {
            // No device acknowledges the telegram on the bus.
            confirmation[2] |= 1;
        }
        let mut replies = vec![confirmation];
        if to_group && destination == 0 {
            let address = self.device.address;
            if let Some(answer) = self.device.handle_broadcast(tpdu) {
                let mut reply = vec![INDICATION, 0, 0xB0, 0xE0];
                reply.extend(address.to_be_bytes());
                reply.extend([0, 0, answer.len() as u8 - 1]);
                reply.extend(answer);
                replies.push(reply);
            }
        }
        if is_ours && !tpdu.is_empty() {
            for answer in self.device.handle(source, tpdu) {
                let length = answer.len() - 1;
                let mut reply = vec![INDICATION, 0, if length > 15 { 0x30 } else { 0xB0 }, 0x60];
                reply.extend(self.device.address.to_be_bytes());
                reply.extend(source.to_be_bytes());
                reply.push(length as u8);
                reply.extend(answer);
                replies.push(reply);
            }
        }
        replies
    }
}

/// Properties of the interface itself.
fn management(cemi: &[u8], device: &SimulatedDevice) -> Option<Vec<u8>> {
    let [message @ (0xFC | 0xF6), t1, t2, _, id, range, _, ..] = cemi else {
        return None;
    };
    let address = INTERFACE.to_be_bytes();
    // The interface takes telegrams that are as long as those of the device.
    let longest = device.properties.get(&(0, 56));
    let value: &[u8] = match (*message, u16::from_be_bytes([*t1, *t2]), id) {
        (0xFC, 0, 83) => &[0x07, 0xB0],
        (0xFC, 0, 56) => longest.map_or(&[0, 15], |value| value),
        (0xFC, 0, 57) => &address[..1],
        (0xFC, 0, 58) => &address[1..],
        (0xFC, 0, 11) => &[0, 0xFA, 0, 0, 0, 1],
        (0xFC, 11, 52) => &address,
        _ => &[],
    };
    let mut answer = cemi[..7].to_vec();
    answer[0] = message - 1;
    if value.is_empty() {
        answer[5] = range & 0x0F;
        answer.push(if *message == 0xFC { 7 } else { 5 });
    } else {
        answer.extend(value);
    }
    Some(answer)
}

fn build(service: u16, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut frame = vec![0x06, 0x10];
    frame.extend(service.to_be_bytes());
    frame.extend((6 + body.len() as u16).to_be_bytes());
    frame.extend(body);
    frame
}

fn endpoint(local: SocketAddr, is_tcp: bool) -> [u8; 8] {
    let port = local.port().to_be_bytes();
    if is_tcp {
        [8, 2, 0, 0, 0, 0, 0, 0]
    } else {
        [8, 1, 127, 0, 0, 1, port[0], port[1]]
    }
}

fn description() -> Vec<u8> {
    let mut data = vec![0x36, 1, 2, 0];
    data.extend(INTERFACE.to_be_bytes());
    data.extend([0, 0, 0, 0xFA, 0, 0, 0, 1, 224, 0, 23, 12, 2, 0, 0, 0, 0, 1]);
    let mut name = b"KnxCraft Simulator".to_vec();
    name.resize(30, 0);
    data.extend(name);
    // Core, device management and tunnelling.
    data.extend([8, 2, 2, 1, 3, 1, 4, 1]);
    data
}

/// Serves UDP until the socket fails.
pub fn serve_udp(simulator: &Shared, socket: &UdpSocket) -> io::Result<()> {
    let local = socket.local_addr()?;
    let mut buffer = [0; 2048];
    let mut client = None;
    loop {
        if let Some(client) = client {
            let waiting = std::mem::take(&mut lock(simulator).waiting);
            for frame in waiting {
                socket.send_to(&frame, client)?;
            }
        }
        let end = Instant::now() + Duration::from_millis(20);
        let received = read_until(socket, end, |socket| socket.recv_from(&mut buffer));
        let (length, sender) = match received {
            Ok(Some(received)) => received,
            Ok(None) => continue,
            // Windows reports here that an earlier answer found no receiver.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(e),
        };
        if !sender.ip().is_loopback() {
            continue;
        }
        client = Some(sender);
        let answers = lock(simulator).handle(&buffer[..length], local, false);
        for answer in answers {
            socket.send_to(&answer, sender)?;
        }
    }
}

/// Serves secure connections, one after the other, until the listener fails.
pub fn serve_secure(
    simulator: &Shared,
    listener: &TcpListener,
    passwords: &Passwords,
) -> io::Result<()> {
    loop {
        let (stream, _) = listener.accept()?;
        // A client that goes away ends only its own connection.
        let _ = secure_connection(simulator, stream, passwords);
    }
}

fn secure_connection(
    simulator: &Shared,
    mut stream: TcpStream,
    passwords: &Passwords,
) -> io::Result<()> {
    const SESSION: u16 = 1;
    let local = stream.local_addr()?;
    let refuse = || io::Error::other("refused");
    let request = read_frame(&mut stream)?;
    let client: [u8; 32] = match request.get(14..46) {
        Some(key) if request[2..4] == [0x09, 0x51] => key.try_into().expect("32 bytes"),
        _ => return Err(refuse()),
    };
    // This is a simulator, so a fixed key is good enough.
    let secret = StaticSecret::from([0x42; 32]);
    let public = PublicKey::from(&secret).to_bytes();
    let keys = crypto::xor(&client, &public);
    let mut head = vec![0x06, 0x10, 0x09, 0x52, 0, 56];
    head.extend(SESSION.to_be_bytes());
    let device_key = crypto::device_key(&passwords.device_authentication);
    let mac = crypto::handshake_mac(&device_key, &head, &keys);
    stream.write_all(&[&head[..], &public, &mac].concat())?;
    let shared = secret.diffie_hellman(&PublicKey::from(client)).to_bytes();
    let key = crypto::session_key(&shared);

    let mut sent = 0_u64;
    let mut authenticated = false;
    loop {
        let outer = read_frame(&mut stream)?;
        if outer.len() < 44 || outer[2..4] != [0x09, 0x50] {
            return Err(refuse());
        }
        let nonce: [u8; 14] = outer[8..22].try_into().expect("14 bytes");
        let (data, mac) = outer[22..].split_at(outer.len() - 38);
        let mac = mac.try_into().expect("16 bytes");
        let inner = crypto::open(&key, SESSION, &nonce, data, mac).ok_or_else(refuse)?;
        let answers = if authenticated {
            lock(simulator).handle(&inner, local, true)
        } else {
            let user_key = crypto::user_key(&passwords.user_password);
            authenticated = inner.len() == 24
                && inner[2..4] == [0x09, 0x53]
                && inner[7] == passwords.user
                && crypto::handshake_mac(&user_key, &inner[..8], &keys) == inner[8..];
            vec![build(0x0954, &[&[u8::from(!authenticated), 0]])]
        };
        for answer in answers {
            let mut nonce = [0; 14];
            nonce[..6].copy_from_slice(&sent.to_be_bytes()[2..]);
            nonce[6..12].copy_from_slice(&[0, 0xFA, 0, 0, 0, 1]);
            sent += 1;
            let (data, mac) = crypto::seal(&key, SESSION, &nonce, &answer);
            let session = SESSION.to_be_bytes();
            stream.write_all(&build(0x0950, &[&session, &nonce, &data, &mac]))?;
        }
        if !authenticated {
            return Err(refuse());
        }
    }
}

fn read_frame(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut frame = vec![0; 6];
    stream.read_exact(&mut frame)?;
    let length = usize::from(u16::from_be_bytes([frame[4], frame[5]]));
    frame.resize(length.max(6), 0);
    stream.read_exact(&mut frame[6..])?;
    Ok(frame)
}
