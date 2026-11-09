//! Cue scheduler for HS Control.
//!
//! * [`CompiledShow`]: a folder's cues, validated and indexed.
//! * [`Scheduler`]: pure state machine, `tick(input, show) -> actions`.
//! * [`SchedConfig`]: prefire, catch-up, max-late, per-output lead, Float rate.
//!
//! Nothing here reads a clock or opens a socket, so every behaviour is testable with
//! numbers alone. See the [`scheduler`] module for the exact rules.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod compile;
mod curve;
pub mod scheduler;
mod types;

pub use compile::{CompileError, CompiledShow};
pub use curve::evaluate as evaluate_curve;
pub use scheduler::{
    Action, ActionKind, ConfigError, LateDrop, OscAction, Scheduler, TickInput, TickOutput,
};
pub use types::{ChaseSpec, CueBody, CueId, CueSpec, Interp, Keyframe, OutputLead, SchedConfig};
