//! Finds the KNXnet/IP interfaces in the local network.
//!
//! The search asks the interfaces themselves. It sends nothing to the bus.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use socket2::SockRef;

use crate::secure::frame;
use crate::{Error, PORT, format_address};

/// All KNXnet/IP devices listen to this address.
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 23, 12);
const SEARCH_TIME: Duration = Duration::from_secs(3);
/// A lost telegram should not hide an interface, so the search is repeated.
const REPEAT: Duration = Duration::from_secs(1);

/// Service families
const TUNNELLING: u8 = 4;

/// An interface that offers tunnels to the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundInterface {
    pub address: SocketAddrV4,
    /// Its individual address, such as `1.1.5`.
    pub individual_address: String,
    /// The name that is stored in the interface.
    pub name: String,
    /// Tunnels need KNX IP Secure. Old interfaces do not tell.
    pub needs_secure: Option<bool>,
}

/// Searches in all networks of this computer for some seconds. `report` gets the
/// whole list whenever it changes.
pub fn search(report: &mut dyn FnMut(&[FoundInterface])) -> Result<(), Error> {
    let group = SocketAddr::from((GROUP, PORT));
    let networks = if_addrs::get_if_addrs()?;
    let networks = networks.iter().filter(|network| !network.is_loopback());
    let targets = networks.filter_map(|network| match network.ip() {
        IpAddr::V4(own) => Some((own, group)),
        IpAddr::V6(_) => None,
    });
    run(&targets.collect::<Vec<_>>(), SEARCH_TIME, report)
}

/// Asks only the interface at this address.
pub fn search_at(
    address: SocketAddr,
    time: Duration,
    report: &mut dyn FnMut(&[FoundInterface]),
) -> Result<(), Error> {
    run(&[(Ipv4Addr::UNSPECIFIED, address)], time, report)
}

/// The targets come with the own address in their network.
fn run(
    targets: &[(Ipv4Addr, SocketAddr)],
    time: Duration,
    report: &mut dyn FnMut(&[FoundInterface]),
) -> Result<(), Error> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let port = socket.local_addr()?.port();
    let start = Instant::now();
    let mut found = Vec::new();
    let mut buffer = [0; 2048];
    let mut next_request = Some(start);
    while start.elapsed() < time {
        if next_request.is_some_and(|next| Instant::now() >= next) {
            next_request = (next_request == Some(start)).then(|| start + REPEAT);
            ask(&socket, port, targets)?;
        }
        let end = next_request.map_or(start + time, |next| next.min(start + time));
        let left = end.saturating_duration_since(Instant::now());
        socket.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let (length, sender) = match socket.recv_from(&mut buffer) {
            Ok(received) => received,
            Err(error) => match error.kind() {
                // Windows reports here that a request found no receiver.
                ErrorKind::WouldBlock
                | ErrorKind::TimedOut
                | ErrorKind::Interrupted
                | ErrorKind::ConnectionReset => continue,
                _ => return Err(error.into()),
            },
        };
        let Some(answer) = parse(&buffer[..length], sender) else {
            continue;
        };
        if note(&mut found, answer) {
            report(&found);
        }
    }
    Ok(())
}

/// Fails only if no request could be sent at all.
fn ask(socket: &UdpSocket, port: u16, targets: &[(Ipv4Addr, SocketAddr)]) -> Result<(), Error> {
    let mut result = Err(Error::Timeout("no network"));
    for (own, target) in targets {
        if target.ip().is_multicast()
            && let Err(error) = SockRef::from(socket).set_multicast_if_v4(own)
        {
            if result.is_err() {
                result = Err(error.into());
            }
            continue;
        }
        let (ip, port) = (own.octets(), port.to_be_bytes());
        // Zeros let the interface answer to the sender of the request.
        let port = if own.is_unspecified() { [0, 0] } else { port };
        let endpoint = [8, 1, ip[0], ip[1], ip[2], ip[3], port[0], port[1]];
        // Only the answer to the second one tells about KNX IP Secure, but old
        // interfaces do not know it.
        for service in [0x0201, 0x020B] {
            match socket.send_to(&frame(service, &endpoint), target) {
                Ok(_) => result = Ok(()),
                Err(error) if result.is_err() => result = Err(error.into()),
                Err(_) => {}
            }
        }
    }
    result
}

/// Adds the answer to the list. Returns whether that is news.
fn note(found: &mut Vec<FoundInterface>, mut answer: FoundInterface) -> bool {
    let known = found.iter_mut().find(|f| f.address == answer.address);
    let Some(known) = known else {
        found.push(answer);
        found.sort_by_key(|f| f.address);
        return true;
    };
    answer.needs_secure = answer.needs_secure.or(known.needs_secure);
    let is_news = *known != answer;
    *known = answer;
    is_news
}

/// Reads an answer. Devices without tunnels are left out.
fn parse(data: &[u8], sender: SocketAddr) -> Option<FoundInterface> {
    let [0x06, 0x10, 0x02, service @ (0x02 | 0x0C), high, low, ..] = data else {
        return None;
    };
    let body = data.get(6..usize::from(u16::from_be_bytes([*high, *low])))?;
    let [8, 1, a, b, c, d, p1, p2, blocks @ ..] = body else {
        return None;
    };
    let mut blocks = blocks;
    let address = match (Ipv4Addr::new(*a, *b, *c, *d), sender) {
        (ip, SocketAddr::V4(sender)) if ip.is_unspecified() => sender,
        (ip, _) => SocketAddrV4::new(ip, u16::from_be_bytes([*p1, *p2])),
    };

    let mut device = None;
    let mut has_tunnels = false;
    let mut needs_secure = (*service == 0x0C).then_some(false);
    while let [length, kind, ..] = blocks {
        let (block, rest) = blocks.split_at_checked(usize::from(*length))?;
        let content = block.get(2..)?;
        let has_tunnelling = || content.chunks(2).any(|family| family[0] == TUNNELLING);
        match kind {
            1 => {
                let individual = u16::from_be_bytes([*content.get(2)?, *content.get(3)?]);
                // ISO 8859-1, filled up with zeros
                let name = content.get(22..52)?.iter().take_while(|byte| **byte != 0);
                let name: String = name.map(|byte| char::from(*byte)).collect();
                device = Some((format_address(individual), name.trim().to_owned()));
            }
            2 => has_tunnels |= has_tunnelling(),
            6 if has_tunnelling() => {
                has_tunnels = true;
                needs_secure = Some(true);
            }
            _ => {}
        }
        blocks = rest;
    }
    let (individual_address, name) = device?;
    has_tunnels.then_some(FoundInterface {
        address,
        individual_address,
        name,
        needs_secure,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: &str = "192.0.2.7:3671";

    fn answer(service: u16, ip: [u8; 4], families: &[&[u8]]) -> Vec<u8> {
        let mut body = vec![8, 1, ip[0], ip[1], ip[2], ip[3], 0x0E, 0x57];
        body.extend([0x36, 1, 2, 0, 0x11, 0x1C]);
        body.extend([0; 18]);
        let mut name = b"B\xFCro".to_vec();
        name.resize(30, 0);
        body.extend(name);
        body.extend(families.concat());
        frame(service, &body)
    }

    fn read(data: &[u8]) -> Option<FoundInterface> {
        parse(data, SENDER.parse().unwrap())
    }

    #[test]
    fn reads_who_has_answered() {
        let old = read(&answer(0x0202, [192, 0, 2, 9], &[&[6, 2, 2, 1, 4, 1]])).unwrap();
        assert_eq!(old.address, "192.0.2.9:3671".parse().unwrap());
        assert_eq!(old.individual_address, "1.1.28");
        assert_eq!(old.name, "Büro");
        assert_eq!(old.needs_secure, None);

        let families: [&[u8]; 2] = [&[6, 2, 2, 2, 4, 2], &[4, 6, 4, 1]];
        let secure = read(&answer(0x020C, [0; 4], &families)).unwrap();
        assert_eq!(secure.address, SENDER.parse().unwrap());
        assert_eq!(secure.needs_secure, Some(true));
        // Secure routing says nothing about tunnels.
        let families: [&[u8]; 2] = [&[6, 2, 2, 2, 4, 2], &[4, 6, 5, 1]];
        let open = read(&answer(0x020C, [0; 4], &families)).unwrap();
        assert_eq!(open.needs_secure, Some(false));
    }

    #[test]
    fn leaves_out_other_devices_and_broken_answers() {
        assert_eq!(read(&answer(0x0202, [0; 4], &[&[4, 2, 5, 1]])), None);
        let data = answer(0x020C, [0; 4], &[&[6, 2, 2, 2, 4, 2], &[4, 6, 4, 1]]);
        for length in 0..data.len() {
            assert_eq!(read(&data[..length]), None);
        }
        for length in [0, 1, 200] {
            assert_eq!(read(&answer(0x0202, [0; 4], &[&[length, 2, 4, 1]])), None);
        }
    }

    #[test]
    fn keeps_what_only_the_extended_answer_tells() {
        let plain = answer(0x0202, [0; 4], &[&[4, 2, 4, 1]]);
        let extended = answer(0x020C, [0; 4], &[&[4, 2, 4, 2], &[4, 6, 4, 1]]);
        let mut found = Vec::new();
        assert!(note(&mut found, read(&plain).unwrap()));
        assert!(note(&mut found, read(&extended).unwrap()));
        assert!(!note(&mut found, read(&plain).unwrap()));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].needs_secure, Some(true));
    }
}
