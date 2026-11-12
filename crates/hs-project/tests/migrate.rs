use hs_model::{validate, SCHEMA_VERSION};
use hs_project::migrate::{parse_project, upgrade};
use hs_project::ProjectError;

const V1: &str = include_str!("fixtures/v1.project.json");

/// This file is the contract with every earlier build: it must always keep loading.
#[test]
fn the_version_1_fixture_loads_and_validates() {
    let (project, from) = parse_project(V1.as_bytes()).unwrap();
    assert_eq!(from, 1);
    assert_eq!(project.schema_version, SCHEMA_VERSION);
    assert_eq!(project.name, "Fixture v1");
    assert_eq!(project.fps, hs_timecode::Fps::F29_97Df);
    assert_eq!(project.cue_count(), 1);
    assert!(validate(&project).is_ok(), "{}", validate(&project));
    // Fields the fixture leaves out take their defaults.
    assert_eq!(project.remote.port, 4040);
    assert_eq!(project.sched.float_hz, 60);
}

#[test]
fn upgrading_an_old_document_in_place_stamps_the_current_version() {
    let mut doc: serde_json::Value = serde_json::from_str(V1).unwrap();
    assert_eq!(upgrade(&mut doc).unwrap(), 1);
    assert_eq!(doc["schema_version"], SCHEMA_VERSION);
}

#[test]
fn a_file_from_the_future_is_refused_not_misread() {
    let future = V1.replacen("\"schema_version\": 1", "\"schema_version\": 99", 1);
    match parse_project(future.as_bytes()) {
        Err(ProjectError::TooNew {
            found: 99,
            supported,
        }) => assert_eq!(supported, SCHEMA_VERSION),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_wrong_type_in_a_known_field_is_corrupt() {
    let bad = V1.replacen("\"port\": 7001", "\"port\": \"seven thousand\"", 1);
    assert!(matches!(
        parse_project(bad.as_bytes()),
        Err(ProjectError::Corrupt(_))
    ));
}

/// The upgrade must *move* data, not drop it: every field of the old cue has to survive,
/// split between the definition and the placement.
#[test]
fn the_upgrade_splits_a_cue_without_losing_anything() {
    let (project, _) = parse_project(V1.as_bytes()).unwrap();
    let folder = &project.folders[0];
    assert_eq!(folder.cue_defs.len(), 1, "one old cue, one definition");
    assert_eq!(folder.placements.len(), 1, "and exactly one placement");
    assert!(
        folder.audio_clips.is_empty(),
        "unrelated lists are untouched"
    );

    let def = &folder.cue_defs[0];
    let at = &folder.placements[0];

    // The reusable half stayed on the definition.
    assert_eq!(def.name, "Intro");
    assert_eq!(def.address, "/composition/layers/1/clips/1/connect");
    assert_eq!(def.color, "#5ea1ff");
    assert_eq!(def.id, at.cue, "the placement points at the definition");
    assert!(matches!(def.mode, hs_model::CueMode::Trigger { .. }));

    // The timed half moved to the placement, unchanged.
    assert_eq!(at.start, hs_timecode::ShowTime::from_nanos(1_000_000_000));
    assert_eq!(at.dur, hs_timecode::ShowTime::from_nanos(2_000_000_000));
    assert!(!at.muted);
    assert_eq!(at.lane, folder.lanes[0].id);
    assert_ne!(at.id.0, def.id.0, "a placement has its own id");

    // The counter was raised above the id it handed out, or the next insert would collide.
    assert!(
        project.next_id > at.id.0,
        "{} <= {}",
        project.next_id,
        at.id.0
    );
}

/// A file with no folders still upgrades; the step must not assume any content.
#[test]
fn an_empty_project_upgrades_cleanly() {
    let empty = r#"{"schema_version":1,"name":"Empty","fps":"25","next_id":1}"#;
    let (project, from) = parse_project(empty.as_bytes()).unwrap();
    assert_eq!(from, 1);
    assert!(project.folders.is_empty());
    assert!(validate(&project).is_ok(), "{}", validate(&project));
}
