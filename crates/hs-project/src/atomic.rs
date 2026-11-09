//! Safe file replacement: write to a temporary file in the same directory, flush it to
//! disk, then rename it over the target. A crash at any point leaves either the complete old
//! file or the complete new one, never half of each.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::ProjectError;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Suffix of temporary files. Leftovers are safe to delete.
pub const TEMP_SUFFIX: &str = ".tmp";

fn temp_path_for(target: &Path) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.{}.{n}{TEMP_SUFFIX}", std::process::id()))
}

/// Where a write can be interrupted, for tests. Never set in production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crash {
    /// After the temporary file is written but before it is renamed.
    BeforeRename,
    /// In the middle of writing the temporary file.
    MidWrite,
}

/// Replace `target` with `bytes` atomically.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), ProjectError> {
    write_atomic_with(target, bytes, None)
}

/// As [`write_atomic`], optionally simulating a crash.
pub fn write_atomic_with(
    target: &Path,
    bytes: &[u8],
    crash: Option<Crash>,
) -> Result<(), ProjectError> {
    let tmp = temp_path_for(target);
    let result = write_then_rename(target, &tmp, bytes, crash);
    if result.is_err() && crash.is_none() {
        // Do not leave debris behind after an ordinary failure.
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_then_rename(
    target: &Path,
    tmp: &Path,
    bytes: &[u8],
    crash: Option<Crash>,
) -> Result<(), ProjectError> {
    let werr = |e: io::Error| ProjectError::write(target, e);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .map_err(werr)?;
    if crash == Some(Crash::MidWrite) {
        file.write_all(&bytes[..bytes.len() / 2]).map_err(werr)?;
        return Err(ProjectError::write(
            target,
            io::Error::other("simulated crash while writing"),
        ));
    }
    file.write_all(bytes).map_err(werr)?;
    file.sync_all().map_err(werr)?;
    drop(file);
    if crash == Some(Crash::BeforeRename) {
        return Err(ProjectError::write(
            target,
            io::Error::other("simulated crash before rename"),
        ));
    }
    replace(tmp, target).map_err(werr)?;
    sync_parent(target);
    Ok(())
}

/// Rename over an existing file. Windows refuses when another program has the target open,
/// so retry briefly (antivirus scanners and indexers hold files for a moment).
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut last = None;
    for attempt in 0..5u64 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("rename failed")))
}

/// Flush the directory entry so the rename itself survives a power cut. Best effort: some
/// platforms cannot open a directory, and a failure here does not lose data already written.
fn sync_parent(target: &Path) {
    #[cfg(unix)]
    if let Some(parent) = target.parent() {
        let dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = target;
}

/// Remove temporary files left by an interrupted write in `dir`. Returns how many.
pub fn clean_temp_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            && name.ends_with(TEMP_SUFFIX)
            && fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn writes_a_new_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_atomic(&path, b"hello").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no temp file left"
        );
    }

    #[test]
    fn replaces_an_existing_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_atomic(&path, b"old").unwrap();
        write_atomic(&path, b"new and longer").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new and longer");
    }

    #[test]
    fn a_crash_mid_write_keeps_the_old_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_atomic(&path, b"old contents").unwrap();
        assert!(write_atomic_with(&path, b"new contents", Some(Crash::MidWrite)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old contents");
    }

    #[test]
    fn a_crash_before_rename_keeps_the_old_file_and_leaves_removable_debris() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_atomic(&path, b"old").unwrap();
        assert!(write_atomic_with(&path, b"new", Some(Crash::BeforeRename)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        assert_eq!(clean_temp_files(dir.path()), 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn clean_leaves_other_files_alone() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("keep.hsshow"), b"x").unwrap();
        fs::write(dir.path().join(".keep.tmp.txt"), b"x").unwrap();
        fs::write(dir.path().join("visible.tmp"), b"x").unwrap();
        assert_eq!(clean_temp_files(dir.path()), 0);
        assert_eq!(clean_temp_files(&dir.path().join("missing")), 0);
    }

    #[test]
    fn an_ordinary_failure_leaves_no_debris() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("no-such-dir").join("a.bin");
        assert!(write_atomic(&path, b"x").is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn writing_into_a_directory_path_fails_cleanly() {
        let dir = tempdir().unwrap();
        assert!(write_atomic(dir.path(), b"x").is_err());
    }

    #[test]
    fn concurrent_writers_never_corrupt_the_target() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::thread::scope(|s| {
            for i in 0..8u8 {
                let path = &path;
                s.spawn(move || {
                    for _ in 0..20 {
                        let _ = write_atomic(path, &[i; 4096]);
                    }
                });
            }
        });
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 4096);
        assert!(bytes.iter().all(|b| *b == bytes[0]), "mixed contents");
    }
}
