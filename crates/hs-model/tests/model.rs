mod common;

use common::*;
use hs_model::convert::{compile_folder, compile_project_folder, cue_spec, sched_config};
use hs_model::*;
use hs_osc::Arg;
use hs_timecode::{Fps, ShowTime};

fn problems(p: &Project) -> Vec<Problem> {
    validate(p).0
}

// ---------------------------------------------------------------- the sample

#[test]
fn the_sample_project_is_valid() {
    let p = sample();
    let report = validate(&p);
    assert!(report.is_ok(), "{report}");
    assert_eq!(report.to_string(), "");
    assert_eq!(p.cue_count(), 3);
    assert_eq!(p.max_id(), p.next_id - 1);
}

#[test]
fn an_empty_project_is_valid() {
    assert!(validate(&Project::new("", Fps::F30)).is_ok());
}

#[test]
fn alloc_id_never_repeats() {
    let mut p = Project::new("x", Fps::F25);
    let ids: Vec<_> = (0..100).map(|_| p.alloc_id()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 100);
    assert_eq!(p.next_id, 101);
    p.next_id = u64::MAX;
    assert_eq!(p.alloc_id(), u64::MAX);
    assert_eq!(p.next_id, u64::MAX, "saturates instead of wrapping");
}

#[test]
fn lookups() {
    let p = sample();
    let f = &p.folders[0];
    assert!(p.folder(f.uid).is_some());
    assert!(p.folder(FolderUid(9999)).is_none());
    let cue = &f.cue_defs[1];
    let (folder, index) = p.find_cue(cue.id).unwrap();
    assert_eq!((folder.uid, index), (f.uid, 1));
    assert_eq!(p.cue(cue.id), Some(cue));
    assert!(p.cue(CueId(9999)).is_none());
    assert!(f.lane(f.lanes[0].id).is_some());
    assert!(f.lane(LaneId(9999)).is_none());
    let at = &f.placements[1];
    let (folder, index) = p.find_placement(at.id).unwrap();
    assert_eq!((folder.uid, index), (f.uid, 1));
    assert_eq!(p.placement(at.id), Some(at));
    assert!(p.placement(PlacementId(9999)).is_none());
    assert_eq!(at.end(), at.start + at.dur);
    assert_eq!(at.cue, cue.id);
    assert_eq!(f.use_count(cue.id), 1);
    assert_eq!(p.placement_count(), f.placements.len());
    let mut p2 = p.clone();
    assert!(p2.folder_mut(f.uid).is_some());
}

#[test]
fn settings_roundtrip_through_set_settings() {
    let mut p = sample();
    let original = p.settings();
    let mut changed = original.clone();
    changed.name = "Renamed".into();
    changed.fps = Fps::F29_97Df;
    changed.outputs.clear();
    p.set_settings(changed.clone());
    assert_eq!(p.settings(), changed);
    p.set_settings(original.clone());
    assert_eq!(p.settings(), original);
}

#[test]
fn folder_meta_collects_the_renamable_fields() {
    let p = sample();
    let m = p.folders[0].meta();
    assert_eq!((m.id.as_str(), m.name.as_str()), ("SONG_1", "First song"));
    assert_eq!(m.offset, ShowTime::from_secs(3600));
}

// -------------------------------------------------------------------- serde

#[test]
fn json_roundtrip_is_lossless() {
    let p = sample();
    let json = serde_json::to_string_pretty(&p).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p);
    assert_eq!(
        serde_json::to_string_pretty(&back).unwrap(),
        json,
        "stable output"
    );
}

#[test]
fn the_json_shape_is_pinned_by_a_snapshot() {
    insta::assert_snapshot!(serde_json::to_string_pretty(&sample()).unwrap());
}

#[test]
fn missing_optional_fields_take_defaults() {
    let json = r#"{
        "schema_version": 1, "name": "min", "fps": "25", "next_id": 1
    }"#;
    let p: Project = serde_json::from_str(json).unwrap();
    assert!(p.folders.is_empty() && p.outputs.is_empty());
    assert_eq!(p.sched, SchedSettings::default());
    assert_eq!(p.remote.port, 4040);
    assert!(validate(&p).is_ok());
}

#[test]
fn unknown_fields_are_ignored_so_newer_minor_additions_still_load() {
    let json = r#"{
        "schema_version": 1, "name": "x", "fps": "25", "next_id": 1,
        "some_future_field": {"a": 1}
    }"#;
    assert!(serde_json::from_str::<Project>(json).is_ok());
}

#[test]
fn bad_json_is_an_error_not_a_panic() {
    for bad in [
        "",
        "{}",
        "null",
        r#"{"schema_version": "one"}"#,
        r#"{"schema_version":1,"name":"x","fps":"60","next_id":1}"#,
        r#"{"schema_version":1,"name":"x","fps":"25","next_id":-1}"#,
    ] {
        assert!(serde_json::from_str::<Project>(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_cue_mode_cannot_carry_another_modes_fields() {
    let json = r#"{"mode":"piano","on":[],"off":[],"keys":[]}"#;
    let mode: CueMode = serde_json::from_str(json).unwrap();
    assert!(matches!(mode, CueMode::Piano { .. }));
    assert!(serde_json::from_str::<CueMode>(r#"{"mode":"laser"}"#).is_err());
    assert!(serde_json::from_str::<CueMode>(r#"{"on":[],"off":[]}"#).is_err());
}

#[test]
fn ids_serialize_as_plain_numbers_and_strings() {
    assert_eq!(serde_json::to_string(&CueId(7)).unwrap(), "7");
    assert_eq!(
        serde_json::to_string(&AssetId("ab".into())).unwrap(),
        "\"ab\""
    );
    assert_eq!(AssetId("ab".into()).to_string(), "ab");
}

#[test]
fn asset_ids_must_be_lowercase_sha256_hex() {
    assert!(AssetId(SHA_A.into()).is_well_formed());
    assert!(!AssetId(SHA_A.to_uppercase()).is_well_formed());
    assert!(!AssetId(SHA_A[1..].into()).is_well_formed());
    assert!(!AssetId(format!("{SHA_A}0")).is_well_formed());
    assert!(!AssetId(format!("g{}", &SHA_A[1..])).is_well_formed());
    assert!(!AssetId(String::new()).is_well_formed());
}

// --------------------------------------------------------------- validation

#[test]
fn every_problem_kind_is_detected() {
    // (how to break the sample, the problem that must be reported)
    type Break = fn(&mut Project);
    let cases: Vec<(&str, Break, Problem)> = vec![
        (
            "newer schema",
            |p| p.schema_version = SCHEMA_VERSION + 1,
            Problem::SchemaVersion {
                found: SCHEMA_VERSION + 1,
            },
        ),
        (
            "low next id",
            |p| p.next_id = 1,
            Problem::NextIdTooLow {
                next_id: 1,
                max_used: 12,
            },
        ),
        (
            "empty folder name",
            |p| p.folders[0].name = " ".into(),
            Problem::EmptyName("folder"),
        ),
        (
            "long folder name",
            |p| p.folders[0].name = "x".repeat(MAX_NAME_LEN + 1),
            Problem::NameTooLong("folder"),
        ),
        (
            "bad folder id",
            |p| p.folders[0].id = "has space".into(),
            Problem::BadFolderId("has space".into()),
        ),
        (
            "bad folder color",
            |p| p.folders[0].color = "blue".into(),
            Problem::BadColor {
                owner: "folder 1".into(),
                color: "blue".into(),
            },
        ),
        (
            "negative offset",
            |p| p.folders[0].offset = ms(-1),
            Problem::NegativeOffset(FolderUid(1)),
        ),
        (
            "duplicate output",
            |p| p.outputs[1].id = "resolume".into(),
            Problem::DuplicateOutputId("resolume".into()),
        ),
        (
            "empty host",
            |p| p.outputs[0].host = " ".into(),
            Problem::BadOutput {
                id: "resolume".into(),
                why: "host is empty",
            },
        ),
        (
            "port 0",
            |p| p.outputs[0].port = 0,
            Problem::BadOutput {
                id: "resolume".into(),
                why: "port is 0",
            },
        ),
        (
            "huge latency",
            |p| p.outputs[0].latency_offset_ms = 5000,
            Problem::BadOutput {
                id: "resolume".into(),
                why: "latency offset must be within 1000 ms",
            },
        ),
        (
            "empty output id",
            |p| p.outputs[0].id = String::new(),
            Problem::BadOutput {
                id: String::new(),
                why: "id is empty",
            },
        ),
        (
            "unknown output",
            |p| p.folders[0].cue_defs[1].target = CueTarget::Only(vec!["nope".into()]),
            Problem::UnknownOutput {
                cue: CueId(6),
                output: "nope".into(),
            },
        ),
        (
            "empty target",
            |p| p.folders[0].cue_defs[1].target = CueTarget::Only(vec![]),
            Problem::EmptyTarget(CueId(6)),
        ),
        (
            "unknown lane",
            |p| p.folders[0].placements[0].lane = LaneId(999),
            Problem::UnknownLane {
                owner: "cue placement 10".into(),
                lane: LaneId(999),
            },
        ),
        (
            "cue on audio lane",
            |p| p.folders[0].placements[0].lane = LaneId(3),
            Problem::WrongLaneKind {
                owner: "cue placement 10".into(),
                lane: LaneId(3),
                expected: "non-audio",
            },
        ),
        (
            "audio clip on video lane",
            |p| p.folders[0].audio_clips[0].lane = LaneId(2),
            Problem::WrongLaneKind {
                owner: "audio clip 8".into(),
                lane: LaneId(2),
                expected: "audio",
            },
        ),
        (
            "negative start",
            |p| p.folders[0].placements[0].start = ms(-5),
            Problem::NegativeStart(PlacementId(10)),
        ),
        (
            "negative duration",
            |p| p.folders[0].placements[0].dur = ms(-5),
            Problem::NegativeDuration(PlacementId(10)),
        ),
        (
            "end overflow",
            |p| p.folders[0].placements[0].dur = ShowTime::MAX,
            Problem::EndOverflow(PlacementId(10)),
        ),
        (
            "bad address",
            |p| p.folders[0].cue_defs[0].address = "no".into(),
            Problem::BadAddress {
                cue: CueId(5),
                why: "address must start with '/'".into(),
            },
        ),
        (
            "empty curve",
            |p| {
                p.folders[0].cue_defs[2].mode = CueMode::Float {
                    keys: vec![],
                    interp: Interp::Linear,
                }
            },
            Problem::EmptyCurve(CueId(7)),
        ),
        (
            "nan keyframe",
            |p| {
                if let CueMode::Float { keys, .. } = &mut p.folders[0].cue_defs[2].mode {
                    keys[0].value = f32::NAN
                }
            },
            Problem::BadKeyframe {
                cue: CueId(7),
                why: "value is not a finite number",
            },
        ),
        (
            "keyframe outside",
            |p| {
                if let CueMode::Float { keys, .. } = &mut p.folders[0].cue_defs[2].mode {
                    keys[1].at = ms(9999)
                }
            },
            Problem::BadKeyframe {
                cue: CueId(7),
                why: "time is outside the placement",
            },
        ),
        (
            "chase on opacity",
            |p| p.folders[0].cue_defs[0].address = "/composition/layers/2/video/opacity".into(),
            Problem::ChaseNeedsClipConnect(CueId(5)),
        ),
        (
            "chase length 0",
            |p| {
                if let CueMode::Trigger { chase, .. } = &mut p.folders[0].cue_defs[0].mode {
                    *chase = Some(Chase {
                        video_duration: ShowTime::ZERO,
                    });
                }
            },
            Problem::ChaseDuration(CueId(5)),
        ),
        (
            "midi channel",
            |p| {
                p.folders[0].cue_defs[0].midi = Some(MidiBinding {
                    channel: 16,
                    kind: MidiKind::Cc,
                    number: 1,
                })
            },
            Problem::BadMidi {
                cue: CueId(5),
                why: "channel must be 0 to 15",
            },
        ),
        (
            "midi number",
            |p| {
                p.folders[0].cue_defs[0].midi = Some(MidiBinding {
                    channel: 0,
                    kind: MidiKind::Cc,
                    number: 128,
                })
            },
            Problem::BadMidi {
                cue: CueId(5),
                why: "number must be 0 to 127",
            },
        ),
        (
            "unknown asset",
            |p| p.folders[0].audio_clips[0].asset = AssetId(SHA_B.into()),
            Problem::UnknownAsset {
                clip: ClipId(8),
                asset: AssetId(SHA_B.into()),
            },
        ),
        (
            "bad asset id",
            |p| p.assets[0].id = AssetId("xyz".into()),
            Problem::BadAssetId(AssetId("xyz".into())),
        ),
        (
            "duplicate asset",
            |p| {
                let a = p.assets[0].clone();
                p.assets.push(a)
            },
            Problem::DuplicateAsset(AssetId(SHA_A.into())),
        ),
        (
            "bad extension",
            |p| p.assets[0].ext = "exe".into(),
            Problem::BadAssetExt {
                asset: AssetId(SHA_A.into()),
                ext: "exe".into(),
            },
        ),
        (
            "clip trim",
            |p| p.folders[0].audio_clips[0].trim_out = Some(ms(0)),
            Problem::BadClip {
                clip: ClipId(8),
                why: "trims out at or before where it trims in",
            },
        ),
        (
            "clip gain",
            |p| p.folders[0].audio_clips[0].gain_db = 99.0,
            Problem::BadClip {
                clip: ClipId(8),
                why: "has a gain outside -120 to +24 dB",
            },
        ),
        (
            "clip fade",
            |p| p.folders[0].audio_clips[0].fade_in = ms(-1),
            Problem::BadClip {
                clip: ClipId(8),
                why: "has a negative fade",
            },
        ),
        (
            "clip start",
            |p| p.folders[0].audio_clips[0].start = ms(-1),
            Problem::BadClip {
                clip: ClipId(8),
                why: "starts before 0",
            },
        ),
        (
            "bad hz",
            |p| p.sched.float_hz = 0,
            Problem::BadSetting {
                what: "float_hz",
                why: "must be between 1 and 1000",
            },
        ),
        (
            "bad epsilon",
            |p| p.sched.float_epsilon = f32::NAN,
            Problem::BadSetting {
                what: "float_epsilon",
                why: "must be finite and not negative",
            },
        ),
        (
            "huge prefire",
            |p| p.sched.prefire_ms = 60_000,
            Problem::BadSetting {
                what: "prefire_ms",
                why: "must be at most 10000 ms",
            },
        ),
        (
            "zero lookahead",
            |p| p.sched.lookahead_ms = 0,
            Problem::BadSetting {
                what: "lookahead_ms",
                why: "must be above 0",
            },
        ),
        (
            "bad template",
            |p| p.sched.position_template = "/x".into(),
            Problem::BadSetting {
                what: "position_template",
                why: "needs {layer} and {clip} and must build a valid address",
            },
        ),
        (
            "bad pin",
            |p| p.remote.pin = Some("12".into()),
            Problem::BadSetting {
                what: "remote.pin",
                why: "must be 4 to 6 digits",
            },
        ),
        (
            "letter pin",
            |p| p.remote.pin = Some("12ab".into()),
            Problem::BadSetting {
                what: "remote.pin",
                why: "must be 4 to 6 digits",
            },
        ),
        (
            "remote port",
            |p| p.remote.port = 0,
            Problem::BadSetting {
                what: "remote.port",
                why: "must be above 0",
            },
        ),
        (
            "takeover",
            |p| p.lan.takeover_ms = 5,
            Problem::BadSetting {
                what: "lan.takeover_ms",
                why: "must be between 100 and 10000",
            },
        ),
        (
            "freewheel",
            |p| p.ltc.freewheel_frames = 9999,
            Problem::BadSetting {
                what: "ltc.freewheel_frames",
                why: "must be at most 600",
            },
        ),
    ];
    for (name, break_it, expected) in cases {
        let mut p = sample();
        break_it(&mut p);
        let found = problems(&p);
        assert!(
            found.contains(&expected),
            "{name}: expected {expected:?}, got {found:?}"
        );
        assert!(!expected.to_string().is_empty(), "{name}: message");
    }
}

#[test]
fn duplicate_ids_are_reported_across_kinds() {
    let mut p = sample();
    let lane_id = p.folders[0].lanes[0].id;
    p.folders[0].cue_defs[0].id = CueId(lane_id.0);
    assert!(problems(&p).contains(&Problem::DuplicateId(lane_id.0)));
}

#[test]
fn duplicate_folder_ids_are_reported() {
    let mut p = sample();
    let mut copy = p.folders[0].clone();
    copy.uid = FolderUid(p.alloc_id());
    // Give the copy fresh ids for its contents so only the folder id clashes.
    for l in &mut copy.lanes {
        l.id = LaneId(p.alloc_id());
    }
    copy.cue_defs.clear();
    copy.placements.clear();
    copy.audio_clips.clear();
    copy.markers.clear();
    p.folders.push(copy);
    assert!(problems(&p).contains(&Problem::DuplicateFolderId("SONG_1".into())));
}

#[test]
fn all_problems_are_collected_not_just_the_first() {
    let mut p = sample();
    p.folders[0].placements[0].start = ms(-1);
    p.folders[0].cue_defs[1].address = "bad".into();
    p.sched.float_hz = 0;
    let report = validate(&p);
    assert!(report.0.len() >= 3, "{report}");
    assert!(report.to_string().lines().count() >= 3);
    assert!(report.contains(&Problem::NegativeStart(p.folders[0].placements[0].id)));
}

#[test]
fn a_huge_folder_is_refused_without_scanning_it() {
    let mut p = sample();
    let template = p.folders[0].cue_defs[0].clone();
    p.folders[0].cue_defs = (0..MAX_ITEMS_PER_FOLDER + 1)
        .map(|i| CueDef {
            id: CueId(1_000_000 + i as u64),
            ..template.clone()
        })
        .collect();
    p.folders[0].placements.clear();
    assert!(problems(&p).contains(&Problem::TooManyItems(p.folders[0].uid)));
}

#[test]
fn colors_accept_both_cases() {
    let mut p = sample();
    p.folders[0].cue_defs[0].color = "#ABCDEF".into();
    assert!(validate(&p).is_ok());
}

// ------------------------------------------------------------- scheduler glue

#[test]
fn a_valid_folder_always_compiles_for_the_scheduler() {
    let p = sample();
    let show = compile_folder(&p.folders[0], 1).unwrap();
    assert_eq!(show.len(), 3);
    assert_eq!(show.folder(), p.folders[0].uid.0);
    assert!(compile_project_folder(&p, p.folders[0].uid, 7)
        .unwrap()
        .is_ok());
    assert!(compile_project_folder(&p, FolderUid(999), 1).is_none());
}

#[test]
fn cue_conversion_keeps_everything() {
    let p = sample();
    let spec = cue_spec(&p.folders[0].cue_defs[0], &p.folders[0].placements[0]);
    assert_eq!(spec.id.0, p.folders[0].placements[0].id.0);
    assert_eq!(spec.start, ms(1000));
    assert!(matches!(
        spec.body,
        hs_sched::CueBody::Trigger { chase: Some(_), .. }
    ));
    let spec = cue_spec(&p.folders[0].cue_defs[1], &p.folders[0].placements[1]);
    assert_eq!(
        spec.target,
        hs_osc::Target::Only(vec![hs_osc::OutputId::new("resolume")])
    );
    assert!(matches!(spec.body, hs_sched::CueBody::Piano { .. }));
    let spec = cue_spec(&p.folders[0].cue_defs[2], &p.folders[0].placements[2]);
    assert!(matches!(
        spec.body,
        hs_sched::CueBody::Float {
            interp: hs_sched::Interp::Ease,
            ..
        }
    ));
}

#[test]
fn every_interp_converts() {
    for (model, sched) in [
        (Interp::Linear, hs_sched::Interp::Linear),
        (Interp::Hold, hs_sched::Interp::Hold),
        (Interp::Ease, hs_sched::Interp::Ease),
    ] {
        let mut p = sample();
        if let CueMode::Float { interp, .. } = &mut p.folders[0].cue_defs[2].mode {
            *interp = model;
        }
        let spec = cue_spec(&p.folders[0].cue_defs[2], &p.folders[0].placements[2]);
        assert!(matches!(spec.body, hs_sched::CueBody::Float { interp, .. } if interp == sched));
    }
}

#[test]
fn the_target_all_converts() {
    let p = sample();
    assert_eq!(
        cue_spec(&p.folders[0].cue_defs[0], &p.folders[0].placements[0]).target,
        hs_osc::Target::All
    );
}

#[test]
fn scheduler_config_comes_from_the_settings_and_enabled_outputs() {
    let mut p = sample();
    p.sched.prefire_ms = 20;
    p.outputs[1].enabled = false;
    let c = sched_config(&p);
    assert_eq!(c.prefire, ms(20));
    assert_eq!(c.float_hz, 60);
    assert_eq!(c.outputs.len(), 1, "disabled outputs have no lead");
    assert_eq!(c.outputs[0].id, hs_osc::OutputId::new("resolume"));
    c.validate().unwrap();

    p.outputs[1].enabled = true;
    let c = sched_config(&p);
    let lights = c
        .outputs
        .iter()
        .find(|o| o.id == hs_osc::OutputId::new("lights"))
        .unwrap();
    assert_eq!(lights.lead, ms(12));
}

#[test]
fn a_valid_project_always_gives_a_valid_scheduler_config() {
    let p = sample();
    assert!(validate(&p).is_ok());
    sched_config(&p).validate().unwrap();
}

#[test]
fn the_folder_offset_does_not_shift_cues() {
    let mut a = sample();
    let mut b = sample();
    a.folders[0].offset = ShowTime::ZERO;
    b.folders[0].offset = ShowTime::from_secs(7200);
    let specs = |p: &Project| -> Vec<_> {
        p.folders[0]
            .placements
            .iter()
            .map(|at| cue_spec(p.folders[0].cue_def(at.cue).unwrap(), at))
            .collect()
    };
    let ca = specs(&a);
    let cb = specs(&b);
    assert_eq!(ca, cb);
}

#[test]
fn trigger_helper_defaults() {
    let c = CueDef::trigger(CueId(1), "/a");
    let at = CuePlacement::new(
        PlacementId(2),
        CueId(1),
        LaneId(3),
        ms(10),
        ShowTime::from_secs(1),
    );
    assert_eq!(at.dur, ShowTime::from_secs(1));
    assert!(matches!(&c.mode, CueMode::Trigger { args, chase: None } if args == &[Arg::Int(1)]));
    assert_eq!(c.color, DEFAULT_COLOR);
    assert_eq!(c.target, CueTarget::All);
}
