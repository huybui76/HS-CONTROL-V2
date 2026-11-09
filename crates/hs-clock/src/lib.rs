//! Monotonic clocks and the show transport.
//!
//! * [`Clock`] / [`InternalClock`] / [`FakeClock`]: where "now" comes from.
//! * [`Transport`]: Stopped / Playing / Paused with seek, jump and nudge, driven by an
//!   anchor so the position never drifts.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod clock;
mod transport;

pub use clock::{Clock, FakeClock, InternalClock, MonoTime};
pub use transport::{
    Anchor, Cause, Command, FolderId, PlayState, Transport, TransportError, TransportEvent,
    TransportSnapshot, RATE,
};
