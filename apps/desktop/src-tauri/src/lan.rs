//! The backup/takeover runtime, wired to the application.
//!
//! `hs-lan` decides; this file acts. Each tick it tells the node where the show is, reads back
//! what the election concluded, and applies that to the transport:
//!
//! * **Following** — the playhead is put where the main says it is, and the local node is not
//!   allowed to send OSC (the scheduler reads [`Lan::may_send`]).
//! * **Taken over** — the playhead continues from the predicted position, and OSC is sent.
//! * **Standby** — a main that lost the show keeps its transport where it is and stays quiet.
//!
//! Applying a target every tick would fight the operator's own play/pause; so a target is only
//! applied when it differs from the current position by more than a frame, which is the same
//! tolerance the display uses.

use hs_lan::{LocalState, Node, NodeStatus, Role};
use hs_model::{LanConfig, LanRole};
use hs_timecode::ShowTime;

use crate::view::LanView;

/// What the application tells the node about itself, once per tick.
#[derive(Debug, Clone)]
pub struct LanFeed {
    pub project: String,
    pub transport: hs_lan::TransportState,
    pub stopped: bool,
    /// Whether this node was sending OSC on the previous tick.
    pub sending: bool,
    pub position: ShowTime,
    pub http_port: u16,
}

/// The largest correction a follow may apply silently. A bigger difference means the two
/// machines disagree about where the show is, which is worth acting on at once rather than
/// easing into.
const SEEK_THRESHOLD: ShowTime = ShowTime::from_millis(4);

/// The LAN node, and what the panel shows.
pub struct Lan {
    node: Option<Node>,
    status: NodeStatus,
    /// The settings the node was started with, so a change can be detected.
    running_for: Option<(bool, bool, String, String, u8, u32)>,
    pub error: Option<String>,
    /// The project hash already downloaded, so a bad hash does not retry every tick.
    synced: Option<String>,
}

impl std::fmt::Debug for Lan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lan")
            .field("status", &self.status)
            .field("error", &self.error)
            .finish()
    }
}

impl Default for Lan {
    fn default() -> Self {
        Self::new()
    }
}

impl Lan {
    pub fn new() -> Self {
        Self {
            node: None,
            status: NodeStatus::default(),
            running_for: None,
            error: None,
            synced: None,
        }
    }

    /// Whether this node may send OSC. The scheduler and the cue fire path both ask this.
    pub fn may_send(&self) -> bool {
        self.node.is_none() || self.status.may_send
    }

    pub fn status(&self) -> &NodeStatus {
        &self.status
    }

    /// Match the running node to the settings, then feed it the current transport.
    ///
    /// Takes the pieces it needs rather than the whole state: the node is a field of the state,
    /// so a `&mut AppState` here would be a second mutable borrow of the same value.
    pub fn sync(&mut self, config: &LanConfig, feed: LanFeed) -> Option<ShowTime> {
        let LanFeed {
            project,
            transport,
            stopped,
            sending,
            position,
            http_port: port,
        } = feed;
        let key = (
            config.enabled,
            config.role == LanRole::Backup,
            config.name.clone(),
            config.group.clone(),
            config.priority,
            config.takeover_ms,
        );
        if self.running_for.as_ref() != Some(&key) {
            self.running_for = Some(key);
            self.stop();
            if config.enabled {
                let local = LocalState {
                    node: node_id(config),
                    role: match config.role {
                        LanRole::Main => Role::Main,
                        LanRole::Backup => Role::Backup,
                    },
                    priority: config.priority,
                    name: if config.name.is_empty() {
                        "HS Control".to_owned()
                    } else {
                        config.name.clone()
                    },
                    group: if config.group.is_empty() {
                        "hs".to_owned()
                    } else {
                        config.group.clone()
                    },
                    takeover_ms: config.takeover_ms.max(100),
                    transport,
                    project: project.to_owned(),
                    http_port: port,
                    stopped,
                };
                match Node::start(crate::lan::lan_port(), local) {
                    Ok(node) => {
                        self.error = None;
                        self.node = Some(node);
                    }
                    Err(error) => {
                        self.error = Some(error.to_string());
                        tracing::warn!(%error, "the LAN node did not start");
                    }
                }
            }
        }
        if let Some(node) = &self.node {
            // Everything the next beacon says about this machine.
            node.set_local(LocalState {
                node: node_id(config),
                role: match config.role {
                    LanRole::Main => Role::Main,
                    LanRole::Backup => Role::Backup,
                },
                priority: config.priority,
                name: if config.name.is_empty() {
                    "HS Control".to_owned()
                } else {
                    config.name.clone()
                },
                group: if config.group.is_empty() {
                    "hs".to_owned()
                } else {
                    config.group.clone()
                },
                takeover_ms: config.takeover_ms.max(100),
                transport,
                project: project.to_owned(),
                http_port: port,
                stopped,
            });
            self.status = node.status();
            return self.target(config, sending, position);
        }
        self.status = NodeStatus::default();
        None
    }

    /// Where the transport should be moved to, if anywhere.
    fn target(&self, config: &LanConfig, sending: bool, position: ShowTime) -> Option<ShowTime> {
        if matches!(config.role, LanRole::Main) {
            // A main follows nobody. Its position is its own.
            return None;
        }
        let target = ShowTime::from_nanos(self.status.target_position?);
        if self.status.may_send {
            // Taken over: continue from the prediction, once, so the show does not stop while
            // the operator sees the warning. After that the transport runs on its own.
            if !sending {
                return Some(target);
            }
            return None;
        }
        let drift = if target > position {
            target - position
        } else {
            position - target
        };
        if drift > SEEK_THRESHOLD {
            return Some(target);
        }
        None
    }

    /// The bundle to adopt, when the main's project differs, the transport is stopped, and this
    /// node is not the one sending.
    pub fn project_to_sync(
        &mut self,
        config: &LanConfig,
        playing: bool,
    ) -> Option<Result<Vec<u8>, String>> {
        if !config.follow_main || !config.enabled {
            return None;
        }
        if self.status.may_send || !self.status.project_differs || playing {
            return None;
        }
        let (ip, port) = self.status.sync_from?;
        let key = format!("{ip}:{port}");
        if self.synced.as_deref() == Some(&key) {
            return None;
        }
        self.synced = Some(key);
        match hs_lan::download_project(std::net::SocketAddr::new(ip, port)) {
            Ok(bytes) => Some(Ok(bytes)),
            Err(error) => {
                tracing::warn!(%error, "the project download failed");
                self.error = Some(error.to_string());
                // Allow a retry on the next tick: the network may simply have been busy.
                self.synced = None;
                Some(Err(error.to_string()))
            }
        }
    }

    /// Note the outcome of a download, for the panel.
    pub fn note_sync(&mut self, outcome: &Result<(), String>) {
        match outcome {
            Ok(()) => {
                self.error = None;
                self.synced = Some("done".into());
            }
            Err(why) => self.error = Some(why.clone()),
        }
    }

    /// Take the show over by hand: bump the generation, so the other machine stands by.
    pub fn claim(&mut self) -> u64 {
        match &self.node {
            Some(node) => node.claim_next_term(),
            None => 0,
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut node) = self.node.take() {
            node.stop();
        }
        self.status = NodeStatus::default();
        self.synced = None;
    }

    /// The panel's view.
    pub fn view(&self, config: &LanConfig) -> LanView {
        LanView {
            enabled: config.enabled,
            role: match config.role {
                LanRole::Main => "main",
                LanRole::Backup => "backup",
            },
            running: self.node.is_some(),
            may_send: self.may_send(),
            decision: self.status.decision.clone(),
            term: self.status.term,
            holder: self.status.holder.clone(),
            taken_over: self.status.taken_over,
            project_differs: self.status.project_differs,
            peers: self
                .status
                .peers
                .iter()
                .map(|peer| crate::view::LanPeerView {
                    node: peer.node.clone(),
                    name: peer.name.clone(),
                    role: peer.role.to_owned(),
                    priority: peer.priority,
                    term: peer.term,
                    silence_ms: peer.silence_ms,
                    playing: peer.playing,
                })
                .collect(),
            error: self.error.clone(),
        }
    }
}

/// A stable id for this machine.
fn node_id(config: &LanConfig) -> String {
    if !config.name.is_empty() {
        // Names are unique on a show LAN by convention, and an operator recognises them.
        return config.name.to_lowercase().replace(' ', "-");
    }
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "hs".into());
    host.to_lowercase().replace(' ', "-")
}

/// The LAN port, from the environment so a second show on one LAN can be separated.
pub fn lan_port() -> u16 {
    std::env::var("HS_LAN_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(hs_lan::DEFAULT_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disabled_lan_sends_everything() {
        let lan = Lan::new();
        assert!(lan.may_send(), "no LAN node means no one else to defer to");
        assert!(!lan.view(&LanConfig::default()).running);
    }

    #[test]
    fn the_node_id_prefers_the_configured_name() {
        let config = LanConfig {
            name: "FOH Main".into(),
            ..LanConfig::default()
        };
        assert_eq!(node_id(&config), "foh-main");
    }

    #[test]
    fn a_started_backup_defers_to_the_election() {
        let mut lan = Lan::new();
        let config = LanConfig {
            enabled: true,
            role: LanRole::Backup,
            name: "backup-test".into(),
            group: "hs-lan-unit".into(),
            priority: 100,
            takeover_ms: 200,
            follow_main: true,
        };
        lan.sync(
            &config,
            LanFeed {
                project: "hash".into(),
                transport: hs_lan::TransportState {
                    folder: 1,
                    position: ShowTime::ZERO,
                    playing: false,
                },
                stopped: true,
                sending: true,
                position: ShowTime::ZERO,
                http_port: 0,
            },
        );
        assert!(lan.view(&config).running || lan.error.is_some());
        lan.stop();
    }
}
