//! Waits for data from a socket.

use std::io::{ErrorKind, Result};
use std::net::{TcpStream, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

/// When a read with a timeout gives up on Windows, data that arrives at this
/// moment can get lost. So the socket is asked again and again there.
const ASKS: bool = cfg!(windows);
const LONGEST_PAUSE: Duration = Duration::from_millis(8);

pub trait Socket {
    fn set_timeout(&self, timeout: Duration) -> Result<()>;
    fn set_nonblocking(&self, is_nonblocking: bool) -> Result<()>;
}

impl Socket for UdpSocket {
    fn set_timeout(&self, timeout: Duration) -> Result<()> {
        self.set_read_timeout(Some(timeout))
    }

    fn set_nonblocking(&self, is_nonblocking: bool) -> Result<()> {
        self.set_nonblocking(is_nonblocking)
    }
}

impl Socket for TcpStream {
    fn set_timeout(&self, timeout: Duration) -> Result<()> {
        self.set_read_timeout(Some(timeout))
    }

    fn set_nonblocking(&self, is_nonblocking: bool) -> Result<()> {
        self.set_nonblocking(is_nonblocking)
    }
}

/// What `read` gets from the socket, or `None` if nothing arrives until `end`.
pub fn read_until<S: Socket, T>(
    socket: &S,
    end: Instant,
    read: impl FnMut(&S) -> Result<T>,
) -> Result<Option<T>> {
    if ASKS {
        ask_until(socket, end, read)
    } else {
        wait_until(socket, end, read)
    }
}

fn wait_until<S: Socket, T>(
    socket: &S,
    end: Instant,
    mut read: impl FnMut(&S) -> Result<T>,
) -> Result<Option<T>> {
    let left = end.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Ok(None);
    }
    socket.set_timeout(left.max(Duration::from_millis(1)))?;
    match read(socket) {
        Ok(data) => Ok(Some(data)),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
        Err(e) => Err(e),
    }
}

fn ask_until<S: Socket, T>(
    socket: &S,
    end: Instant,
    mut read: impl FnMut(&S) -> Result<T>,
) -> Result<Option<T>> {
    socket.set_nonblocking(true)?;
    let mut pause = Duration::from_millis(1);
    let result = loop {
        match read(socket) {
            Ok(data) => break Ok(Some(data)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => break Err(e),
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break Ok(None);
        }
        thread::sleep(pause.min(left));
        pause = (pause * 2).min(LONGEST_PAUSE);
    };
    // Sending should wait.
    socket.set_nonblocking(false)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    type Wait = fn(&UdpSocket, Instant, fn(&UdpSocket) -> Result<u8>) -> Result<Option<u8>>;

    #[test]
    fn both_ways_get_the_data_and_give_up_in_time() {
        let read = |socket: &UdpSocket| {
            let mut buffer = [0];
            socket.recv(&mut buffer).map(|_| buffer[0])
        };
        let ways: [Wait; 2] = [wait_until, ask_until];
        for wait in ways {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
            sender.connect(socket.local_addr().unwrap()).unwrap();
            let start = Instant::now();
            let end = start + Duration::from_millis(50);
            assert_eq!(wait(&socket, end, read).unwrap(), None);
            assert!(start.elapsed() >= Duration::from_millis(45));
            let thread = thread::spawn(move || {
                thread::sleep(Duration::from_millis(50));
                sender.send(&[7]).unwrap();
            });
            let end = Instant::now() + Duration::from_secs(20);
            assert_eq!(wait(&socket, end, read).unwrap(), Some(7));
            assert!(Instant::now() < end);
            thread.join().unwrap();
        }
    }
}
