//! `hs-selftest`: the checks an operator runs before doors.
//!
//! A show computer is a chain of small, invisible dependencies: the audio device, the LTC feed,
//! the MIDI controller, the network path to Resolume, the ports the machine needs to bind. Any
//! one of them can be quietly wrong — the wrong audio output, a timecode cable that fell out, a
//! VPN that took the Venue VLAN away — and none of it shows until the show starts.
//!
//! This crate runs each of those checks on demand and reports what it found in a form that can
//! be read on a phone (HTML) or kept with the show file (JSON).
//!
//! # What a check may assume
//!
//! Nothing. A machine with no audio interface must still produce a report, with that check
//! marked as skipped rather than failed, because a report that refuses to run is not useful at
//! 17:55 on a show day.

pub mod checks;
pub mod report;

pub use checks::{Check, CheckKind, Status, Suite};
pub use report::{Report, ReportFormat};

/// Crate name, used by smoke tests and diagnostics.
pub const CRATE_NAME: &str = "hs-selftest";

/// The version of the report format, so an old HTML page is recognisable.
pub const REPORT_VERSION: u32 = 1;
