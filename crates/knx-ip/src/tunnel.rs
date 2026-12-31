//! The connection to a KNXnet/IP interface.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use crate::cemi::{Direction, Telegram};
use crate::secure::{SecureUser, Session, frame, service};
use crate::wait::read_until;
use crate::{Error, format_address};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ACK_TIMEOUT: Duration = Duration::from_secs(1);
/// The interface ends a session after 60 seconds without a frame, and a tunnel
/// after 120 seconds without this request.
const HEARTBEAT: Duration = Duration::from_secs(25);

enum Socket {
    Udp(UdpSocket),
    Tcp { stream: TcpStream, buffer: Vec<u8> },
}

/// A tunnel to the bus. It is closed when it is dropped.
pub struct Tunnel {
    socket: Socket,
    session: Option<Session>,
    channel: u8,
    address: u16,
    sent: u8,
    received: u8,
    waiting: VecDeque<Vec<u8>>,
    opened: Instant,
    last_heartbeat: Instant,
    recording: Vec<Telegram>,
    is_open: bool,
    /// The interface does not answer any more.
    is_lost: bool,
}

impl Tunnel {
    /// Connects over UDP, without encryption.
    pub fn connect(interface: SocketAddr) -> Result<Self, Error> {
        Self::open(Socket::Udp(connect_udp(interface)?), None)
    }

    /// Connects over TCP with KNX IP Secure.
    pub fn connect_secure(interface: SocketAddr, user: &SecureUser) -> Result<Self, Error> {
        let stream = TcpStream::connect_timeout(&interface, CONNECT_TIMEOUT)?;
        stream.set_nodelay(true)?;
        let socket = Socket::Tcp {
            stream,
            buffer: Vec::new(),
        };
        Self::open(socket, Some(user))
    }

    fn open(mut socket: Socket, user: Option<&SecureUser>) -> Result<Self, Error> {
        let session = match user {
            Some(user) => Some(Session::open(user, &mut |request| {
                socket.send(request)?;
                let end = Instant::now() + CONNECT_TIMEOUT;
                socket.receive(end)?.ok_or(Error::Timeout("secure session"))
            })?),
            None => None,
        };
        let now = Instant::now();
        let mut tunnel = Self {
            socket,
            session,
            channel: 0,
            address: 0,
            sent: 0,
            received: 0,
            waiting: VecDeque::new(),
            opened: now,
            last_heartbeat: now,
            recording: Vec::new(),
            is_open: false,
            is_lost: false,
        };
        // Zeros let the interface answer to the sender of the request.
        let endpoint = tunnel.endpoint();
        let request = [&endpoint[..], &endpoint, &[4, 4, 2, 0]].concat();
        tunnel.send_frame(&frame(0x0205, &request))?;
        let response = tunnel.wait_for(0x0206, CONNECT_TIMEOUT, "connect")?;
        match response[..] {
            [channel, 0, _, _, _, _, _, _, _, _, 4, 4, high, low] => {
                tunnel.channel = channel;
                tunnel.address = u16::from_be_bytes([high, low]);
                tunnel.is_open = true;
                Ok(tunnel)
            }
            [_, status, ..] if status != 0 => Err(Error::Refused(status)),
            _ => Err(Error::Protocol("connect response".into())),
        }
    }

    /// The individual address that the interface gave to this tunnel.
    pub fn address(&self) -> String {
        format_address(self.address)
    }

    /// The individual address of the interface itself. It answers this without a
    /// session, also if its tunnels are protected.
    pub fn interface_address(&self) -> Result<u16, Error> {
        let interface = match &self.socket {
            Socket::Udp(socket) => socket.peer_addr()?,
            Socket::Tcp { stream, .. } => stream.peer_addr()?,
        };
        let mut socket = Socket::Udp(connect_udp(interface)?);
        for _ in 0..3 {
            socket.send(&frame(0x0203, &[8, 1, 0, 0, 0, 0, 0, 0]))?;
            let end = Instant::now() + ACK_TIMEOUT;
            while let Some(answer) = socket.receive(end)? {
                // The first part describes the device, with its address.
                if service(&answer) == 0x0204
                    && let Some([_, 1, _, _, high, low, ..]) = answer.get(6..)
                {
                    return Ok(u16::from_be_bytes([*high, *low]));
                }
            }
        }
        Err(Error::Timeout("description of the interface"))
    }

    /// Whether it still makes sense to send something. If not, only a new tunnel
    /// helps.
    pub fn is_alive(&self) -> bool {
        self.is_open && !self.is_lost
    }

    /// All telegrams so far.
    pub fn recording(&self) -> &[Telegram] {
        &self.recording
    }

    /// Without this, the recording of a tunnel that stays open grows forever.
    pub fn clear_recording(&mut self) {
        self.recording.clear();
    }

    /// Sends a telegram in the cEMI format.
    pub fn send(&mut self, cemi: &[u8]) -> Result<(), Error> {
        if !self.is_alive() {
            return Err(Error::Closed);
        }
        self.heartbeat()?;
        let sequence = self.sent;
        self.sent = self.sent.wrapping_add(1);
        let mut body = vec![4, self.channel, sequence, 0];
        body.extend(cemi);
        let request = frame(0x0420, &body);
        self.record(Direction::Sent, cemi);
        self.send_frame(&request)?;
        if matches!(self.socket, Socket::Tcp { .. }) {
            return Ok(());
        }
        // UDP may lose a frame, so the interface confirms each one.
        for attempt in 0..2 {
            if attempt > 0 {
                self.send_frame(&request)?;
            }
            let end = Instant::now() + ACK_TIMEOUT;
            while let Some((service, body)) = self.next(end)? {
                if service == 0x0421 && body.get(2) == Some(&sequence) {
                    return match body.get(3) {
                        Some(0) => Ok(()),
                        status => Err(Error::Refused(status.copied().unwrap_or(0xFF))),
                    };
                }
            }
        }
        self.is_lost = true;
        Err(Error::Timeout("tunnelling acknowledgement"))
    }

    /// The next telegram from the bus, or `None` if there is none until `end`.
    pub fn receive(&mut self, end: Instant) -> Result<Option<Vec<u8>>, Error> {
        loop {
            if let Some(cemi) = self.waiting.pop_front() {
                return Ok(Some(cemi));
            }
            self.heartbeat()?;
            if self.next(end)?.is_none() {
                return Ok(self.waiting.pop_front());
            }
        }
    }

    /// Telegrams that were received but are for someone else to handle.
    pub(crate) fn put_back(&mut self, telegrams: Vec<Vec<u8>>) {
        for cemi in telegrams.into_iter().rev() {
            self.waiting.push_front(cemi);
        }
    }

    fn heartbeat(&mut self) -> Result<(), Error> {
        if self.last_heartbeat.elapsed() < HEARTBEAT {
            return Ok(());
        }
        self.last_heartbeat = Instant::now();
        let request = [&[self.channel, 0][..], &self.endpoint()].concat();
        self.send_frame(&frame(0x0207, &request))?;
        match self.wait_for(0x0208, CONNECT_TIMEOUT, "connection state")?[..] {
            [_, 0] => Ok(()),
            _ => Err(Error::Closed),
        }
    }

    fn endpoint(&self) -> [u8; 8] {
        let protocol = match self.socket {
            Socket::Udp(_) => 1,
            Socket::Tcp { .. } => 2,
        };
        [8, protocol, 0, 0, 0, 0, 0, 0]
    }

    fn wait_for(
        &mut self,
        wanted: u16,
        timeout: Duration,
        what: &'static str,
    ) -> Result<Vec<u8>, Error> {
        let end = Instant::now() + timeout;
        while let Some((service, body)) = self.next(end)? {
            if service == wanted {
                return Ok(body);
            }
        }
        Err(Error::Timeout(what))
    }

    /// Handles one frame of the interface. Telegrams go to `waiting`.
    fn next(&mut self, end: Instant) -> Result<Option<(u16, Vec<u8>)>, Error> {
        let Some(mut received) = self.socket.receive(end)? else {
            return Ok(None);
        };
        if let Some(session) = &mut self.session {
            received = session.unwrap(&received)?;
        }
        let service = service(&received);
        let body = received.get(6..).unwrap_or_default().to_vec();
        match (service, &body[..]) {
            (0x0420, [_, channel, sequence, _, cemi @ ..]) if *channel == self.channel => {
                let is_udp = matches!(self.socket, Socket::Udp(_));
                if is_udp {
                    let is_repeated = *sequence == self.received.wrapping_sub(1);
                    if *sequence != self.received && !is_repeated {
                        return Ok(Some((service, body)));
                    }
                    let ack = frame(0x0421, &[4, self.channel, *sequence, 0]);
                    self.send_frame(&ack)?;
                    if is_repeated {
                        return Ok(Some((service, body)));
                    }
                    self.received = self.received.wrapping_add(1);
                }
                self.record(Direction::Received, cemi);
                self.waiting.push_back(cemi.to_vec());
            }
            (0x0209, [channel, ..]) if *channel == self.channel => {
                self.send_frame(&frame(0x020A, &[self.channel, 0]))?;
                self.is_open = false;
                return Err(Error::Closed);
            }
            // 4 only keeps the session alive.
            (0x0954, [status, ..]) if *status != 4 => {
                self.is_open = false;
                return Err(Error::Closed);
            }
            _ => {}
        }
        Ok(Some((service, body)))
    }

    fn send_frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        let result = match &mut self.session {
            Some(session) => self.socket.send(&session.wrap(frame)),
            None => self.socket.send(frame),
        };
        self.is_lost |= result.is_err();
        result
    }

    fn record(&mut self, direction: Direction, cemi: &[u8]) {
        self.recording.push(Telegram {
            time: self.opened.elapsed(),
            direction,
            cemi: cemi.to_vec(),
        });
    }
}

fn connect_udp(interface: SocketAddr) -> Result<UdpSocket, Error> {
    let any = if interface.ip().is_loopback() {
        "127.0.0.1:0"
    } else {
        "0.0.0.0:0"
    };
    let socket = UdpSocket::bind(any)?;
    socket.connect(interface)?;
    Ok(socket)
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if self.is_open {
            let request = [&[self.channel, 0][..], &self.endpoint()].concat();
            if self.send_frame(&frame(0x0209, &request)).is_ok() {
                let _ = self.wait_for(0x020A, ACK_TIMEOUT, "disconnect");
            }
        }
    }
}

impl Socket {
    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        match self {
            Self::Udp(socket) => {
                socket.send(frame)?;
            }
            Self::Tcp { stream, .. } => stream.write_all(frame)?,
        }
        Ok(())
    }

    /// One whole frame, or `None` if none arrives until `end`.
    fn receive(&mut self, end: Instant) -> Result<Option<Vec<u8>>, Error> {
        loop {
            if let Self::Tcp { buffer, .. } = self
                && let Some(frame) = take_frame(buffer)?
            {
                return Ok(Some(frame));
            }
            let mut bytes = [0; 2048];
            let length = match self {
                Self::Udp(socket) => read_until(socket, end, |socket| socket.recv(&mut bytes)),
                Self::Tcp { stream, .. } => {
                    read_until(stream, end, |mut stream| stream.read(&mut bytes))
                }
            }?;
            let Some(length) = length else {
                return Ok(None);
            };
            match self {
                Self::Udp(_) => return Ok(Some(bytes[..length].to_vec())),
                Self::Tcp { .. } if length == 0 => return Err(Error::Closed),
                Self::Tcp { buffer, .. } => buffer.extend(&bytes[..length]),
            }
        }
    }
}

fn take_frame(buffer: &mut Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
    let [0x06, 0x10, _, _, high, low, ..] = buffer[..] else {
        if buffer.len() >= 6 {
            return Err(Error::Protocol("not a KNXnet/IP frame".into()));
        }
        return Ok(None);
    };
    let length = usize::from(u16::from_be_bytes([high, low]));
    if length < 6 {
        return Err(Error::Protocol("not a KNXnet/IP frame".into()));
    }
    if buffer.len() < length {
        return Ok(None);
    }
    let rest = buffer.split_off(length);
    Ok(Some(std::mem::replace(buffer, rest)))
}
