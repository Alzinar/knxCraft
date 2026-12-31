//! Listens to the bus in the background.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use knx_ip::{BusTelegram, Error, Interface, Tunnel};

use crate::Telegram;

/// If nobody takes the telegrams, the oldest ones are lost after so many. That
/// is more than a day with one telegram each second.
pub const MAX_TELEGRAMS: usize = 100_000;
/// How long it can take until the thread notices that it should stop.
const POLL: Duration = Duration::from_millis(100);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(5);
/// For saying goodbye to the interface when the program ends. Otherwise the
/// interface keeps the tunnel for two minutes.
const GOODBYE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub enum State {
    Connecting,
    /// Connected. Telegrams are kept unless the recorder is paused.
    Connected,
    /// The connection was lost and is tried again until the recorder is stopped.
    Reconnecting(Arc<Error>),
    /// With the reason, unless it was asked to stop.
    Ended(Option<Arc<Error>>),
}

struct Content {
    state: State,
    telegrams: Vec<Telegram>,
    last_number: u64,
    connections_lost: usize,
}

struct Shared {
    content: Mutex<Content>,
    is_paused: AtomicBool,
    is_stopped: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
}

/// Records what is sent on the bus, until it is stopped or dropped.
pub struct Recorder {
    shared: Arc<Shared>,
    /// Closed when the thread has ended.
    ended: Receiver<()>,
}

impl Recorder {
    /// `notify` is called from another thread after every telegram and every
    /// change of the state.
    pub fn start(interface: Interface, notify: impl Fn() + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            content: Mutex::new(Content {
                state: State::Connecting,
                telegrams: Vec::new(),
                last_number: 0,
                connections_lost: 0,
            }),
            is_paused: AtomicBool::new(false),
            is_stopped: AtomicBool::new(false),
            notify: Box::new(notify),
        });
        let (sender, ended) = channel();
        let thread_shared = Arc::clone(&shared);
        thread::spawn(move || {
            let error = thread_shared.run(&interface);
            thread_shared.set(State::Ended(error.map(Arc::new)));
            drop(sender);
        });
        Self { shared, ended }
    }

    pub fn state(&self) -> State {
        self.shared.lock().state.clone()
    }

    pub fn has_ended(&self) -> bool {
        matches!(self.state(), State::Ended(_))
    }

    /// Telegrams that arrive during a pause are not kept. The connection stays.
    pub fn set_paused(&self, is_paused: bool) {
        self.shared.is_paused.store(is_paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.shared.is_paused.load(Ordering::Relaxed)
    }

    /// Does not wait until the connection is closed.
    pub fn stop(&self) {
        self.shared.is_stopped.store(true, Ordering::Relaxed);
    }

    /// The telegrams since the last call.
    pub fn take(&self) -> Vec<Telegram> {
        std::mem::take(&mut self.shared.lock().telegrams)
    }

    /// How often telegrams may be missing because the connection was lost.
    pub fn connections_lost(&self) -> usize {
        self.shared.lock().connections_lost
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
        let _ = self.ended.recv_timeout(GOODBYE);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Content> {
        self.content.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, state: State) {
        self.lock().state = state;
        (self.notify)();
    }

    fn is_stopped(&self) -> bool {
        self.is_stopped.load(Ordering::Relaxed)
    }

    /// Returns why it has ended, unless it was asked to stop.
    fn run(&self, interface: &Interface) -> Option<Error> {
        let mut was_connected = false;
        while !self.is_stopped() {
            let (error, pause) = match interface.connect() {
                Ok(mut tunnel) => {
                    was_connected = true;
                    self.set(State::Connected);
                    let Err(error) = self.record(&mut tunnel) else {
                        return None;
                    };
                    self.lock().connections_lost += 1;
                    (error, FIRST_RETRY)
                }
                // Probably the address is wrong, so the user has to know.
                Err(error) if !was_connected => return Some(error),
                Err(error) => (error, RETRY),
            };
            self.set(State::Reconnecting(Arc::new(error)));
            let end = Instant::now() + pause;
            while Instant::now() < end && !self.is_stopped() {
                thread::sleep(POLL);
            }
        }
        None
    }

    fn record(&self, tunnel: &mut Tunnel) -> Result<(), Error> {
        while !self.is_stopped() {
            let received = tunnel.receive(Instant::now() + POLL)?;
            tunnel.clear_recording();
            let content = received.and_then(|cemi| BusTelegram::parse(&cemi));
            let Some(content) = content else { continue };
            if self.is_paused.load(Ordering::Relaxed) {
                continue;
            }
            self.keep(content);
            (self.notify)();
        }
        Ok(())
    }

    fn keep(&self, telegram: BusTelegram) {
        let mut content = self.lock();
        content.last_number += 1;
        let number = content.last_number;
        if content.telegrams.len() >= MAX_TELEGRAMS {
            // Many at once, because all others have to move.
            content.telegrams.drain(..MAX_TELEGRAMS / 10);
        }
        content.telegrams.push(Telegram {
            number,
            time: SystemTime::now(),
            content: telegram,
        });
    }
}
