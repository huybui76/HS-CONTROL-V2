//! Reading older project files.
//!
//! The project JSON is first parsed as a loose `serde_json::Value`, upgraded one version at
//! a time to [`SCHEMA_VERSION`], and only then turned into a typed [`Project`]. Each step is a
//! small function from version N to N+1.
//!
//! Adding a version: bump `SCHEMA_VERSION`, write `v{N}_to_v{N+1}`, add it to `STEPS`, keep a
//! fixture of the old format in `tests/fixtures`, and add a test that loads it.

use hs_model::{Project, SCHEMA_VERSION};
use serde_json::Value;

use crate::error::ProjectError;

type Step = fn(&mut Value) -> Result<(), ProjectError>;

/// `STEPS[i]` upgrades version `i + 1` to `i + 2`.
const STEPS: &[Step] = &[v1_to_v2];

/// v1 → v2: split every cue into a definition and one placement.
///
/// v1 stored one `Cue` per timeline position, carrying its own name, address, mode, colour and
/// MIDI binding alongside its lane, start and duration. v2 lets a cue definition be placed many
/// times, so the old record becomes a `CueDef` holding the reusable half and a `CuePlacement`
/// holding the timed half. Each old cue yields exactly one of each, which is what a v1 file
/// meant, so the show plays identically after the upgrade.
fn v1_to_v2(doc: &mut Value) -> Result<(), ProjectError> {
    // Read the counter before taking a mutable borrow of the folders.
    let mut next_id = doc.get("next_id").and_then(Value::as_u64).unwrap_or(1);
    let Some(folders) = doc.get_mut("folders").and_then(Value::as_array_mut) else {
        // No folders is a legal (if empty) project: there is nothing to split.
        return Ok(());
    };

    for folder in folders {
        let Some(cues) = folder.get_mut("cues").and_then(Value::as_array_mut) else {
            continue;
        };
        let mut defs = Vec::with_capacity(cues.len());
        let mut placements = Vec::with_capacity(cues.len());
        for cue in cues.iter() {
            // A placement needs its own id, because a v2 file can hold several placements of
            // one cue and the scheduler tells them apart by id. Take fresh ones from the
            // project counter, which the project guarantees is above every id in use.
            let placement_id = next_id;
            next_id = next_id.saturating_add(1);

            let mut def = cue.clone();
            let mut placement = serde_json::Map::new();
            for field in ["lane", "start", "dur", "muted"] {
                if let Some(v) = def.as_object_mut().and_then(|o| o.remove(field)) {
                    placement.insert(field.to_owned(), v);
                }
            }
            placement.insert("id".to_owned(), Value::from(placement_id));
            // The definition is identified by the cue's old id, and the placement points at it.
            let cue_id = def.get("id").cloned().unwrap_or(Value::Null);
            placement.insert("cue".to_owned(), cue_id);
            if let Some(o) = def.as_object_mut() {
                // `lane` and the timing fields belong to the placement now. `start`/`dur`
                // must not linger here: serde ignores unknown fields, but a stale `dur` would
                // be misleading to anyone reading the file.
                o.remove("start");
                o.remove("dur");
                o.remove("muted");
                o.remove("lane");
            }
            defs.push(def);
            placements.push(Value::Object(placement));
        }
        if let Some(o) = folder.as_object_mut() {
            o.remove("cues");
            o.insert("cue_defs".to_owned(), Value::Array(defs));
            o.insert("placements".to_owned(), Value::Array(placements));
        }
    }

    if let Some(o) = doc.as_object_mut() {
        o.insert("next_id".to_owned(), Value::from(next_id));
    }
    Ok(())
}

/// Read the declared version without trusting the rest of the document.
pub fn version_of(doc: &Value) -> Result<u32, ProjectError> {
    doc.get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v >= 1)
        .ok_or(ProjectError::NoVersion)
}

/// Upgrade `doc` in place to the current version and return the version it started at.
pub fn upgrade(doc: &mut Value) -> Result<u32, ProjectError> {
    let from = version_of(doc)?;
    if from > SCHEMA_VERSION {
        return Err(ProjectError::TooNew {
            found: from,
            supported: SCHEMA_VERSION,
        });
    }
    for version in from..SCHEMA_VERSION {
        let step = STEPS
            .get(usize::try_from(version - 1).unwrap_or(usize::MAX))
            .ok_or_else(|| ProjectError::Corrupt(format!("no upgrade from format {version}")))?;
        step(doc)?;
        doc["schema_version"] = Value::from(version + 1);
    }
    Ok(from)
}

/// Parse project JSON of any supported version.
pub fn parse_project(bytes: &[u8]) -> Result<(Project, u32), ProjectError> {
    let mut doc: Value = serde_json::from_slice(bytes)
        .map_err(|e| ProjectError::Corrupt(format!("project.json: {e}")))?;
    let from = upgrade(&mut doc)?;
    let project: Project = serde_json::from_value(doc)
        .map_err(|e| ProjectError::Corrupt(format!("project.json: {e}")))?;
    Ok((project, from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_declared_version() {
        assert_eq!(version_of(&json!({"schema_version": 3})).unwrap(), 3);
        for bad in [
            json!({}),
            json!({"schema_version": 0}),
            json!({"schema_version": "1"}),
            json!({"schema_version": -1}),
            json!({"schema_version": 99999999999u64}),
            json!([]),
            json!(null),
        ] {
            assert!(
                matches!(version_of(&bad), Err(ProjectError::NoVersion)),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_current_version_needs_no_steps() {
        let mut doc = json!({"schema_version": SCHEMA_VERSION});
        assert_eq!(upgrade(&mut doc).unwrap(), SCHEMA_VERSION);
        assert_eq!(doc["schema_version"], SCHEMA_VERSION);
    }

    #[test]
    fn a_newer_file_is_refused_with_both_versions() {
        let mut doc = json!({"schema_version": SCHEMA_VERSION + 1});
        match upgrade(&mut doc) {
            Err(ProjectError::TooNew { found, supported }) => {
                assert_eq!((found, supported), (SCHEMA_VERSION + 1, SCHEMA_VERSION));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn steps_cover_every_version_below_the_current_one() {
        assert_eq!(
            STEPS.len() as u32,
            SCHEMA_VERSION - 1,
            "one step per version bump"
        );
    }

    #[test]
    fn garbage_is_corrupt_not_a_panic() {
        for bad in [
            &b""[..],
            b"{",
            b"[]",
            b"\xff\xfe",
            b"{\"schema_version\":1}",
        ] {
            assert!(parse_project(bad).is_err());
        }
    }
}
