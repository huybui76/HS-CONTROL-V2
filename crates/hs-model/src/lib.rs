//! The data model of an HS Control show.
//!
//! * [`Project`] and everything under it, all `serde`.
//! * [`validate`]: collects every inconsistency in a project.
//! * [`convert`]: turns a folder into scheduler input.
//!
//! No I/O here; saving, loading and undo are in `hs-project`.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod convert;
pub mod ids;
pub mod model;
pub mod validate;

pub use ids::{AssetId, ClipId, CueId, FolderUid, LaneId, MarkerId, PlacementId};
pub use model::*;
pub use validate::{is_valid_color, validate, Problem, Report, MAX_ITEMS_PER_FOLDER, MAX_NAME_LEN};
