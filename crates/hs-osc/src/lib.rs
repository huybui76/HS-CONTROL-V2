//! OSC for HS Control.
//!
//! * [`codec`]: hardened encode/decode of datagrams.
//! * [`OscOutputPool`]: non-blocking sends to several destinations.
//! * [`OscListener`]: receive thread with learn mode and liveness.
//! * [`commands`]: the app's own `/hs/*` remote control messages.
//! * [`resolume`]: Resolume address builders, flagged verified/unverified.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod address;
pub mod arg;
pub mod codec;
pub mod commands;
pub mod error;
pub mod learn;
pub mod listener;
pub mod liveness;
pub mod output;
pub mod resolume;

pub use address::{validate_address, AddressError};
pub use arg::Arg;
pub use codec::{
    decode_datagram, encode_bundle, encode_message, DecodeError, Message, MAX_BUNDLE_DEPTH,
    MAX_MESSAGES_PER_PACKET, MAX_UDP_PAYLOAD,
};
pub use commands::{parse_command, RemoteCommand};
pub use error::OscError;
pub use learn::{curve_from_values, CurvePoint, LearnSession, LearnedAddress};
pub use listener::{ListenerConfig, ListenerStats, OscInEvent, OscListener, DEFAULT_PORT};
pub use liveness::{Liveness, LivenessTracker};
pub use output::{
    OscOutputPool, OutputConfig, OutputId, OutputState, OutputStatus, SendReport, Target,
};
