//! The client against the simulated interface and device.

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::thread;

use knx_ip::{Access, Device, Error, Identity, SecureUser, Tunnel, crypto};
use knx_sim::{LOADED, LOADING, Passwords, Shared, SimulatedDevice, Simulator, lock};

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
