//! Autosave, rotating backups and crash recovery.
//!
//! Files live in one directory (by default the app data directory):
//!
//! ```text
//! autosave-<unix-seconds>-<n>.hsshow   rotating copies, newest kept, oldest deleted
//! session.lock                          present while the app is running
//! ```
//!
//! `session.lock` is created at start and removed on a clean exit. If it is still there at
//! the next start, the previous run did not exit cleanly, so the newest autosave is offered
//! to the user. The lock holds the owner's process id, so two running instances (one per
//! window or a second show computer's profile) can be told apart from a stale file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use hs_model::{AssetId, Project};

use crate::atomic::{clean_temp_files, write_atomic};
use crate::bundle::{self, EXTENSION};
use crate::error::ProjectError;

use std::collections::BTreeMap;

pub const DEFAULT_KEEP: usize = 20;
pub const DEFAULT_INTERVAL_SECS: u64 = 30;
const PREFIX: &str = "autosave-";
const LOCK_NAME: &str = "session.lock";

/// The default autosave directory for this user, or `None` if the OS has no home directory.
pub fn default_dir() -> Option<PathBuf> {
    ProjectDirs::from("vn", "hscontrol", "HS Control").map(|d| d.data_dir().join("autosave"))
}

/// One saved copy on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub path: PathBuf,
    /// Seconds since the Unix epoch when it was written.
    pub saved_at: u64,
    pub sequence: u64,
}

/// What the previous run left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    /// The previous run ended cleanly (or this is the first run).
    Clean,
    /// The previous run ended without a clean exit and left these copies, newest first.
    Crashed { snapshots: Vec<Snapshot> },
    /// Another instance appears to be running right now.
    OtherInstanceRunning { pid: u32 },
}

#[derive(Debug)]
pub struct Autosaver {
    dir: PathBuf,
    keep: usize,
    next_sequence: u64,
    owns_lock: bool,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn parse_name(name: &str) -> Option<(u64, u64)> {
    let rest = name
        .strip_prefix(PREFIX)?
        .strip_suffix(&format!(".{EXTENSION}"))?;
    let (secs, seq) = rest.split_once('-')?;
    Some((secs.parse().ok()?, seq.parse().ok()?))
}

/// All autosave copies in `dir`, newest first (by sequence, then time).
pub fn list_snapshots(dir: &Path) -> Vec<Snapshot> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Snapshot> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (saved_at, sequence) = parse_name(&name)?;
            Some(Snapshot {
                path: e.path(),
                saved_at,
                sequence,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.sequence
            .cmp(&a.sequence)
            .then(b.saved_at.cmp(&a.saved_at))
    });
    out
}

/// Whether process `pid` is alive. Conservative: when unsure, say it is.
fn process_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        return Path::new(&format!("/proc/{pid}")).exists();
    }
    #[cfg(unix)]
    {
        // `kill -0` is not available without libc; `ps` is on every Unix we ship to.
        return std::process::Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(true);
    }
    #[cfg(windows)]
    {
        return std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(true);
    }
    #[allow(unreachable_code)]
    true
}

impl Autosaver {
    /// Open the autosave directory (creating it), take the session lock and report what the
    /// previous run left behind. Leftover temporary files are removed.
    pub fn start(dir: impl Into<PathBuf>, keep: usize) -> Result<(Self, Recovery), ProjectError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|e| ProjectError::write(&dir, e))?;
        clean_temp_files(&dir);

        let lock = dir.join(LOCK_NAME);
        let mut recovery = Recovery::Clean;
        let mut owns_lock = true;
        if let Ok(text) = fs::read_to_string(&lock) {
            let pid: Option<u32> = text.trim().parse().ok();
            match pid {
                Some(pid) if pid != std::process::id() && process_alive(pid) => {
                    recovery = Recovery::OtherInstanceRunning { pid };
                    owns_lock = false;
                }
                _ => {
                    let snapshots = list_snapshots(&dir);
                    recovery = Recovery::Crashed { snapshots };
                }
            }
        }
        if owns_lock {
            write_atomic(&lock, std::process::id().to_string().as_bytes())?;
        }
        let next_sequence = list_snapshots(&dir).first().map_or(1, |s| s.sequence + 1);
        Ok((
            Self {
                dir,
                keep: keep.max(1),
                next_sequence,
                owns_lock,
            },
            recovery,
        ))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Write a copy of the project and drop the oldest copies beyond `keep`.
    pub fn save(
        &mut self,
        project: &Project,
        assets: &BTreeMap<AssetId, Vec<u8>>,
    ) -> Result<PathBuf, ProjectError> {
        let name = format!("{PREFIX}{}-{}.{EXTENSION}", now_secs(), self.next_sequence);
        let path = self.dir.join(name);
        bundle::save(&path, project, assets)?;
        self.next_sequence += 1;
        self.prune();
        Ok(path)
    }

    fn prune(&self) {
        for old in list_snapshots(&self.dir).into_iter().skip(self.keep) {
            if let Err(e) = fs::remove_file(&old.path) {
                tracing::warn!(path = %old.path.display(), %e, "could not delete an old autosave");
            }
        }
    }

    /// Mark a clean exit: remove the lock. Autosaves stay (they are useful after a deliberate
    /// quit too) until pruned by newer ones.
    pub fn finish(mut self) {
        self.release();
    }

    /// Forget all autosaves, e.g. after the user explicitly saved and closed.
    pub fn discard_all(&self) {
        for s in list_snapshots(&self.dir) {
            let _ = fs::remove_file(s.path);
        }
    }

    fn release(&mut self) {
        if self.owns_lock {
            let _ = fs::remove_file(self.dir.join(LOCK_NAME));
            self.owns_lock = false;
        }
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_and_reject() {
        assert_eq!(
            parse_name("autosave-1700000000-7.hsshow"),
            Some((1_700_000_000, 7))
        );
        for bad in [
            "autosave-1-.hsshow",
            "autosave-x-1.hsshow",
            "autosave-1-1.zip",
            "other-1-1.hsshow",
            "autosave-1.hsshow",
            "",
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_default_directory_is_inside_the_app_data_dir() {
        if let Some(dir) = default_dir() {
            assert!(dir.ends_with("autosave"));
            assert!(dir.to_string_lossy().to_lowercase().contains("hs"));
        }
    }

    #[test]
    fn our_own_process_counts_as_alive() {
        assert!(process_alive(std::process::id()));
    }
}
