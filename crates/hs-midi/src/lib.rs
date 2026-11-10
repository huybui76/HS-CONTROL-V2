//! MIDI for HS Control.
//!
//! * [`message`]: byte-level parsing of notes, control changes and program changes.
//! * [`ports`]: listing and opening ports, with hot-plug.
//! * [`input`]: a running listener feeding parsed messages to a bounded channel.
//! * [`learn`]: assigning a key to a cue or a transport command.
//! * [`record`]: building cues from what a controller sends, with Resolume's OSC feedback.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod error;
pub mod input;
pub mod learn;
pub mod message;
pub mod ports;
pub mod record;

pub use error::MidiError;
pub use input::{InputEvent, MidiEvent, MidiListener};
pub use learn::{matches, LearnOutcome, LearnTarget, Learner};
pub use message::{encode, parse, Message};
pub use ports::{MidiPorts, MidiSender, PortDelta, PortInfo, PortList};
pub use record::{dedupe, describe, RecordReport, RecordedCue, RecordedMode, Recorder};
