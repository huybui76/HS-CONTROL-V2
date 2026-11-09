//! Outgoing OSC: a pool of UDP destinations.
//!
//! Each output owns a *connected*, *non-blocking* UDP socket. Sending never waits: if the
//! kernel buffer is full the packet is dropped and counted, because a late cue is worse than
//! a missing one and the engine thread must never stall on the network.
//!
//! Host names are resolved when the pool is configured, never while sending. Call
//! [`OscOutputPool::configure`] from a UI/command thread, not from the engine thread.

use std::fmt;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use rosc::OscTime;
use serde::{Deserialize, Serialize};

use crate::codec::{encode_bundle, encode_message, Message};
use crate::error::OscError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutputId(String);

impl OutputId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for OutputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One OSC destination as saved in the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputConfig {
    pub id: OutputId,
    pub name: String,
    /// IP address or host name.
    pub host: String,
    pub port: u16,
    pub enabled: bool,
}

impl OutputConfig {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        host: impl Into<String>,
        port: u16,
    ) -> Self {
        Self {
            id: OutputId::new(id),
            name: name.into(),
            host: host.into(),
            port,
            enabled: true,
        }
    }
}

/// Which outputs a cue goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Every enabled output.
    All,
    /// Only these outputs (those that are enabled).
    Only(Vec<OutputId>),
}

/// What happened to one send call across all targeted outputs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SendReport {
    /// Handed to the kernel.
    pub sent: usize,
    /// Socket error, or the output could not be opened.
    pub failed: usize,
    /// Kernel buffer full; the packet was dropped.
    pub dropped: usize,
    /// Targeted but disabled.
    pub disabled: usize,
    /// Ids in the target that are not configured.
    pub unknown: Vec<OutputId>,
}

impl SendReport {
    /// True when every targeted output got the packet and nothing was unknown.
    pub fn all_ok(&self) -> bool {
        self.failed == 0 && self.dropped == 0 && self.unknown.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum OutputState {
    Ready,
    Disabled,
    /// Could not resolve the host or open the socket.
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutputStatus {
    pub id: OutputId,
    pub name: String,
    pub state: OutputState,
    pub addr: Option<SocketAddr>,
    pub sent: u64,
    pub bytes: u64,
    pub errors: u64,
    pub would_block: u64,
    pub last_error: Option<String>,
}

#[derive(Debug)]
struct Link {
    socket: UdpSocket,
    addr: SocketAddr,
}

#[derive(Debug, Default)]
struct Counters {
    sent: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
    would_block: AtomicU64,
}

#[derive(Debug)]
struct Output {
    config: OutputConfig,
    link: Result<Link, String>,
    counters: Counters,
    last_error: Mutex<Option<String>>,
}

enum Outcome {
    Sent,
    Dropped,
    Failed,
}

impl Output {
    fn open(config: OutputConfig) -> Self {
        let link = open_link(&config);
        Self {
            config,
            link,
            counters: Counters::default(),
            last_error: Mutex::new(None),
        }
    }

    fn remember(&self, message: String) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(message);
    }

    fn send(&self, bytes: &[u8]) -> Outcome {
        let link = match &self.link {
            Ok(link) => link,
            Err(reason) => {
                self.counters.errors.fetch_add(1, Ordering::Relaxed);
                self.remember(reason.clone());
                return Outcome::Failed;
            }
        };
        match link.socket.send(bytes) {
            Ok(n) => {
                self.counters.sent.fetch_add(1, Ordering::Relaxed);
                self.counters.bytes.fetch_add(n as u64, Ordering::Relaxed);
                Outcome::Sent
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.counters.would_block.fetch_add(1, Ordering::Relaxed);
                Outcome::Dropped
            }
            Err(e) => {
                // "Connection refused" just means nothing is listening yet (ICMP from the
                // previous packet). It is normal while Resolume is starting up.
                self.counters.errors.fetch_add(1, Ordering::Relaxed);
                self.remember(e.to_string());
                Outcome::Failed
            }
        }
    }

    fn status(&self) -> OutputStatus {
        let (state, addr) = match (&self.link, self.config.enabled) {
            (Err(reason), _) => (OutputState::Unavailable(reason.clone()), None),
            (Ok(link), true) => (OutputState::Ready, Some(link.addr)),
            (Ok(link), false) => (OutputState::Disabled, Some(link.addr)),
        };
        OutputStatus {
            id: self.config.id.clone(),
            name: self.config.name.clone(),
            state,
            addr,
            sent: self.counters.sent.load(Ordering::Relaxed),
            bytes: self.counters.bytes.load(Ordering::Relaxed),
            errors: self.counters.errors.load(Ordering::Relaxed),
            would_block: self.counters.would_block.load(Ordering::Relaxed),
            last_error: self
                .last_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }
}

fn open_link(config: &OutputConfig) -> Result<Link, String> {
    if config.port == 0 {
        return Err("port 0 is not a valid destination".into());
    }
    let host = config.host.trim();
    if host.is_empty() {
        return Err("host is empty".into());
    }
    let mut addrs: Vec<SocketAddr> = (host, config.port)
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve {host}: {e}"))?
        .collect();
    // Prefer IPv4: Resolume listens on IPv4 and "localhost" often resolves to ::1 first.
    addrs.sort_by_key(SocketAddr::is_ipv6);
    let addr = *addrs
        .first()
        .ok_or_else(|| format!("{host} has no address"))?;
    let local: SocketAddr = if addr.is_ipv4() {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    let socket = UdpSocket::bind(local).map_err(|e| format!("cannot open a socket: {e}"))?;
    socket
        .connect(addr)
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
    socket
        .set_nonblocking(true)
        .map_err(|e| format!("cannot set non-blocking: {e}"))?;
    Ok(Link { socket, addr })
}

/// A set of OSC destinations. Cheap to share: all methods take `&self`.
#[derive(Debug, Default)]
pub struct OscOutputPool {
    outputs: RwLock<Vec<Arc<Output>>>,
}

impl OscOutputPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the whole set of outputs. Counters restart. If two configs share an id
    /// nothing changes and an error is returned.
    ///
    /// Resolves host names, so it can block for a moment: do not call from the engine thread.
    pub fn configure(&self, configs: Vec<OutputConfig>) -> Result<(), OscError> {
        for (i, c) in configs.iter().enumerate() {
            if configs[..i].iter().any(|other| other.id == c.id) {
                return Err(OscError::DuplicateOutput(c.id.to_string()));
            }
        }
        let opened: Vec<_> = configs
            .into_iter()
            .map(|c| Arc::new(Output::open(c)))
            .collect();
        *self.outputs.write().unwrap_or_else(PoisonError::into_inner) = opened;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<Arc<Output>>> {
        self.outputs.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Send raw bytes to the targeted outputs. Never blocks, never panics.
    pub fn send_bytes(&self, target: &Target, bytes: &[u8]) -> SendReport {
        let outputs = self.read();
        let mut report = SendReport::default();
        for output in outputs.iter() {
            let wanted = match target {
                Target::All => true,
                Target::Only(ids) => ids.contains(&output.config.id),
            };
            if !wanted {
                continue;
            }
            if !output.config.enabled {
                // "All" quietly skips disabled outputs; an explicit id is worth reporting.
                if matches!(target, Target::Only(_)) {
                    report.disabled += 1;
                }
                continue;
            }
            match output.send(bytes) {
                Outcome::Sent => report.sent += 1,
                Outcome::Dropped => report.dropped += 1,
                Outcome::Failed => report.failed += 1,
            }
        }
        if let Target::Only(ids) = target {
            for id in ids {
                if !outputs.iter().any(|o| &o.config.id == id) && !report.unknown.contains(id) {
                    report.unknown.push(id.clone());
                }
            }
        }
        report
    }

    pub fn send_message(&self, target: &Target, message: &Message) -> Result<SendReport, OscError> {
        Ok(self.send_bytes(target, &encode_message(message)?))
    }

    pub fn send_bundle(
        &self,
        target: &Target,
        messages: &[Message],
        timetag: Option<OscTime>,
    ) -> Result<SendReport, OscError> {
        Ok(self.send_bytes(target, &encode_bundle(messages, timetag)?))
    }

    pub fn status(&self) -> Vec<OutputStatus> {
        self.read().iter().map(|o| o.status()).collect()
    }
}
