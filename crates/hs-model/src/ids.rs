//! Identifiers. All numeric ids come from one counter in the project (`next_id`), so an id
//! is unique across the whole project and never reused, even after undo.

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);
    };
}

id_type!(
    /// A cue definition: the reusable thing (a name, an address, the values it sends).
    ///
    /// Definitions have no time and no lane. Those live on a [`CuePlacement`], because one
    /// definition may be placed on the timeline several times.
    CueId
);
id_type!(
    /// One placement of a cue definition on a lane, at a time.
    PlacementId
);
id_type!(
    /// A lane inside a folder.
    LaneId
);
id_type!(
    /// An audio clip on an audio lane.
    ClipId
);
id_type!(
    /// A marker.
    MarkerId
);
id_type!(
    /// Internal, stable key of a folder. The user-visible folder id (like `PZH_Z19M`) can be
    /// renamed; this cannot.
    FolderUid
);

/// An audio file in the project, named by the SHA-256 of its bytes (64 lowercase hex digits).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetId(pub String);

impl AssetId {
    /// True for exactly 64 lowercase hexadecimal digits.
    pub fn is_well_formed(&self) -> bool {
        self.0.len() == 64
            && self
                .0
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
}

impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
