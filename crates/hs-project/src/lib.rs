//! Project files, autosave and undo for HS Control.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod atomic;
pub mod autosave;
pub mod bundle;
pub mod edit;
pub mod error;
pub mod history;
pub mod migrate;

pub use autosave::{Autosaver, Recovery, Snapshot};
pub use edit::{apply, shift_cues, shift_placements, Command};
pub use error::ProjectError;
pub use history::Document;
