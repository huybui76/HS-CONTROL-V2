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
