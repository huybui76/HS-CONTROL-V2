//! SMPTE linear timecode for HS Control.
//!
//! * [`frame`]: the 80-bit word, verified field by field against the reference
//!   implementation.
//! * [`biphase`]: turning bits into audio and audio back into bits.
//! * [`decoder`]: a streaming decoder that never reports a frame it is not sure of.
//! * [`clock`]: jam-sync, freewheel and "no signal", as the show needs.
//! * [`input`]: a cpal input stream feeding the decoder.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod biphase;
pub mod clock;
pub mod decoder;
pub mod error;
pub mod frame;
pub mod input;

pub use biphase::{
    bits_from_transitions, encode_frame, transitions, BitOptions, Edge, EncodeOptions,
};
pub use clock::{ClockConfig, LtcClock, LtcState};
pub use decoder::{Decoded, Decoder};
pub use error::LtcError;
pub use frame::{Frame, FRAME_BITS, SYNC_WORD};
pub use input::{InputConfig, InputEvent, LtcInput};
