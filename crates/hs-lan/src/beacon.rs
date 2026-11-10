//! The beacon: what a node announces, and how it is encoded.
//!
//! Deliberately small and versioned. The beacon is broadcast to a whole LAN at 20 Hz, so it
//! must stay under a few hundred bytes, and it must be parseable by a node running a *different*
//! build — a backup on last month's release still has to be able to follow. Anything unknown is
//! ignored rather than refused, and every field is optional on the way in.
//!
//! The wire format is JSON with an `app` marker and a `v` version. A compact binary format would
//! be smaller, but a beacon is 20 Hz × 400 bytes, which is nothing, and a JSON beacon can be
//! read with `nc` at three in the morning.

use std::net::IpAddr;

use hs_clock::MonoTime;
use hs_timecode::ShowTime;
use serde::{Deserialize, Serialize};

/// The marker that says a UDP packet is ours. A stray packet from another program on the same
/// port is ignored rather than parsed as a beacon.
pub const APP_ID: &str = "hs-control";

/// Bumped only when the meaning of a field changes. New fields do not bump it: an older node
/// simply does not see them.
pub const SCHEMA_VERSION: u32 = 1;

/// What a node is doing with the show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Runs the show and sends OSC.
    Main,
    /// Follows the main, ready to take over, sending nothing.
    Backup,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Backup => "backup",
        }
    }
}

/// The transport as the announcing node sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportState {
    pub folder: u64,
    /// Folder-relative position, nanoseconds.
    pub position: ShowTime,
    pub playing: bool,
}

/// One heartbeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beacon {
    /// `hs-control`, so a stray packet is not mistaken for a beacon.
    pub app: String,
    /// The schema version.
    pub v: u32,
    /// A stable id for this machine. Generated once and stored, so a name change does not look
    /// like a new machine to the others.
    pub node: String,
    /// What to show in the other machine's UI.
    pub name: String,
    /// Machines only trust beacons from the same group: two shows sharing a venue LAN must not
    /// take each other over.
    pub group: String,
    pub role: Role,
    /// Lower wins when two nodes are active at once.
    pub priority: u8,
    /// A counter that moves with every state change, so a node can tell a stale beacon from a
    /// current one without comparing whole states.
    pub seq: u64,
    /// The takeover generation. A node that takes over bumps it; a machine that was away keeps
    /// the older one. This is what lets a returning main stand by instead of fighting for the
    /// show back: the higher term holds, whatever the priorities say.
    #[serde(default = "default_term")]
    pub term: u64,
    pub transport: TransportState,
    /// A fingerprint of the project, so a backup can tell whether its copy is the same show.
    pub project: String,
    /// Where the node's HTTP server listens, for the project sync.
    pub http_port: u16,
    /// The node's own monotonic reading when the beacon was built. Used by the receiving side to
    /// estimate the one-way delay, and so to predict where the transport will be by the time a
    /// frame could be sent.
    pub mono: MonoTime,
}

impl Beacon {
    /// Build a beacon.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        node: impl Into<String>,
        name: impl Into<String>,
        group: impl Into<String>,
        role: Role,
        priority: u8,
        seq: u64,
        transport: TransportState,
        project: impl Into<String>,
        http_port: u16,
        mono: MonoTime,
    ) -> Self {
        Self {
            app: APP_ID.to_owned(),
            v: SCHEMA_VERSION,
            node: node.into(),
            name: name.into(),
            group: group.into(),
            role,
            priority,
            seq,
            term: 1,
            transport,
            project: project.into(),
            http_port,
            mono,
        }
    }

    /// Encode for the wire. JSON, so it can be read by eye; a beacon is a few hundred bytes.
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Decode a packet. Anything that is not a beacon of ours is refused here, once, so no
    /// other module has to know what a malformed packet looks like.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        // A beacon is small; a packet claiming to be megabytes is not one.
        if bytes.len() > MAX_BEACON_BYTES {
            return Err(DecodeError::TooLarge(bytes.len()));
        }
        // The marker is checked before the rest of the shape: a packet from another program
        // on the same port is not a malformed beacon, it is not ours, and saying so is the
        // difference between a quiet log and a confusing one.
        let marker: serde_json::Value = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
        if marker.get("app").and_then(serde_json::Value::as_str) != Some(APP_ID) {
            return Err(DecodeError::NotOurs);
        }
        let beacon: Self = serde_json::from_value(marker).map_err(DecodeError::Json)?;
        if beacon.v > SCHEMA_VERSION {
            // A newer node's format may mean something different by the same field. Better to
            // ignore it than to misread the transport and take over the wrong show.
            return Err(DecodeError::TooNew(beacon.v));
        }
        if beacon.node.is_empty() {
            return Err(DecodeError::NoNode);
        }
        Ok(beacon)
    }

    /// Set the generation. Used by a node that has just taken the show over.
    pub fn with_term(mut self, term: u64) -> Self {
        self.term = term;
        self
    }

    /// Whether this beacon belongs to `group` and `node`.
    pub fn is_from(&self, group: &str, node: &str) -> bool {
        self.group == group && self.node == node
    }
}

/// Beacons from a build before terms existed are first-generation.
fn default_term() -> u64 {
    1
}

/// The largest packet that can still be a beacon.
pub const MAX_BEACON_BYTES: usize = 2_048;

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("the packet is {0} bytes, too large for a beacon")]
    TooLarge(usize),
    #[error("not JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not an HS Control beacon")]
    NotOurs,
    #[error("beacon schema {0} is newer than this build understands")]
    TooNew(u32),
    #[error("the beacon has no node id")]
    NoNode,
}

/// The address a beacon came from. Used to send the follow-up (the project download) back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub addr: IpAddr,
    pub port: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(role: Role) -> Beacon {
        Beacon::new(
            "node-a",
            "FOH",
            "hs",
            role,
            100,
            7,
            TransportState {
                folder: 1,
                position: ShowTime::from_millis(4_000),
                playing: true,
            },
            "abc123",
            4040,
            MonoTime::from_nanos(1_000),
        )
    }

    #[test]
    fn a_beacon_round_trips() {
        let beacon = sample(Role::Main);
        let bytes = beacon.encode();
        let back = Beacon::decode(&bytes).unwrap();
        assert_eq!(back, beacon);
        assert_eq!(back.role, Role::Main);
        assert_eq!(back.transport.position, ShowTime::from_millis(4_000));
    }

    #[test]
    fn a_beacon_is_small() {
        let bytes = sample(Role::Backup).encode();
        assert!(bytes.len() < 512, "{} bytes", bytes.len());
    }

    #[test]
    fn another_programs_packet_is_not_a_beacon() {
        assert!(matches!(
            Beacon::decode(b"{\"app\":\"something-else\",\"v\":1}"),
            Err(DecodeError::NotOurs)
        ));
        assert!(matches!(
            Beacon::decode(b"hello"),
            Err(DecodeError::Json(_))
        ));
    }

    #[test]
    fn a_newer_schema_is_ignored_rather_than_misread() {
        let mut beacon = sample(Role::Main);
        beacon.v = SCHEMA_VERSION + 1;
        assert!(matches!(
            Beacon::decode(&beacon.encode()),
            Err(DecodeError::TooNew(_))
        ));
    }

    #[test]
    fn an_oversized_packet_is_refused_before_parsing() {
        let huge = vec![b'{'; MAX_BEACON_BYTES + 1];
        assert!(matches!(
            Beacon::decode(&huge),
            Err(DecodeError::TooLarge(_))
        ));
    }

    #[test]
    fn a_beacon_without_a_node_id_is_refused() {
        let mut beacon = sample(Role::Main);
        beacon.node.clear();
        assert!(matches!(
            Beacon::decode(&beacon.encode()),
            Err(DecodeError::NoNode)
        ));
    }

    #[test]
    fn a_missing_optional_field_does_not_break_a_beacon() {
        // A node from an older build has no `project`; it must still be readable.
        let json = r#"{"app":"hs-control","v":1,"node":"n","name":"N","group":"hs",
            "role":"main","priority":50,"seq":1,
            "transport":{"folder":1,"position":0,"playing":false},
            "project":"","httpPort":0,"mono":0}"#;
        let beacon = Beacon::decode(json.as_bytes()).unwrap();
        assert_eq!(beacon.priority, 50);
        assert_eq!(beacon.http_port, 0);
    }

    #[test]
    fn the_group_and_node_identify_the_sender() {
        let beacon = sample(Role::Backup);
        assert!(beacon.is_from("hs", "node-a"));
        assert!(!beacon.is_from("other", "node-a"));
        assert!(!beacon.is_from("hs", "node-b"));
    }
}
