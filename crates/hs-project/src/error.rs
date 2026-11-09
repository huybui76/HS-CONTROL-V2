use std::io;
use std::path::PathBuf;

use hs_model::Report;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot write {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("{0} is not a project file")]
    NotAProject(PathBuf),
    #[error("project file is damaged: {0}")]
    Corrupt(String),
    #[error("project file is missing {0}")]
    MissingEntry(String),
    #[error("project file is too large to open safely: {0}")]
    TooLarge(String),
    #[error(
        "project was saved by a newer version (format {found}); this build reads up to {supported}"
    )]
    TooNew { found: u32, supported: u32 },
    #[error("project has no usable format version")]
    NoVersion,
    #[error("project is inconsistent:\n{0}")]
    Invalid(Report),
    #[error("audio file {asset} does not match its checksum")]
    AssetMismatch { asset: String },
    #[error("audio file is empty or not a supported type: {0}")]
    BadAudio(String),
    #[error("no folder, lane, cue or clip with id {0}")]
    NotFound(u64),
    #[error("{0}")]
    Rejected(String),
    #[error("there is nothing to {0}")]
    NothingTo(&'static str),
}

impl ProjectError {
    pub(crate) fn read(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Read {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn write(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Write {
            path: path.into(),
            source,
        }
    }
}
