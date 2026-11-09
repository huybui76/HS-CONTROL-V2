//! Incoming OSC: one UDP socket, one thread.
//!
//! The receive thread decodes each datagram (hardened, see [`crate::codec`]), updates
//! liveness and learn state, and hands messages to the consumer over a bounded channel.
//! If the consumer is slow the oldest unread data stays and *new* messages are counted as
//! dropped: the receive thread never blocks.

use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use hs_clock::{Clock, MonoTime};
use hs_timecode::ShowTime;

use crate::arg::Arg;
use crate::codec::{decode_datagram, DecodeError, MAX_UDP_PAYLOAD};
use crate::error::OscError;
use crate::learn::{LearnSession, LearnedAddress};
use crate::liveness::{Liveness, LivenessTracker};

/// How often the receive thread checks the stop flag.
const POLL: Duration = Duration::from_millis(20);

/// Default OSC input port (Resolume's default output port is configurable; 7000 matches
/// the usual "send to the show computer" setup).
pub const DEFAULT_PORT: u16 = 7000;

/// One received OSC message.
#[derive(Debug, Clone, PartialEq)]
pub struct OscInEvent {
    /// When the datagram arrived, on the clock given to the listener.
    pub recv: MonoTime,
    pub address: String,
    pub args: Vec<Arg>,
    pub src: SocketAddr,
}

#[derive(Debug, Clone)]
pub struct ListenerConfig {
    pub bind: SocketAddr,
    /// Messages buffered for the consumer before new ones are dropped.
    pub channel_capacity: usize,
}

impl ListenerConfig {
    pub fn new(bind: SocketAddr) -> Self {
        Self {
            bind,
            channel_capacity: 4096,
        }
    }
}

#[derive(Debug, Default)]
pub struct ListenerStats {
    pub datagrams: AtomicU64,
    pub messages: AtomicU64,
    /// Not valid OSC (also counts too large and too deep).
    pub malformed: AtomicU64,
    pub too_large: AtomicU64,
    pub too_deep: AtomicU64,
    /// Valid messages the consumer was too slow to take.
    pub dropped: AtomicU64,
    /// Receive-thread panics that were caught and survived.
    pub panics: AtomicU64,
}

#[derive(Debug, Default)]
struct LearnState {
    active: bool,
    session: LearnSession,
}

#[derive(Debug, Default)]
struct Shared {
    liveness: Mutex<LivenessTracker>,
    learn: Mutex<LearnState>,
}

/// A running OSC input. Dropping it stops the thread and frees the port.
#[derive(Debug)]
pub struct OscListener {
    local_addr: SocketAddr,
    events: Receiver<OscInEvent>,
    stats: Arc<ListenerStats>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl OscListener {
    /// Bind and start receiving. A busy port gives [`OscError::PortInUse`].
    pub fn start(config: ListenerConfig, clock: Arc<dyn Clock>) -> Result<Self, OscError> {
        let socket = UdpSocket::bind(config.bind).map_err(|source| {
            if source.kind() == io::ErrorKind::AddrInUse {
                OscError::PortInUse(config.bind)
            } else {
                OscError::Bind {
                    addr: config.bind,
                    source,
                }
            }
        })?;
        socket
            .set_read_timeout(Some(POLL))
            .map_err(|source| OscError::Bind {
                addr: config.bind,
                source,
            })?;
        let local_addr = socket.local_addr().map_err(|source| OscError::Bind {
            addr: config.bind,
            source,
        })?;

        let (tx, rx) = bounded(config.channel_capacity.max(1));
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(ListenerStats::default());
        let shared = Arc::new(Shared::default());

        let worker = Worker {
            socket,
            clock,
            tx,
            stats: Arc::clone(&stats),
            shared: Arc::clone(&shared),
            stop: Arc::clone(&stop),
        };
        let handle = thread::Builder::new()
            .name("osc-in".into())
            .spawn(move || worker.run())
            .map_err(OscError::Thread)?;

        Ok(Self {
            local_addr,
            events: rx,
            stats,
            shared,
            stop,
            handle: Some(handle),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Messages for the consumer, oldest first.
    pub fn events(&self) -> &Receiver<OscInEvent> {
        &self.events
    }

    pub fn stats(&self) -> Arc<ListenerStats> {
        Arc::clone(&self.stats)
    }

    /// Start collecting addresses. Clears anything collected before.
    pub fn start_learn(&self) {
        let mut learn = self
            .shared
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        learn.session.clear();
        learn.active = true;
    }

    /// Addresses collected so far, ranked, without stopping.
    pub fn learn_snapshot(&self) -> Vec<LearnedAddress> {
        self.shared
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .session
            .ranked()
    }

    /// Stop collecting and return the ranked addresses.
    pub fn stop_learn(&self) -> Vec<LearnedAddress> {
        let mut learn = self
            .shared
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        learn.active = false;
        learn.session.ranked()
    }

    pub fn is_learning(&self) -> bool {
        self.shared
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active
    }

    /// Whether `source` has sent anything recently.
    pub fn liveness_of(&self, source: IpAddr, now: MonoTime, timeout: ShowTime) -> Liveness {
        self.shared
            .liveness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .status_of(source, now, timeout)
    }

    /// (alive, ever heard) over all sources: the "RES 1/1" badge.
    pub fn liveness_summary(&self, now: MonoTime, timeout: ShowTime) -> (usize, usize) {
        self.shared
            .liveness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .summary(now, timeout)
    }

    /// Stop the thread and wait for it.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for OscListener {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Worker {
    socket: UdpSocket,
    clock: Arc<dyn Clock>,
    tx: Sender<OscInEvent>,
    stats: Arc<ListenerStats>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
}

impl Worker {
    fn run(self) {
        // One byte more than the largest datagram so oversize packets are detectable.
        let mut buf = vec![0u8; MAX_UDP_PAYLOAD + 1];
        while !self.stop.load(Ordering::Relaxed) {
            let (len, src) = match self.socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue
                }
                // Windows reports an ICMP "port unreachable" from an earlier send as a
                // receive error. It says nothing about incoming traffic.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(e) => {
                    tracing::error!(error = %e, "osc listener socket failed, stopping");
                    return;
                }
            };
            let recv = self.clock.now();
            let data = &buf[..len];
            // A bug in decoding or in the consumer path must not kill the show's input.
            if catch_unwind(AssertUnwindSafe(|| self.handle(recv, src, data))).is_err() {
                self.stats.panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("osc listener caught a panic and continues");
            }
        }
    }

    fn handle(&self, recv: MonoTime, src: SocketAddr, data: &[u8]) {
        self.stats.datagrams.fetch_add(1, Ordering::Relaxed);
        self.shared
            .liveness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .heard(src.ip(), recv);

        let messages = match decode_datagram(data) {
            Ok(messages) => messages,
            Err(error) => {
                self.stats.malformed.fetch_add(1, Ordering::Relaxed);
                match error {
                    DecodeError::TooLarge => self.stats.too_large.fetch_add(1, Ordering::Relaxed),
                    DecodeError::TooDeep => self.stats.too_deep.fetch_add(1, Ordering::Relaxed),
                    DecodeError::Malformed(_) => 0,
                };
                return;
            }
        };

        for message in messages {
            self.stats.messages.fetch_add(1, Ordering::Relaxed);
            {
                let mut learn = self
                    .shared
                    .learn
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if learn.active {
                    learn.session.record(recv, &message.address, &message.args);
                }
            }
            let event = OscInEvent {
                recv,
                address: message.address,
                args: message.args,
                src,
            };
            match self.tx.try_send(event) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                }
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
    }
}
