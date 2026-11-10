//! `hs-lan`: the backup machine.
//!
//! Two machines, the same show. The main one runs it; the backup follows it exactly — same
//! folder, same position, same play state — but sends no OSC, because two machines sending the
//! same cue is worse than one. When the main goes quiet for `takeover_ms`, the backup takes
//! over from the position it predicted, so the picture does not stop.
//!
//! # The hard part
//!
//! Deciding, from beacons alone, that the other machine is gone. A missed packet is not a dead
//! machine; a Wi-Fi hiccup is not a dead machine; a switch reboot taking two seconds is not a
//! dead machine. But a dead machine must not mean a dead show. The rules here are:
//!
//! * The backup takes over after [`Supervisor`] has seen nothing for `takeover_ms`.
//! * The main, coming back, **never** grabs the show back by itself. An operator does that.
//!   Two machines both driving the same show, each thinking it is in charge, is the one
//!   failure that ruins a night; a picture that stays on the backup is a shrug.
//! * If two machines are active anyway (a split network healing), the one with the lower
//!   priority stops sending. That is the only automatic arbitration, and it only ever *removes*
//!   a sender, never adds one.
//!
//! # Structure
//!
//! [`Election`] is the whole decision, as a pure state machine over `(now, beacon)`: no sockets,
//! no threads, no clock. [`Supervisor`] wraps it with a keepalive check for the local transport.
//! The socket side lives in [`net`]; the desktop app only ever needs [`Node`].

pub mod beacon;
pub mod election;
pub mod net;
pub mod sync;

pub use beacon::{Beacon, Role, TransportState};
pub use election::{Decision, Election, Peer};
pub use net::{LanError, LocalState, Node, NodeStatus, PeerView};
pub use sync::{download_project, SyncError};

/// Crate name, used by smoke tests and diagnostics.
pub const CRATE_NAME: &str = "hs-lan";

/// The default beacon port. One per group is enough; a second group on the same LAN needs a
/// different one, which is why it is configurable.
pub const DEFAULT_PORT: u16 = 4_100;

/// How often a node announces itself. 20 Hz is fast enough for a sub-second takeover and
/// cheap enough that nobody notices it on a show LAN.
pub const BEACON_HZ: u32 = 20;

/// The interval, as a duration.
pub fn beacon_interval() -> std::time::Duration {
    std::time::Duration::from_millis(u64::from(1_000 / BEACON_HZ))
}
