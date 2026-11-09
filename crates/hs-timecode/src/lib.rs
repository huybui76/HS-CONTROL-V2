//! Frame rates, [`ShowTime`] and SMPTE [`Timecode`] math.
//!
//! * [`ShowTime`]: signed nanoseconds, the only timebase the rest of the app uses.
//! * [`Fps`]: 23.976 / 24 / 25 / 29.97 NDF / 29.97 DF / 30 as exact rationals.
//! * [`Timecode`]: validated `HH:MM:SS:FF` labels, parse/format, drop-frame aware.
//!
//! Frames are the projection of time onto a rate: `frame = floor(time * fps)` and
//! `start(frame) = ceil(frame / fps)`. Rounding the start up makes
//! `time_to_frame(frame_to_time(n)) == n` hold for every frame at every rate.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod drop_frame;
mod error;
mod fps;
mod show_time;
mod timecode;

pub use error::TimecodeError;
pub use fps::{Fps, ParseFpsError};
pub use show_time::ShowTime;
pub use timecode::Timecode;
