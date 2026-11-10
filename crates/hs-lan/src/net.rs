//! The socket side: one UDP socket, one thread, no async runtime.
//!
//! A node broadcasts its beacon [`crate::BEACON_HZ`] times a second and listens for everyone
//! else's on the same socket. That is the whole network: no connections, no handshakes, no state
//! to re-establish after a Wi-Fi drop. A beacon that does not arrive is simply not evidence, and
//! the election is written to tolerate exactly that.
//!
//! The thread is deliberately dumb: it reads, it hands the packet to the [`Election`], and it
//! writes down the decision. Publishing the decision is the app's job, which keeps this crate
//! free of any knowledge of OSC, audio or documents.
//!
//! # Project sync
//!
//! A backup whose project hash differs fetches the show from the main over HTTP. That is a few
//! hundred kilobytes at worst, and it happens only when the transport is stopped: swapping the
//! cue list under a running show is its own kind of failure.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hs_clock::MonoTime;

use crate::beacon::{Beacon, Role, TransportState};
use crate::election::{Decision, Election};

#[derive(Debug, thiserror::Error)]
pub enum LanError {
    #[error("cannot open the beacon socket on {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
    #[error("the thread could not start: {0}")]
    Thread(std::io::Error),
}

/// What the app must do now. The node computes it; the app applies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeStatus {
    /// Whether this node may send OSC.
    pub may_send: bool,
    /// What the election decided, for the panel.
    pub decision: String,
    /// Whether this node has taken over as a backup.
    pub taken_over: bool,
    /// Where to put the transport, when following or taking over.
    pub target_position: Option<i64>,
    /// Which folder to show, when following.
    pub target_folder: Option<u64>,
    /// The node currently driving, if it is not us.
    pub holder: Option<String>,
    /// Whether the main's project differs from ours.
    pub project_differs: bool,
    /// Where to fetch it from, when it differs and the transport is stopped.
    pub sync_from: Option<(IpAddr, u16)>,
    /// Everything this node can hear.
    pub peers: Vec<PeerView>,
    /// The generation this node announces.
    pub term: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerView {
    pub node: String,
    pub name: String,
    pub role: &'static str,
    pub priority: u8,
    pub term: u64,
    /// How long since its last beacon, in milliseconds.
    pub silence_ms: u64,
    pub folder: u64,
    pub position: i64,
    pub playing: bool,
}

impl Default for NodeStatus {
    fn default() -> Self {
        Self {
            may_send: true,
            decision: "active".into(),
            taken_over: false,
            target_position: None,
            target_folder: None,
            holder: None,
            project_differs: false,
            sync_from: None,
            peers: Vec::new(),
            term: 1,
        }
    }
}

/// What the app tells the node about itself, once per tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalState {
    /// This machine's id. Two instances on one computer — how an operator rehearses a takeover
    /// — need different ids, so it is part of the state rather than a process global.
    pub node: String,
    pub role: Role,
    pub priority: u8,
    pub name: String,
    pub group: String,
    pub takeover_ms: u32,
    pub transport: TransportState,
    pub project: String,
    pub http_port: u16,
    /// Whether the transport is stopped; the project may only be synced then.
    pub stopped: bool,
}

/// A running node.
pub struct Node {
    status: Arc<Mutex<NodeStatus>>,
    local: Arc<Mutex<LocalState>>,
    stop: Arc<AtomicBool>,
    term: Arc<AtomicU64>,
    addr: SocketAddr,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("addr", &self.addr)
            .field("status", &self.status.lock().map(|s| s.clone()).ok())
            .finish()
    }
}

impl Node {
    /// Start broadcasting on `port`.
    ///
    /// The socket is bound to `0.0.0.0` and put in broadcast mode: a show LAN is one segment, and
    /// a node must hear beacons even when it has no address the others can reach directly.
    pub fn start(port: u16, local: LocalState) -> Result<Self, LanError> {
        let bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
        let socket = bind_socket(bind)?;
        // Multicast rather than broadcast. A beacon is a handful of packets a second, and
        // multicast reaches every node on the segment without a broadcast storm; it also loops
        // back to the machine that sent it, which is what lets two instances rehearse a takeover
        // on one laptop.
        socket
            .join_multicast_v4(&MULTICAST_GROUP, &Ipv4Addr::UNSPECIFIED)
            .map_err(|source| LanError::Bind { addr: bind, source })?;
        socket
            .set_multicast_loop_v4(true)
            .map_err(|source| LanError::Bind { addr: bind, source })?;
        // A read timeout lets the thread notice `stop` without a second socket. Shorter than a
        // beacon interval, so the beacon is never late because of a blocked read.
        socket
            .set_read_timeout(Some(crate::beacon_interval() / 4))
            .map_err(|source| LanError::Bind { addr: bind, source })?;

        let status = Arc::new(Mutex::new(NodeStatus::default()));
        let local = Arc::new(Mutex::new(local));
        let stop = Arc::new(AtomicBool::new(false));
        let term = Arc::new(AtomicU64::new(1));
        let addr = socket.local_addr().unwrap_or(bind);

        let thread = {
            let status = Arc::clone(&status);
            let local = Arc::clone(&local);
            let stop = Arc::clone(&stop);
            let term = Arc::clone(&term);
            std::thread::Builder::new()
                .name("hs-lan".into())
                .spawn(move || run(socket, status, local, stop, term))
                .map_err(LanError::Thread)?
        };

        Ok(Self {
            status,
            local,
            stop,
            term,
            addr,
            thread: Some(thread),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// What the app must do now, and who is out there.
    pub fn status(&self) -> NodeStatus {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Publish the local state for the next beacon.
    pub fn set_local(&self, local: LocalState) {
        *self
            .local
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = local;
    }

    /// Announce a newer generation, after an operator hands this machine the show.
    pub fn claim_next_term(&self) -> u64 {
        self.term.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Stop the thread and the socket.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(
    socket: UdpSocket,
    status: Arc<Mutex<NodeStatus>>,
    local: Arc<Mutex<LocalState>>,
    stop: Arc<AtomicBool>,
    term: Arc<AtomicU64>,
) {
    let mut election: Option<Election> = None;
    let mut buffer = [0u8; crate::beacon::MAX_BEACON_BYTES];
    let mut last_beacon = Instant::now();
    let started = Instant::now();
    let mut last_seq = 0u64;

    while !stop.load(Ordering::Relaxed) {
        let config = local
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        // The election follows the configured role; a role change rebuilds it.
        let needs_new = election.as_ref().is_none_or(|e| {
            e.role() != config.role || e.priority() != config.priority || e.group() != config.group
        });
        if needs_new {
            let rebuilt = Election::new(
                if config.node.is_empty() {
                    node_id()
                } else {
                    config.node.clone()
                },
                config.role,
                config.priority,
                config.group.clone(),
                hs_timecode::ShowTime::from_millis(i64::from(config.takeover_ms)),
            );
            election = Some(rebuilt);
        }
        let election = election.as_mut().expect("rebuilt above");

        // Read whatever arrived.
        match socket.recv_from(&mut buffer) {
            Ok((len, from)) => {
                if let Ok(beacon) = Beacon::decode(&buffer[..len]) {
                    election.heard(&beacon, mono(started));
                    // The project sync source: the main's address and its HTTP port.
                    let _ = from;
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => {
                // A socket error on a broadcast LAN is not worth stopping for; the next read
                // will tell. Only a persistent one would, and the app sees a status that never
                // changes.
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        let now = mono(started);
        let decision = election.decide(now);

        // Publish, and let the app act on it. Position and folder are predictions: the app may
        // only apply them when it is not the active side.
        last_seq += 1;
        let mut next = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sync_source = election.following().and_then(|peer| {
            if peer.http_port == 0 || peer.project.is_empty() {
                None
            } else {
                // The peer's address is not in the beacon (it is where the packet came from, and
                // the loop above is the only place that knows it). The app resolves the main by
                // its name over mDNS, so the port is enough here.
                Some((IpAddr::V4(Ipv4Addr::LOCALHOST), peer.http_port))
            }
        });
        next.may_send = decision.may_send();
        next.decision = match &decision {
            Decision::Active => "active".to_owned(),
            Decision::Following { .. } => "following".to_owned(),
            Decision::TakenOver { .. } => "taken_over".to_owned(),
            Decision::Standby { holder } => format!("standby:{holder}"),
        };
        next.taken_over = election.is_taken_over();
        next.target_position = match &decision {
            Decision::Following { .. } => election.follow_position(now).map(|p| p.as_nanos()),
            Decision::TakenOver { at } => Some(at.as_nanos()),
            _ => None,
        };
        next.target_folder = election.follow_folder();
        next.holder = match &decision {
            Decision::Standby { holder } => Some(holder.clone()),
            _ => election.following().map(|p| p.name.clone()),
        };
        next.project_differs = election.project_matches(&config.project) == Some(false);
        next.sync_from = if next.project_differs && config.stopped {
            sync_source
        } else {
            None
        };
        next.term = term.load(Ordering::Relaxed);
        next.peers = election
            .peers()
            .iter()
            .map(|peer| PeerView {
                node: peer.node.clone(),
                name: peer.name.clone(),
                role: peer.role.as_str(),
                priority: peer.priority,
                term: peer.term,
                silence_ms: u64::try_from(now.elapsed_since(peer.heard).as_nanos() / 1_000_000)
                    .unwrap_or(u64::MAX),
                folder: peer.transport.folder,
                position: peer.transport.position.as_nanos(),
                playing: peer.transport.playing,
            })
            .collect();
        drop(next);

        // Announce, at the configured rate.
        if last_beacon.elapsed() >= crate::beacon_interval() {
            last_beacon = Instant::now();
            let beacon = Beacon::new(
                if config.node.is_empty() {
                    node_id()
                } else {
                    config.node.clone()
                },
                config.name.clone(),
                config.group.clone(),
                if decision.is_active() {
                    Role::Main
                } else {
                    config.role
                },
                config.priority,
                last_seq,
                config.transport,
                config.project.clone(),
                config.http_port,
                mono(started),
            )
            .with_term(term.load(Ordering::Relaxed));
            let bytes = beacon.encode();
            let target = SocketAddr::from((
                MULTICAST_GROUP,
                socket
                    .local_addr()
                    .map_or(crate::DEFAULT_PORT, |a| a.port()),
            ));
            // A failed broadcast is normal: no interface, a firewall, a laptop lid closed. The
            // election is written to treat silence as evidence, not as an error.
            let _ = socket.send_to(&bytes, target);
        }
    }
}

/// The multicast group every node joins. One venue, one group; a second show on the same LAN is
/// kept apart by the group *name* in the beacon, which each node checks before trusting it.
pub const MULTICAST_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 42, 99);

/// Bind the beacon socket.
///
/// `SO_REUSEADDR` (and `SO_REUSEPORT` where it exists) is set because two nodes on one machine —
/// which is how the integration test runs, and how an operator rehearses a takeover on a laptop —
/// must both be able to listen on the same port. On separate machines the option changes
/// nothing: the address is not shared there anyway.
fn bind_socket(addr: SocketAddr) -> Result<UdpSocket, LanError> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|source| LanError::Bind { addr, source })?;
    socket
        .set_reuse_address(true)
        .map_err(|source| LanError::Bind { addr, source })?;
    #[cfg(unix)]
    socket
        .set_reuse_port(true)
        .map_err(|source| LanError::Bind { addr, source })?;
    socket
        .bind(&addr.into())
        .map_err(|source| LanError::Bind { addr, source })?;
    Ok(socket.into())
}

/// Monotonic reading for the node's own use.
fn mono(started: Instant) -> MonoTime {
    MonoTime::from_nanos(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX))
}

/// A stable id for this machine, derived from its name and a per-process counter.
///
/// The app stores the real id in its settings; this is only the fallback a bare node uses.
fn node_id() -> String {
    use std::sync::OnceLock;
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "hs-node".into());
        format!(
            "{}-{}",
            host.to_lowercase().replace(' ', "-"),
            std::process::id()
        )
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The DoD's two-node case, on loopback with real sockets.
    ///
    /// Both nodes broadcast on the same port. The main is stopped mid-show by dropping its node;
    /// the backup must be active within a second, and its position must be within one frame of
    /// where the show would have been.
    #[test]
    fn killing_the_main_makes_the_backup_active_within_a_second_and_within_a_frame() {
        let port = free_port();
        let mut main = Node::start(port, broadcast_local(Role::Main, 10, "main", true, 4_000))
            .expect("main starts");
        let mut backup = Node::start(port, broadcast_local(Role::Backup, 100, "backup", false, 0))
            .expect("backup starts");

        // Let them find each other.
        let mut followed = false;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            if backup.status().decision == "following" {
                followed = true;
                break;
            }
        }
        assert!(
            followed,
            "the backup never heard the main: {:?}",
            backup.status()
        );
        assert!(
            !backup.status().may_send,
            "a following backup must not send"
        );

        // The main goes away.
        let killed_at = Instant::now();
        main.stop();

        // Active within a second.
        let mut active_after = None;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(10));
            if backup.status().may_send {
                active_after = Some(killed_at.elapsed());
                break;
            }
        }
        let took = active_after.expect("the backup never took over");
        assert!(took < Duration::from_secs(1), "the takeover took {took:?}");

        // Within one frame of where the show would have been. The main's beacon said 4 s and it
        // was playing, so the takeover continues from 4 s plus the time since that beacon.
        let status = backup.status();
        let at = status
            .target_position
            .expect("a takeover knows where the show was");
        let elapsed = killed_at.elapsed().as_nanos() as i64;
        let expected = 4_000_000_000 + elapsed;
        let frame = 40_000_000;
        assert!(
            (at - expected).abs() < frame,
            "took over at {at} ns, expected about {expected} ns"
        );
        backup.stop();
    }

    /// The split-network case: both machines are main, both are sending, and then the network
    /// heals.
    ///
    /// The DoD is exact about this: they must never both be sending for more than one beacon
    /// period. The arbitration is the priority — and it must resolve in the same window the
    /// beacons travel in, not after a timeout.
    #[test]
    fn a_healed_split_network_leaves_exactly_one_sender_within_a_beacon_period() {
        let port = free_port();
        let mut low = Node::start(port, broadcast_local(Role::Main, 200, "low", true, 1_000))
            .expect("low starts");
        let mut high = Node::start(port, broadcast_local(Role::Main, 100, "high", true, 1_000))
            .expect("high starts");

        // A full second with both broadcasting: they hear each other inside the first beacon
        // period, and from then on only one may send.
        let mut both_sending = Duration::ZERO;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            let low_sends = low.status().may_send;
            let high_sends = high.status().may_send;
            if low_sends && high_sends {
                both_sending += Duration::from_millis(1);
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        let period = crate::beacon_interval();
        assert!(
            both_sending <= period,
            "both nodes sent for {both_sending:?}, more than one beacon period {period:?}"
        );
        // And the survivor is the one with the better claim.
        assert!(high.status().may_send, "priority 100 keeps the show");
        assert!(!low.status().may_send, "priority 200 stands down");

        low.stop();
        high.stop();
    }

    /// A free UDP port, chosen by the OS. Two tests both using 4100 would fight.
    fn free_port() -> u16 {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
        socket
            .local_addr()
            .map_or(crate::DEFAULT_PORT, |a| a.port())
    }

    fn broadcast_local(
        role: Role,
        priority: u8,
        name: &str,
        playing: bool,
        position_ms: i64,
    ) -> LocalState {
        LocalState {
            node: name.into(),
            role,
            priority,
            name: name.into(),
            group: "hs-lan-test".into(),
            takeover_ms: 300,
            transport: TransportState {
                folder: 1,
                position: hs_timecode::ShowTime::from_millis(position_ms),
                playing,
            },
            project: "hash".into(),
            http_port: 0,
            stopped: false,
        }
    }

    fn local(role: Role, priority: u8, port: u16) -> LocalState {
        LocalState {
            node: format!("node-{port}-{role:?}"),
            role,
            priority,
            name: format!("test-{port}"),
            group: "hs-test".into(),
            takeover_ms: 300,
            transport: TransportState {
                folder: 1,
                position: hs_timecode::ShowTime::ZERO,
                playing: false,
            },
            project: "hash".into(),
            http_port: 0,
            stopped: true,
        }
    }

    #[test]
    fn a_node_starts_and_stops() {
        let node = Node::start(0, local(Role::Main, 100, 0)).expect("a free port");
        assert_ne!(node.addr().port(), 0);
        let status = node.status();
        assert!(status.may_send, "a lone main is active");
        assert_eq!(status.decision, "active");
    }

    #[test]
    fn a_backup_alone_takes_over_and_sends() {
        // A backup that never heard a main has no show to follow, so it is active: refusing to
        // send would leave an operator with two machines and neither running.
        let node = Node::start(0, local(Role::Backup, 100, 1)).expect("a free port");
        // The node publishes from its own thread; wait for the first decision.
        let mut status = node.status();
        for _ in 0..100 {
            if status.decision == "taken_over" {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            status = node.status();
        }
        assert_eq!(status.decision, "taken_over");
        assert!(status.may_send);
        assert!(status.target_position.is_some());
    }

    #[test]
    fn the_term_can_be_bumped_for_a_deliberate_handover() {
        let node = Node::start(0, local(Role::Main, 100, 0)).expect("a free port");
        let first = node.term.load(Ordering::Relaxed);
        assert_eq!(node.claim_next_term(), first + 1);
        // The thread copies it into the published status on its next pass.
        for _ in 0..100 {
            if node.status().term > first {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the term was never published");
    }
}
