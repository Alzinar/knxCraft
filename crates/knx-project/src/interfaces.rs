//! What is needed to open a secure connection to an interface of the project.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::devices::find_devices;
use crate::program::collect;
use crate::xml::Element;
use crate::{Error, ProjectFile};

/// The number of an unprotected device.
const NO_KEY: &str = "4294967295";

/// A tunnel of an interface with KNX IP Secure.
///
/// The keys open the tunnel just like the passwords they are made from, so
/// they must not be shown or logged.
#[derive(Clone, PartialEq, Eq)]
pub struct SecureTunnel {
    /// Counted from 1, as in the product data.
    pub number: u8,
    pub user_key: [u8; 16],
    /// Proves that it is the right interface.
    pub device_key: Option<[u8; 16]>,
}

impl fmt::Debug for SecureTunnel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecureTunnel({}, ..)", self.number)
    }
}

impl ProjectFile {
    /// The ID of the device with this individual address.
    pub fn device_id(&self, address: &str) -> Result<String, Error> {
        let mut devices = Vec::new();
        find_devices(self.groups().root(), ["-", "-"], &mut devices);
        let device = devices.into_iter().find(|(found, _)| found == address);
        let id = device.and_then(|(_, element)| element.attribute("Id"));
        id.map(str::to_owned)
            .ok_or_else(|| Error::NotFound(address.to_owned()))
    }

    /// The IDs of all devices with this individual address. Devices without an
    /// address may look the same, for example `1.1.-`.
    pub fn device_ids(&self, address: &str) -> Vec<String> {
        let mut devices = Vec::new();
        find_devices(self.groups().root(), ["-", "-"], &mut devices);
        let devices = devices.into_iter().filter(|(found, _)| found == address);
        let ids = devices.filter_map(|(_, element)| element.attribute("Id"));
        ids.map(str::to_owned).collect()
    }

    /// The secure tunnels of the device with this individual address.
    pub fn secure_tunnels(&self, address: &str) -> Result<Vec<SecureTunnel>, Error> {
        let mut devices = Vec::new();
        find_devices(self.groups().root(), ["-", "-"], &mut devices);
        let device = devices.into_iter().find(|(found, _)| found == address);
        let (_, device) = device.ok_or_else(|| Error::NotFound(address.to_owned()))?;

        let mut security = Vec::new();
        collect(device, "Security", &mut security);
        let device_key = [
            "LoadedDeviceAuthenticationCodeHash",
            "DeviceAuthenticationCodeHash",
        ]
        .into_iter()
        .find_map(|name| key(security.first()?, name));

        let mut interfaces = Vec::new();
        collect(device, "BusInterface", &mut interfaces);
        let tunnel = |interface: &Element| {
            let (_, number) = interface.attribute("RefId")?.rsplit_once("BI-")?;
            Some(SecureTunnel {
                number: number.parse().ok()?,
                user_key: key(interface, "PasswordHash")?,
                device_key,
            })
        };
        let mut tunnels: Vec<_> = interfaces.into_iter().filter_map(tunnel).collect();
        tunnels.sort_by_key(|tunnel| tunnel.number);
        Ok(tunnels)
    }

    /// Whether ETS has put a device into operation with KNX Data Secure. Then it
    /// has a tool key, and accepts only encrypted access.
    pub fn is_data_secure(&self, device_id: &str) -> bool {
        let mut devices = Vec::new();
        find_devices(self.groups().root(), ["-", "-"], &mut devices);
        let mut devices = devices.into_iter().map(|(_, device)| device);
        let device = devices.find(|device| device.attribute("Id") == Some(device_id));
        let mut security = Vec::new();
        if let Some(device) = device {
            collect(device, "Security", &mut security);
        }
        security.iter().any(|element| {
            let key = element.attribute("LoadedToolKey");
            key.is_some_and(|key| !key.is_empty())
        })
    }

    /// Whether the devices are locked with a key (the BCU key in ETS).
    pub fn has_device_key(&self) -> bool {
        self.groups().root().any(&mut |element| {
            element
                .attribute("BCUKey")
                .is_some_and(|key| key != NO_KEY && !key.is_empty())
        })
    }
}

fn key(element: &Element, attribute: &str) -> Option<[u8; 16]> {
    let decoded = STANDARD.decode(element.attribute(attribute)?).ok()?;
    decoded.try_into().ok()
}
