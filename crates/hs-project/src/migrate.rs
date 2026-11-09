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

/// `STEPS[i]` upgrades version `i + 1` to `i + 2`. Empty while the format is at version 1.
const STEPS: &[Step] = &[];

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
