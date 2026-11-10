//! The `.hsshow` file: a zip archive.
//!
//! ```text
//! project.json          the Project, pretty-printed (readable and diff-friendly)
//! audio/<sha256>.<ext>  original audio files, one per asset, named by content hash
//! peaks/<sha256>.bin    optional waveform cache, safe to delete
//! ```
//!
//! Reading is defensive: a project file may come from anywhere. Entry names are checked, and
//! sizes are capped *while reading*, not only from the sizes the archive claims, so a "zip
//! bomb" cannot exhaust memory.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek, Write};
use std::path::Path;

use hs_model::{validate, AssetId, Project, AUDIO_EXTENSIONS};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::atomic::write_atomic;
use crate::error::ProjectError;
use crate::migrate::parse_project;

pub const PROJECT_ENTRY: &str = "project.json";
pub const AUDIO_DIR: &str = "audio/";
pub const PEAKS_DIR: &str = "peaks/";
pub const EXTENSION: &str = "hsshow";

/// Largest `project.json` we will read.
pub const MAX_PROJECT_JSON: u64 = 256 * 1024 * 1024;
/// Largest single audio file.
pub const MAX_ASSET_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Most entries in one archive.
pub const MAX_ENTRIES: usize = 100_000;

/// A project together with the bytes of its audio.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub project: Option<Project>,
    /// Format version the file was saved with (before upgrading).
    pub file_version: u32,
    pub assets: BTreeMap<AssetId, Vec<u8>>,
}

/// SHA-256 of `bytes` as lowercase hex.
pub fn hash_bytes(bytes: &[u8]) -> AssetId {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    AssetId(hex)
}

/// A fingerprint of the project's JSON, without its assets.
///
/// Used by the LAN layer to decide whether a backup's copy is the same show as the main's.
/// The assets are excluded on purpose: a hash over a bundle would mean reading a song's worth
/// of bytes to answer "are we in sync?", and the asset ids already appear in the project.
pub fn project_hash(project: &Project) -> String {
    let bytes = serde_json::to_vec(project).unwrap_or_default();
    hash_bytes(&bytes).0
}

/// A normal entry name: relative, no `..`, no backslashes, no absolute path or drive letter.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.contains('\0')
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Parse `audio/<64 hex>.<ext>`.
fn asset_from_entry(name: &str) -> Option<(AssetId, &str)> {
    let rest = name.strip_prefix(AUDIO_DIR)?;
    let (hash, ext) = rest.rsplit_once('.')?;
    let id = AssetId(hash.to_owned());
    (id.is_well_formed() && AUDIO_EXTENSIONS.contains(&ext)).then_some((id, ext))
}

/// Read at most `limit` bytes of an entry; fail if there is more.
fn read_limited(entry: &mut impl Read, limit: u64, what: &str) -> Result<Vec<u8>, ProjectError> {
    let mut out = Vec::new();
    entry
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| ProjectError::Corrupt(format!("{what}: {e}")))?;
    if out.len() as u64 > limit {
        return Err(ProjectError::TooLarge(what.to_owned()));
    }
    Ok(out)
}

/// Serialise `project` and the audio it uses. Every asset the project lists must be given in
/// `assets` and must match its hash; extra assets are not written.
pub fn to_bytes(
    project: &Project,
    assets: &BTreeMap<AssetId, Vec<u8>>,
) -> Result<Vec<u8>, ProjectError> {
    let report = validate(project);
    if !report.is_ok() {
        return Err(ProjectError::Invalid(report));
    }
    let json =
        serde_json::to_vec_pretty(project).map_err(|e| ProjectError::Corrupt(e.to_string()))?;

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // Audio is usually already compressed; storing avoids wasting time for nothing.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let zerr =
        |e: zip::result::ZipError| ProjectError::Corrupt(format!("cannot build archive: {e}"));
    let ioerr = |e: std::io::Error| ProjectError::Corrupt(format!("cannot build archive: {e}"));

    zip.start_file(PROJECT_ENTRY, deflate).map_err(zerr)?;
    zip.write_all(&json).map_err(ioerr)?;

    for asset in &project.assets {
        let bytes = assets
            .get(&asset.id)
            .ok_or_else(|| ProjectError::MissingEntry(format!("audio data for {}", asset.id)))?;
        if hash_bytes(bytes) != asset.id {
            return Err(ProjectError::AssetMismatch {
                asset: asset.id.to_string(),
            });
        }
        zip.start_file(format!("{AUDIO_DIR}{}.{}", asset.id, asset.ext), stored)
            .map_err(zerr)?;
        zip.write_all(bytes).map_err(ioerr)?;
    }
    Ok(zip.finish().map_err(zerr)?.into_inner())
}

/// Parse a project from archive bytes. See [`from_reader`].
pub fn from_bytes(bytes: &[u8]) -> Result<Loaded, ProjectError> {
    from_reader(Cursor::new(bytes))
}

/// Read a project. The result is checked for consistency: every asset the project lists must
/// be present and match its hash, and the project itself must validate.
pub fn from_reader<R: Read + Seek>(reader: R) -> Result<Loaded, ProjectError> {
    let mut archive = ZipArchive::new(reader)
        .map_err(|e| ProjectError::Corrupt(format!("not a valid archive: {e}")))?;
    // Two entries with one name would let different readers disagree about which is real.
    if archive.has_duplicate_names() {
        return Err(ProjectError::Corrupt(
            "the archive lists the same file name twice".into(),
        ));
    }
    if archive.len() > MAX_ENTRIES {
        return Err(ProjectError::TooLarge(
            "archive has too many entries".into(),
        ));
    }

    let mut project_json = None;
    let mut audio: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ProjectError::Corrupt(format!("entry {i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| ProjectError::Corrupt(format!("entry {i} has an unreadable name: {e}")))?
            .into_owned();
        if !safe_name(&name) {
            return Err(ProjectError::Corrupt(format!("unsafe entry name {name:?}")));
        }
        if entry.is_symlink() {
            return Err(ProjectError::Corrupt(format!(
                "entry {name:?} is a symbolic link"
            )));
        }
        if entry.is_dir() {
            continue;
        }
        if name == PROJECT_ENTRY {
            if project_json.is_some() {
                return Err(ProjectError::Corrupt("project.json appears twice".into()));
            }
            project_json = Some(read_limited(&mut entry, MAX_PROJECT_JSON, PROJECT_ENTRY)?);
        } else if let Some((id, _ext)) = asset_from_entry(&name) {
            let bytes = read_limited(&mut entry, MAX_ASSET_BYTES, &name)?;
            if hash_bytes(&bytes) != id {
                return Err(ProjectError::AssetMismatch {
                    asset: id.to_string(),
                });
            }
            audio.insert(id, bytes);
        }
        // Anything else (peaks cache, unknown future entries) is ignored.
    }

    let json = project_json.ok_or_else(|| ProjectError::MissingEntry(PROJECT_ENTRY.into()))?;
    let (project, file_version) = parse_project(&json)?;

    let report = validate(&project);
    if !report.is_ok() {
        return Err(ProjectError::Invalid(report));
    }
    for asset in &project.assets {
        if !audio.contains_key(&asset.id) {
            return Err(ProjectError::MissingEntry(format!(
                "audio/{}.{}",
                asset.id, asset.ext
            )));
        }
    }
    // Drop audio no asset refers to.
    audio.retain(|id, _| project.assets.iter().any(|a| &a.id == id));

    Ok(Loaded {
        project: Some(project),
        file_version,
        assets: audio,
    })
}

/// Save to `path` atomically.
pub fn save(
    path: &Path,
    project: &Project,
    assets: &BTreeMap<AssetId, Vec<u8>>,
) -> Result<(), ProjectError> {
    write_atomic(path, &to_bytes(project, assets)?)
}

/// Open a project file.
pub fn open(path: &Path) -> Result<Loaded, ProjectError> {
    let file = File::open(path).map_err(|e| ProjectError::read(path, e))?;
    match from_reader(std::io::BufReader::new(file)) {
        Err(ProjectError::Corrupt(why)) if why.starts_with("not a valid archive") => {
            Err(ProjectError::NotAProject(path.to_path_buf()))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing_matches_a_known_digest() {
        assert_eq!(
            hash_bytes(b"abc").0,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(hash_bytes(b"").is_well_formed());
    }

    #[test]
    fn entry_name_safety() {
        for ok in ["project.json", "audio/ab.wav", "peaks/x.bin", "a/b/c"] {
            assert!(safe_name(ok), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            "a/./b",
            "C:evil",
            "a\\b",
            "a\0b",
            "./x",
            "a/",
            &"x".repeat(256),
        ] {
            assert!(!safe_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn asset_entry_names() {
        let h = "a".repeat(64);
        assert_eq!(
            asset_from_entry(&format!("audio/{h}.wav")).map(|(i, e)| (i.0, e)),
            Some((h.clone(), "wav"))
        );
        for bad in [
            format!("audio/{h}.exe"),
            format!("audio/{h}"),
            format!("audio/{}.wav", "A".repeat(64)),
            "audio/short.wav".into(),
            format!("other/{h}.wav"),
            format!("audio/x/{h}.wav"),
        ] {
            assert!(asset_from_entry(&bad).is_none(), "{bad}");
        }
    }
}
