//! The client against the simulated interface and device.

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use knx_ip::{Access, Device, Error, Identity, SecureUser, Tunnel, crypto};
use knx_sim::{
    LOAD_ERROR, LOADED, LOADING, Passwords, Shared, SimulatedDevice, Simulator, UNLOADED, lock,
};

const DEVICE: u16 = 0x1105;

fn simulator() -> Shared {
    let mut device = SimulatedDevice::new(DEVICE, 0x0705);
    device.memory[0x5000..0x5020].copy_from_slice(&std::array::from_fn::<u8, 32, _>(|i| i as u8));
    Simulator::new(device)
}

fn udp(simulator: &Shared) -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let simulator = simulator.clone();
    thread::spawn(move || knx_sim::serve_udp(&simulator, &socket));
    address
}

fn secure(simulator: &Shared) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let simulator = simulator.clone();
    let passwords = Passwords {
        user: 2,
        user_password: "tünnel".into(),
        device_authentication: "device".into(),
    };
    thread::spawn(move || knx_sim::serve_secure(&simulator, &listener, &passwords));
    address
}

fn user(password: &str, device: &str) -> SecureUser {
    SecureUser {
        id: 2,
        key: crypto::user_key(password),
        identity: Identity::Checked(crypto::device_key(device)),
    }
}

fn check(tunnel: &mut Tunnel, simulator: &Shared) {
    assert_eq!(tunnel.address(), "15.15.251");
    let mut device = Device::connect(tunnel, DEVICE, Access::ReadWrite).unwrap();
    assert_eq!(device.descriptor().unwrap(), 0x0705);
    // Longer than one telegram, and more telegrams than sequence numbers.
    let expected: Vec<u8> = (0..32).chain([0; 200]).collect();
    assert_eq!(device.read_memory(0x5000, 232).unwrap(), expected);
    assert!(matches!(
        device.read_property(0, 200, 1),
        Err(Error::DeviceRefused(_))
    ));

    // The memory is protected until loading starts.
    assert!(matches!(
        device.write_memory(0x5000, &[9]),
        Err(Error::DeviceRefused(_))
    ));
    assert_eq!(
        device
            .write_property(3, 5, 1, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            .unwrap(),
        [LOADING]
    );
    device.write_memory(0x5000, &[9; 30]).unwrap();
    assert_eq!(
        device
            .write_property(3, 5, 1, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            .unwrap(),
        [LOADED]
    );
    device.restart().unwrap();
    let simulator = lock(simulator);
    assert_eq!(simulator.device.memory[0x5000..0x5020][..30], [9; 30]);
    assert_eq!(simulator.device.restarts, 1);
}

#[test]
fn without_encryption() {
    let simulator = simulator();
    let mut tunnel = Tunnel::connect(udp(&simulator)).unwrap();
    check(&mut tunnel, &simulator);
}

#[test]
fn with_knx_ip_secure() {
    let simulator = simulator();
    let address = secure(&simulator);
    let mut tunnel = Tunnel::connect_secure(address, &user("tünnel", "device")).unwrap();
    check(&mut tunnel, &simulator);
}

#[test]
fn wrong_passwords_are_refused() {
    let address = secure(&simulator());
    let result = Tunnel::connect_secure(address, &user("wrong", "device"));
    assert!(matches!(result, Err(Error::WrongCredentials)));
    let result = Tunnel::connect_secure(address, &user("tünnel", "wrong"));
    assert!(matches!(result, Err(Error::NotAuthentic)));
}

#[test]
fn a_read_only_connection_sends_no_writes() {
    let simulator = simulator();
    let mut tunnel = Tunnel::connect(udp(&simulator)).unwrap();
    let mut device = Device::connect(&mut tunnel, DEVICE, Access::ReadOnly).unwrap();
    assert!(matches!(
        device.write_memory(0x100, &[1]),
        Err(Error::ReadOnly)
    ));
    assert!(matches!(
        device.write_memory_unverified(0x100, &[1]),
        Err(Error::ReadOnly)
    ));
    assert!(matches!(
        device.write_property(3, 5, 1, &[4]),
        Err(Error::ReadOnly)
    ));
    assert!(matches!(device.restart(), Err(Error::ReadOnly)));
    // Only connecting and disconnecting.
    let sent: Vec<_> = tunnel
        .recording()
        .iter()
        .map(|t| knx_ip::describe(&t.cemi))
        .collect();
    assert_eq!(
        sent,
        [
            "1.1.5 Connect",
            "1.1.5 Connect",
            "1.1.5 Disconnect",
            "1.1.5 Disconnect"
        ]
    );
}

#[test]
fn a_missing_device_is_reported() {
    let mut tunnel = Tunnel::connect(udp(&simulator())).unwrap();
    let result = Device::connect(&mut tunnel, 0x1106, Access::ReadOnly);
    assert!(matches!(result, Err(Error::Timeout(_))));
}

/// Sends to all devices and returns the answer.
fn broadcast(tunnel: &mut Tunnel, tpdu: &[u8]) -> Option<String> {
    let mut cemi = vec![0x11, 0, 0xB0, 0xE0, 0, 0, 0, 0, tpdu.len() as u8 - 1];
    cemi.extend(tpdu);
    tunnel.send(&cemi).unwrap();
    let end = Instant::now() + Duration::from_millis(300);
    while let Some(cemi) = tunnel.receive(end).unwrap() {
        // Without the confirmation of the own telegram.
        if cemi[0] == 0x29 {
            return Some(knx_ip::describe(&cemi));
        }
    }
    None
}

#[test]
fn a_new_device_takes_an_address_until_it_restarts() {
    const READ: [u8; 2] = [0x01, 0x00];
    let simulator = Simulator::new(SimulatedDevice::empty(0x0705));
    let mut tunnel = Tunnel::connect(udp(&simulator)).unwrap();
    let answer = broadcast(&mut tunnel, &READ).unwrap();
    assert_eq!(answer, "all AddressResponse");
    assert_eq!(broadcast(&mut tunnel, &[0x00, 0xC0, 0x11, 0x05]), None);

    let mut device = Device::connect(&mut tunnel, DEVICE, Access::ReadWrite).unwrap();
    assert_eq!(device.descriptor().unwrap(), 0x0705);
    device.restart().unwrap();
    assert_eq!(broadcast(&mut tunnel, &READ), None);
    assert_eq!(broadcast(&mut tunnel, &[0x00, 0xC0, 0x11, 0x06]), None);
    assert_eq!(lock(&simulator).device.address, DEVICE);
}

#[test]
fn a_system_b_device_decides_where_the_content_is_stored() {
    let simulator = Simulator::new(SimulatedDevice::new(DEVICE, 0x07B0));
    let mut tunnel = Tunnel::connect(udp(&simulator)).unwrap();
    let mut device = Device::connect(&mut tunnel, DEVICE, Access::ReadWrite).unwrap();
    assert_eq!(device.descriptor().unwrap(), 0x07B0);
    // The group objects come before the application.
    assert_eq!(device.read_property(3, 1, 1).unwrap(), [0, 9]);
    assert_eq!(device.read_property(4, 1, 1).unwrap(), [0, 3]);

    let control =
        |device: &mut Device<'_>, value: [u8; 10]| device.write_property(1, 5, 1, &value).unwrap();
    let unload = [4, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let start = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let complete = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let reserve = |high: u8, low: u8| [3, 0x0B, 0, 0, high, low, 1, 0xEE, 0, 0];

    assert_eq!(control(&mut device, unload), [UNLOADED]);
    assert_eq!(device.read_property(1, 7, 1).unwrap(), [0; 4]);
    assert_eq!(control(&mut device, start), [LOADING]);
    assert_eq!(control(&mut device, reserve(0, 4)), [LOADING]);
    let place = device.read_property(1, 7, 1).unwrap();
    let place = u16::from_be_bytes([place[2], place[3]]);
    assert_eq!(device.read_memory(place, 4).unwrap(), [0xEE; 4]);
    device.write_memory(place, &[0, 1, 0x0A, 3]).unwrap();
    // Nothing was reserved after it.
    assert!(matches!(
        device.write_memory(place + 4, &[9]),
        Err(Error::DeviceRefused(_))
    ));
    assert_eq!(control(&mut device, complete), [LOADED]);
    assert!(matches!(
        device.write_memory(place, &[9]),
        Err(Error::DeviceRefused(_))
    ));
    device.use_extended_memory();
    let begin = u32::from(place);
    assert_eq!(device.read_long_memory(begin, 4).unwrap(), [0, 1, 0x0A, 3]);
    assert_eq!(device.read_long_memory(begin, 25).unwrap().len(), 25);
    let refused = device.write_long_memory_verified(begin, &[9]);
    assert!(matches!(refused, Err(Error::DeviceRefused(text)) if text.ends_with("code FC")));
    assert_eq!(device.read_property(1, 27, 1).unwrap()[..4], [0, 0, 0, 4]);

    control(&mut device, start);
    assert_eq!(
        control(&mut device, [3, 0x0B, 0, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0]),
        [LOAD_ERROR]
    );
}

#[test]
fn a_system_b_device_has_room_for_large_settings() {
    let mut device = SimulatedDevice::new(DEVICE, 0x07B0);
    let mut ask = |tpdu: &[u8]| device.handle(1, tpdu).pop().unwrap();
    ask(&[0x03, 0xD7, 4, 5, 0x10, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    // 295390 bytes, filled with FF.
    let reserve = [3, 0x0B, 0, 4, 0x81, 0xDE, 1, 0xFF, 0, 0];
    let answer = ask(&[&[0x03, 0xD7, 4, 5, 0x10, 1][..], &reserve].concat());
    assert_eq!(answer[6..], [LOADING]);
    let place = ask(&[0x03, 0xD5, 4, 7, 0x10, 1]);
    let start = u32::from_be_bytes(place[6..].try_into().unwrap());
    let [_, a, b, c] = (start + 295_388).to_be_bytes();

    let write = |data: &[u8]| [&[0x01, 0xFB, data.len() as u8, a, b, c], data].concat();
    assert_eq!(ask(&write(&[1, 2])), [0x01, 0xFC, 0, a, b, c]);
    // The last byte is outside.
    assert_eq!(ask(&write(&[1, 2, 3])), [0x01, 0xFC, 0xFC, a, b, c]);
    let answer = ask(&[0x01, 0xFD, 2, a, b, c]);
    assert_eq!(answer, [0x01, 0xFE, 0, a, b, c, 1, 2]);

    // The services that ETS uses: 4 bits of the address are in the first byte.
    let head = |count: u8| [a << 4 | count, b, c];
    assert_eq!(
        ask(&[&[0x02, 0xC0][..], &head(2)].concat()),
        [&[0x02, 0xC1][..], &head(2), &[1, 2]].concat()
    );
    // Answered in verify mode, with what is stored.
    let write = [&[0x02, 0xC2][..], &head(2), &[3, 4]].concat();
    ask(&[0x03, 0xD7, 0, 14, 0x10, 1, 4]);
    let answer = ask(&write);
    assert_eq!(answer, [&[0x02, 0xC1][..], &head(2), &[3, 4]].concat());
    // Two bytes for the address and two for the object.
    assert_eq!(ask(&[0x03, 0xD8, 2, 23, 0])[5], 0x94);

    for number in 1..=2 {
        let stamp = [0, 0, 0, number, 0, 0x32, 0, 0, 0, 0];
        ask(&[&[0x03, 0xD7, 4, 27, 0x10, number][..], &stamp].concat());
    }
    let answer = ask(&[0x03, 0xD5, 4, 27, 0x20, 1]);
    assert_eq!(answer[2..6], [4, 27, 0x20, 1]);
    assert_eq!((answer.len(), answer[9], answer[19]), (26, 1, 2));
}

#[test]
fn an_old_coupler_has_a_second_bus_coupling_unit() {
    let simulator = Simulator::new(SimulatedDevice::new(DEVICE, 0x0911));
    let mut tunnel = Tunnel::connect(udp(&simulator)).unwrap();
    let mut device = Device::connect(&mut tunnel, DEVICE, Access::ReadWrite).unwrap();
    device.write_second_memory(0x011B, &[0x7B, 0xFF]).unwrap();
    let found = device.read_second_memory(0x011A, 4).unwrap();
    assert_eq!(found, [0, 0x7B, 0xFF, 0]);
    // It has an address range of its own.
    assert_eq!(device.read_memory(0x011A, 4).unwrap(), [0; 4]);
}
