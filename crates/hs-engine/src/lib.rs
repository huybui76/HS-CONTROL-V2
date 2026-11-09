//! The HS Control engine thread.
//!
//! * [`EngineHandle`]: start, command and observe the engine.
//! * [`timing`]: OS thread priority and the precise wait.
//!
//! The scheduling rules live in `hs-sched`; this crate makes them happen on time.

#![deny(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod engine;
pub mod timing;

pub use engine::{EngineConfig, EngineError, EngineHandle, EngineStats, SendProbe};
pub use timing::PriorityOutcome;
