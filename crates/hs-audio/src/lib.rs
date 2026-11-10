//! Audio for HS Control: decode files, resample them, mix them and play them.
//!
//! Design constraints that shaped this crate:
//!
//! * **The audio callback never allocates, never locks, never logs.** It reads an immutable
//!   plan through `ArcSwap`-style swapping of an `Arc` and plain atomics.
//! * **Seek is by sample index**, not by time, so a position can be reproduced exactly and
//!   clicking from a cue source lands on the same sample every run.
//! * **The audio device is the clock while music plays.** The device's own clock drifts from
//!   `Instant` by tens of ppm; over a 30-minute set that is tens of milliseconds, which would
//!   pull the video timeline away from the music. The engine asks this crate for the played
//!   sample count and derives show time from it.
//! * A device that disappears never stops the show: playback falls back to silence and the
//!   engine switches its clock source, reporting the problem once.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod capture;
pub mod decode;
pub mod error;
pub mod library;
pub mod mix;
pub mod output;
pub mod peaks;
pub mod resample;
pub mod session;

pub use capture::{AudioInput, Capture};
pub use decode::{decode, DecodedAudio, Source};
pub use error::AudioError;
pub use mix::{frame_of, mix, time_of, Clip, Plan};
pub use output::{devices, AudioOutput, DeviceInfo, OutputEvent};
