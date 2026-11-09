//! Resolume simulator: a UDP OSC sink that records what it receives.
//!
//! Used as a CLI during manual testing and as a library in integration tests
//! and benchmarks. Arrival times are nanoseconds since the simulator started
//! (monotonic), so they are comparable across messages but not across processes.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rosc::{OscBundle, OscPacket, OscType};
use serde::Serialize;
use serde_json::{json, Value};

/// One OSC message as observed by the simulator.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recorded {
    /// Nanoseconds since the simulator started, taken right after `recv_from`.
    pub recv_ns: u64,
    pub addr: String,
    pub args: Vec<Value>,
}

/// Code run once on the receive thread before it starts reading. Benchmarks use it to
/// give the receiver the same scheduling priority as the sender, so the receiver's own
/// wake-up delay does not pollute the measurement.
#[derive(Clone)]
pub struct ThreadInit(pub std::sync::Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for ThreadInit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ThreadInit(..)")
    }
}

/// Simulator settings.
#[derive(Debug, Clone)]
pub struct SimConfig {
    /// Address to bind. Port 0 picks a free port (use [`Sim::local_addr`]).
    pub bind: SocketAddr,
    /// Append every received message to this file as one JSON object per line.
    pub jsonl: Option<PathBuf>,
    /// Echo every received message back to this address, imitating
    /// Resolume's "Output all OSC messages" feedback.
    pub reply_to: Option<SocketAddr>,
    /// Zero point of `recv_ns`. `None` means "when the simulator starts". Pass the engine
    /// clock's origin to compare send and arrival times directly.
    pub origin: Option<Instant>,
    /// Run on the receive thread first. `None` leaves it at normal priority.
    pub thread_init: Option<ThreadInit>,
}

impl SimConfig {
    pub fn new(bind: SocketAddr) -> Self {
        Self {
            bind,
            jsonl: None,
            reply_to: None,
            origin: None,
            thread_init: None,
        }
    }
}

/// Counters that stay valid after the simulator stops.
#[derive(Debug, Default)]
pub struct Stats {
    pub packets: AtomicU64,
    pub messages: AtomicU64,
    /// Datagrams that were not valid OSC.
    pub malformed: AtomicU64,
}

/// Running simulator. Dropping it stops the receive thread.
#[derive(Debug)]
pub struct Sim {
    local_addr: SocketAddr,
    rx: Receiver<Recorded>,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    handle: Option<JoinHandle<()>>,
}

impl Sim {
    /// Bind the socket and start the receive thread.
    pub fn start(config: SimConfig) -> io::Result<Self> {
        let socket = UdpSocket::bind(config.bind)?;
        socket.set_read_timeout(Some(Duration::from_millis(20)))?;
        let local_addr = socket.local_addr()?;
        let mut writer = match &config.jsonl {
            Some(path) => Some(BufWriter::new(File::create(path)?)),
            None => None,
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let reply_to = config.reply_to;
        let origin = config.origin.unwrap_or_else(Instant::now);
        let thread_init = config.thread_init.clone();
        let thread_stop = Arc::clone(&stop);
        let thread_stats = Arc::clone(&stats);

        let handle = thread::Builder::new()
            .name("resolume-sim".into())
            .spawn(move || {
                if let Some(init) = &thread_init {
                    (init.0)();
                }
                let mut buf = vec![0u8; 65_536];
                while !thread_stop.load(Ordering::Relaxed) {
                    let len = match socket.recv_from(&mut buf) {
                        Ok((len, _)) => len,
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue
                        }
                        // Windows reports ICMP port-unreachable from our own echo as a recv error.
                        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                        Err(_) => break,
                    };
                    let recv_ns = u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
                    thread_stats.packets.fetch_add(1, Ordering::Relaxed);
                    let Ok((_, packet)) = rosc::decoder::decode_udp(&buf[..len]) else {
                        thread_stats.malformed.fetch_add(1, Ordering::Relaxed);
                        continue;
                    };
                    if let Some(target) = reply_to {
                        // Best effort: feedback loss must never stop the simulator.
                        let _ = socket.send_to(&buf[..len], target);
                    }
                    let mut messages = Vec::new();
                    flatten(&packet, &mut messages);
                    for (addr, args) in messages {
                        thread_stats.messages.fetch_add(1, Ordering::Relaxed);
                        let rec = Recorded {
                            recv_ns,
                            addr,
                            args: args.iter().map(arg_to_json).collect(),
                        };
                        if let Some(w) = writer.as_mut() {
                            if let Ok(line) = serde_json::to_string(&rec) {
                                let _ = writeln!(w, "{line}");
                                let _ = w.flush();
                            }
                        }
                        if tx.send(rec).is_err() {
                            return;
                        }
                    }
                }
            })?;

        Ok(Self {
            local_addr,
            rx,
            stop,
            stats,
            handle: Some(handle),
        })
    }

    /// Address the simulator is listening on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn stats(&self) -> Arc<Stats> {
        Arc::clone(&self.stats)
    }

    /// Wait for the next message.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Recorded> {
        self.rx.recv_timeout(timeout).ok()
    }

    /// Collect exactly `count` messages or fewer if `timeout` elapses first.
    pub fn collect(&self, count: usize, timeout: Duration) -> Vec<Recorded> {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.recv_timeout(left) {
                Some(rec) => out.push(rec),
                None => break,
            }
        }
        out
    }

    /// Stop the receive thread and wait for it.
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

impl Drop for Sim {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn flatten(packet: &OscPacket, out: &mut Vec<(String, Vec<OscType>)>) {
    match packet {
        OscPacket::Message(m) => out.push((m.addr.clone(), m.args.clone())),
        OscPacket::Bundle(OscBundle { content, .. }) => {
            for p in content {
                flatten(p, out);
            }
        }
    }
}

/// Convert an OSC argument to JSON. Non-finite floats become strings.
pub fn arg_to_json(arg: &OscType) -> Value {
    match arg {
        OscType::Int(v) => json!(v),
        OscType::Long(v) => json!(v),
        OscType::Float(v) => float_json(f64::from(*v)),
        OscType::Double(v) => float_json(*v),
        OscType::String(v) => json!(v),
        OscType::Bool(v) => json!(v),
        OscType::Blob(v) => json!({ "blob_len": v.len() }),
        OscType::Nil => Value::Null,
        other => json!(format!("{other:?}")),
    }
}

fn float_json(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        json!(v.to_string())
    }
}
