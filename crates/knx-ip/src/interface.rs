//! Where the bus can be reached.

use std::io::{Error as IoError, ErrorKind};
use std::net::ToSocketAddrs;

use crate::{Error, SecureUser, Tunnel};

/// The usual port of KNXnet/IP.
pub const PORT: u16 = 3671;

#[derive(Clone)]
pub struct Interface {
    /// Name or IPv4 address.
    pub host: String,
    pub port: u16,
    /// With KNX IP Secure.
    pub user: Option<SecureUser>,
}

impl Interface {
    pub fn connect(&self) -> Result<Tunnel, Error> {
        let missing = || IoError::new(ErrorKind::NotFound, "no IPv4 address");
        let address = (self.host.as_str(), self.port)
            .to_socket_addrs()?
            // The interfaces only know IPv4.
            .find(|address| address.is_ipv4())
            .ok_or_else(missing)?;
        match &self.user {
            Some(user) => Tunnel::connect_secure(address, user),
            None => Tunnel::connect(address),
        }
    }
}
