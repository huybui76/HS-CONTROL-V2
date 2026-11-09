mod common;

use common::*;
use hs_model::*;
use hs_osc::Arg;
use hs_project::{apply, shift_cues, Command, Document, ProjectError};
use hs_timecode::ShowTime;
use proptest::prelude::*;

fn doc() -> Document {
    Document::new(sample())
}

fn first_folder(d: &Document) -> FolderUid {
    d.project().folders[0].uid
}

fn new_cue(d: &mut Document, start_ms: i64) -> Cue {
    let id = CueId(d_alloc(d));
    let lane = d.project().folders[0].lanes[0].id;
    Cue::trigger(
        id,
        lane,
        ms(start_ms),
        "/composition/layers/1/clips/1/connect",
    )
}

/// Ids are handed out by the project; tests take the next free one through an edit-free peek.
fn d_alloc(d: &Document) -> u64 {
    d.project().next_id
}

// -------------------------------------------------------------- basic edits

#[test]
fn inserting_and_undoing_a_cue_restores_the_project_exactly() {
    let mut d = doc();
    let before = d.project().clone();
    let cue = new_cue(&mut d, 500);
    let uid = first_folder(&d);
    d.edit(
        "Add cue",
        Command::InsertCue {
            folder: uid,
            at: 1,
            cue: cue.clone(),
        },
    )
    .unwrap();
    assert_eq!(d.project().cue_count(), 4);
    assert_eq!(d.project().folders[0].cues[1], cue);
    assert!(
        d.project().next_id > cue.id.0,
        "the id counter moved past the new cue"
    );
    d.undo().unwrap();
    // The id counter is allowed to stay advanced: ids are never reused.
    let mut after = d.project().clone();
    after.next_id = before.next_id;
    assert_eq!(after, before);
    assert!(d.project().next_id > before.next_id - 1);
}

#[test]
fn undo_and_redo_walk_both_ways_and_redo_is_cleared_by_a_new_edit() {
    let mut d = doc();
    let uid = first_folder(&d);
    let rename = |name: &str| Command::SetFolderMeta {
        uid,
        meta: FolderMeta {
            name: name.into(),
            ..d_meta()
        },
    };
    fn d_meta() -> FolderMeta {
        sample().folders[0].meta()
    }
    d.edit("one", rename("One")).unwrap();
    d.edit("two", rename("Two")).unwrap();
    assert_eq!(d.undo_label(), Some("two"));
    assert_eq!(d.undo().unwrap(), "two");
    assert_eq!(d.project().folders[0].name, "One");
    assert_eq!(d.redo_label(), Some("two"));
    assert_eq!(d.redo().unwrap(), "two");
    assert_eq!(d.project().folders[0].name, "Two");
    d.undo().unwrap();
    d.undo().unwrap();
    assert_eq!(d.project().folders[0].name, "First song");
    assert!(!d.can_undo());
    assert!(d.can_redo());
    d.edit("three", rename("Three")).unwrap();
    assert!(!d.can_redo(), "a new edit discards the redo list");
    assert!(matches!(d.redo(), Err(ProjectError::NothingTo("redo"))));
}

#[test]
fn nothing_to_undo_is_an_error_not_a_panic() {
    let mut d = doc();
    assert!(matches!(d.undo(), Err(ProjectError::NothingTo("undo"))));
    assert!(matches!(d.redo(), Err(ProjectError::NothingTo("redo"))));
    assert_eq!(d.undo_label(), None);
    assert_eq!(d.redo_label(), None);
    assert_eq!(d.undo_depth(), 0);
}

#[test]
fn removing_a_lane_takes_its_cues_and_clips_and_undo_brings_them_back_in_place() {
    let mut d = doc();
    let before = d.project().clone();
    let f = &before.folders[0];
    let video = f.lanes[0].id;
    let audio = f.lanes[1].id;
    let uid = f.uid;

    d.edit(
        "Delete lane",
        Command::RemoveLane {
            folder: uid,
            lane: video,
        },
    )
    .unwrap();
    assert_eq!(
        d.project().folders[0].cues.len(),
        1,
        "only the Rec cue is left"
    );
    assert!(validate(d.project()).is_ok());
    d.undo().unwrap();
    assert_eq!(d.project(), &before);

    d.edit(
        "Delete audio lane",
        Command::RemoveLane {
            folder: uid,
            lane: audio,
        },
    )
    .unwrap();
    assert!(d.project().folders[0].audio_clips.is_empty());
    assert!(validate(d.project()).is_ok());
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
    d.redo().unwrap();
    assert!(d.project().folders[0].audio_clips.is_empty());
}

#[test]
fn every_command_kind_can_be_undone_and_redone() {
    let mut d = doc();
    let original = d.project().clone();
    let uid = first_folder(&d);
    let f = original.folders[0].clone();
    let mut next = d.project().next_id;
    let mut take = || {
        next += 1;
        next - 1
    };

    let mut steps: Vec<(&str, Command)> = Vec::new();
    let lane = Lane::new(LaneId(take()), "V9", LaneKind::Video);
    steps.push((
        "insert lane",
        Command::InsertLane {
            folder: uid,
            at: 0,
            lane: lane.clone(),
        },
    ));
    let mut edited_lane = lane.clone();
    edited_lane.name = "Renamed".into();
    edited_lane.locked = true;
    steps.push((
        "set lane",
        Command::SetLane {
            folder: uid,
            lane: edited_lane,
        },
    ));
    let cue = Cue::trigger(
        CueId(take()),
        lane.id,
        ms(10),
        "/composition/layers/1/clips/9/connect",
    );
    steps.push((
        "insert cue",
        Command::InsertCue {
            folder: uid,
            at: 0,
            cue: cue.clone(),
        },
    ));
    let mut edited_cue = cue.clone();
    edited_cue.start = ms(777);
    edited_cue.muted = true;
    steps.push(("set cue", Command::SetCue { cue: edited_cue }));
    steps.push(("remove cue", Command::RemoveCue { cue: f.cues[0].id }));
    let mut clip = f.audio_clips[0].clone();
    clip.gain_db = -6.0;
    steps.push(("set clip", Command::SetClip { clip }));
    steps.push((
        "remove clip",
        Command::RemoveClip {
            clip: f.audio_clips[0].id,
        },
    ));
    steps.push((
        "add marker",
        Command::InsertMarker {
            folder: uid,
            at: 0,
            marker: Marker {
                id: MarkerId(take()),
                at: ms(1),
                name: "M".into(),
            },
        },
    ));
    steps.push((
        "set marker",
        Command::SetMarker {
            marker: Marker {
                id: f.markers[0].id,
                at: ms(2),
                name: "Moved".into(),
            },
        },
    ));
    steps.push((
        "remove marker",
        Command::RemoveMarker {
            marker: f.markers[0].id,
        },
    ));
    let mut s = d.project().settings();
    s.name = "Other".into();
    s.outputs[0].port = 7777;
    s.sched.float_hz = 30;
    steps.push(("settings", Command::SetSettings { settings: s }));
    let mut meta = f.meta();
    meta.offset = ms(5);
    meta.color = "#112233".into();
    steps.push(("folder meta", Command::SetFolderMeta { uid, meta }));
    let second = Folder::new(FolderUid(take()), "SONG_2", "Second");
    steps.push((
        "insert folder",
        Command::InsertFolder {
            at: 1,
            folder: second.clone(),
        },
    ));
    steps.push((
        "move folder",
        Command::MoveFolder {
            uid: second.uid,
            to: 0,
        },
    ));
    steps.push(("remove folder", Command::RemoveFolder { uid: second.uid }));
    let asset = Asset {
        id: AssetId(SHA_B.into()),
        name: "x.wav".into(),
        ext: "wav".into(),
        bytes: 1,
    };
    steps.push(("add asset", Command::AddAsset { asset }));
    steps.push((
        "remove asset",
        Command::RemoveAsset {
            asset: AssetId(SHA_B.into()),
        },
    ));

    let mut snapshots = vec![d.project().clone()];
    for (label, command) in steps {
        d.edit(label, command)
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(
            validate(d.project()).is_ok(),
            "{label}: {}",
            validate(d.project())
        );
        snapshots.push(d.project().clone());
    }
    // Walk all the way back, checking each state.
    for expected in snapshots.iter().rev().skip(1) {
        d.undo().unwrap();
        assert_eq!(&without_counter(d.project()), &without_counter(expected));
    }
    assert_eq!(without_counter(d.project()), without_counter(&original));
    // And all the way forward again.
    for expected in snapshots.iter().skip(1) {
        d.redo().unwrap();
        assert_eq!(&without_counter(d.project()), &without_counter(expected));
    }
}

/// The id counter only ever moves forward, so compare projects without it.
fn without_counter(p: &Project) -> Project {
    let mut p = p.clone();
    p.next_id = 0;
    p
}

#[test]
fn removing_missing_things_is_not_found() {
    let mut p = sample();
    for command in [
        Command::RemoveFolder {
            uid: FolderUid(999),
        },
        Command::RemoveCue { cue: CueId(999) },
        Command::RemoveClip { clip: ClipId(999) },
        Command::RemoveMarker {
            marker: MarkerId(999),
        },
        Command::RemoveLane {
            folder: FolderUid(1),
            lane: LaneId(999),
        },
        Command::RemoveLane {
            folder: FolderUid(999),
            lane: LaneId(2),
        },
        Command::SetMarker {
            marker: Marker {
                id: MarkerId(999),
                at: ms(0),
                name: "x".into(),
            },
        },
        Command::MoveFolder {
            uid: FolderUid(999),
            to: 0,
        },
        Command::RemoveAsset {
            asset: AssetId(SHA_B.into()),
        },
    ] {
        let before = p.clone();
        let error = apply(&mut p, command.clone()).unwrap_err();
        assert!(
            matches!(error, ProjectError::NotFound(_)),
            "{command:?}: {error}"
        );
        assert_eq!(p, before, "{command:?} must not change anything");
    }
}

// ------------------------------------------------------------- rejection

#[test]
fn a_rejected_edit_leaves_the_project_and_history_untouched() {
    let mut d = doc();
    let before = d.project().clone();
    let mut bad = d.project().folders[0].cues[0].clone();
    bad.address = "no-slash".into();
    assert!(matches!(
        d.edit("bad", Command::SetCue { cue: bad }),
        Err(ProjectError::Invalid(_))
    ));
    assert_eq!(d.project(), &before);
    assert!(!d.can_undo());
    assert!(!d.is_dirty());
}

#[test]
fn edits_that_break_the_rules_are_rejected_with_the_reason() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    let lane = p.folders[0].lanes[0].id;
    let audio_lane = p.folders[0].lanes[1].id;
    let cue = p.folders[0].cues[0].clone();

    let mut c = cue.clone();
    c.start = ms(-1);
    let mut on_audio = cue.clone();
    on_audio.lane = audio_lane;
    let mut ghost_lane = cue.clone();
    ghost_lane.lane = LaneId(999);
    let mut empty_curve = p.folders[0].cues[2].clone();
    empty_curve.mode = CueMode::Float {
        keys: vec![],
        interp: Interp::Linear,
    };
    let mut chase_wrong = cue.clone();
    chase_wrong.address = "/composition/layers/2/video/opacity".into();
    let mut unknown_out = cue.clone();
    unknown_out.target = CueTarget::Only(vec!["nope".into()]);

    for (what, command) in [
        ("negative start", Command::SetCue { cue: c }),
        ("cue on audio lane", Command::SetCue { cue: on_audio }),
        ("unknown lane", Command::SetCue { cue: ghost_lane }),
        ("empty curve", Command::SetCue { cue: empty_curve }),
        ("chase on opacity", Command::SetCue { cue: chase_wrong }),
        ("unknown output", Command::SetCue { cue: unknown_out }),
    ] {
        let before = p.clone();
        let error = apply(&mut p, command).unwrap_err();
        assert!(matches!(error, ProjectError::Invalid(_)), "{what}: {error}");
        assert_eq!(p, before, "{what}");
    }
    let _ = (uid, lane);
}

#[test]
fn duplicate_ids_and_folder_names_are_rejected() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    let lane = p.folders[0].lanes[0].id;
    let existing = p.folders[0].cues[0].clone();

    let dup = Cue { ..existing.clone() };
    let before = p.clone();
    assert!(matches!(
        apply(&mut p, Command::InsertCue { folder: uid, at: 0, cue: dup }),
        Err(ProjectError::Rejected(m)) if m.contains("already in use")
    ));
    assert_eq!(p, before);

    let clash = Folder::new(FolderUid(p.next_id), "SONG_1", "Same id");
    assert!(matches!(
        apply(&mut p, Command::InsertFolder { at: 0, folder: clash }),
        Err(ProjectError::Rejected(m)) if m.contains("already exists")
    ));
    let mut meta = p.folders[0].meta();
    let other = Folder::new(FolderUid(p.next_id), "SONG_2", "Two");
    apply(
        &mut p,
        Command::InsertFolder {
            at: 1,
            folder: other,
        },
    )
    .unwrap();
    meta.id = "SONG_2".into();
    assert!(matches!(
        apply(&mut p, Command::SetFolderMeta { uid, meta }),
        Err(ProjectError::Rejected(_))
    ));
    let _ = lane;
}

#[test]
fn positions_past_the_end_are_rejected() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    let lane = p.folders[0].lanes[0].id;
    let cue = Cue::trigger(CueId(p.next_id), lane, ms(1), "/a");
    assert!(matches!(
        apply(
            &mut p,
            Command::InsertCue {
                folder: uid,
                at: 99,
                cue
            }
        ),
        Err(ProjectError::Rejected(_))
    ));
    assert!(matches!(
        apply(&mut p, Command::MoveFolder { uid, to: 5 }),
        Err(ProjectError::Rejected(_))
    ));
}

#[test]
fn a_used_asset_cannot_be_removed_and_a_malformed_one_cannot_be_added() {
    let mut p = sample();
    assert!(matches!(
        apply(&mut p, Command::RemoveAsset { asset: AssetId(SHA_A.into()) }),
        Err(ProjectError::Rejected(m)) if m.contains("still used")
    ));
    let bad = Asset {
        id: AssetId("short".into()),
        name: "x".into(),
        ext: "wav".into(),
        bytes: 1,
    };
    assert!(matches!(
        apply(&mut p, Command::AddAsset { asset: bad }),
        Err(ProjectError::Rejected(_))
    ));
    let dup = p.assets[0].clone();
    assert!(matches!(
        apply(&mut p, Command::AddAsset { asset: dup }),
        Err(ProjectError::Rejected(_))
    ));
}

#[test]
fn a_lane_holding_items_cannot_change_kind() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    let mut lane = p.folders[0].lanes[0].clone();
    lane.kind = LaneKind::Audio;
    assert!(matches!(
        apply(&mut p, Command::SetLane { folder: uid, lane }),
        Err(ProjectError::Rejected(m)) if m.contains("kind")
    ));
}

#[test]
fn invalid_settings_are_rejected_and_the_old_ones_stay() {
    let mut p = sample();
    let before = p.clone();
    let mut s = p.settings();
    s.sched.float_hz = 0;
    assert!(matches!(
        apply(&mut p, Command::SetSettings { settings: s }),
        Err(ProjectError::Invalid(_))
    ));
    assert_eq!(p, before);

    let mut s = p.settings();
    s.outputs.remove(0); // cue 6 targets "resolume"
    assert!(matches!(
        apply(&mut p, Command::SetSettings { settings: s }),
        Err(ProjectError::Invalid(_))
    ));
    assert_eq!(p, before);
}

#[test]
fn a_problem_elsewhere_does_not_block_an_unrelated_edit() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    // Break something unrelated to cue edits: an output.
    p.outputs[0].port = 0;
    let mut cue = p.folders[0].cues[0].clone();
    cue.name = "Renamed".into();
    assert!(apply(&mut p, Command::SetCue { cue }).is_ok());
    let _ = uid;
}

// ------------------------------------------------------------------ batches

#[test]
fn a_batch_is_one_undo_step() {
    let mut d = doc();
    let ids: Vec<CueId> = d.project().folders[0].cues.iter().map(|c| c.id).collect();
    let before = d.project().clone();
    let moved = shift_cues(d.project(), &ids, ms(250));
    assert!(matches!(moved, Command::Batch(_)));
    d.edit("Move 3 cues", moved).unwrap();
    assert_eq!(d.undo_depth(), 1);
    assert_eq!(d.project().folders[0].cues[0].start, ms(1250));
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
}

#[test]
fn a_failing_batch_applies_nothing() {
    let mut d = doc();
    let before = d.project().clone();
    let mut good = d.project().folders[0].cues[0].clone();
    good.name = "changed".into();
    let mut bad = d.project().folders[0].cues[1].clone();
    bad.start = ms(-1);
    let batch = Command::Batch(vec![
        Command::SetCue { cue: good },
        Command::SetCue { cue: bad },
    ]);
    assert!(d.edit("both", batch).is_err());
    assert_eq!(d.project(), &before, "the first edit was rolled back");
    assert!(!d.can_undo());
}

#[test]
fn shifting_left_clamps_at_zero_and_skips_unchanged() {
    let p = sample();
    let ids: Vec<CueId> = p.folders[0].cues.iter().map(|c| c.id).collect();
    let cmd = shift_cues(&p, &ids, ms(-5000));
    let mut q = p.clone();
    apply(&mut q, cmd).unwrap();
    let starts: Vec<_> = q.folders[0].cues.iter().map(|c| c.start).collect();
    assert_eq!(starts, [ShowTime::ZERO, ms(1000), ms(3000)]);
    assert!(shift_cues(&p, &ids, ShowTime::ZERO).is_noop());
    assert!(shift_cues(&p, &[CueId(999)], ms(5)).is_noop());
    assert!(shift_cues(&p, &[], ms(5)).is_noop());
}

#[test]
fn batch_helpers() {
    assert!(Command::batch(vec![]).is_noop());
    assert!(matches!(Command::batch(vec![Command::Noop]), Command::Noop));
    assert!(Command::Batch(vec![Command::Noop, Command::Noop]).is_noop());
    assert!(!Command::Batch(vec![Command::Noop, Command::RemoveCue { cue: CueId(1) }]).is_noop());
    let mut p = sample();
    let before = p.clone();
    assert_eq!(apply(&mut p, Command::Noop).unwrap(), Command::Noop);
    assert_eq!(p, before);
    let mut d = doc();
    d.edit("nothing", Command::Noop).unwrap();
    assert!(!d.can_undo(), "a no-op leaves no undo step");
}

// ----------------------------------------------------------------- gestures

#[test]
fn a_drag_of_many_small_moves_is_one_undo_step() {
    let mut d = doc();
    let before = d.project().clone();
    let cue_id = d.project().folders[0].cues[0].id;
    d.begin_gesture("Move cue");
    assert!(d.in_gesture());
    for i in 1..=100 {
        let mut c = d.project().cue(cue_id).unwrap().clone();
        c.start = ms(1000 + i * 10);
        d.edit("ignored label", Command::SetCue { cue: c }).unwrap();
    }
    assert_eq!(
        d.project().cue(cue_id).unwrap().start,
        ms(2000),
        "the screen follows the drag"
    );
    assert!(!d.can_undo(), "undo is unavailable mid-drag");
    assert!(d.undo().is_err());
    assert!(d.end_gesture());
    assert_eq!(d.undo_depth(), 1);
    assert_eq!(d.undo_label(), Some("Move cue"));
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
    d.redo().unwrap();
    assert_eq!(d.project().cue(cue_id).unwrap().start, ms(2000));
}

#[test]
fn cancelling_a_drag_puts_everything_back() {
    let mut d = doc();
    let before = d.project().clone();
    let cue_id = d.project().folders[0].cues[0].id;
    d.begin_gesture("Move");
    for i in 1..=10 {
        let mut c = d.project().cue(cue_id).unwrap().clone();
        c.start = ms(1000 + i * 100);
        d.edit("m", Command::SetCue { cue: c }).unwrap();
    }
    d.cancel_gesture();
    assert!(!d.in_gesture());
    assert_eq!(d.project(), &before);
    assert!(!d.can_undo());
}

#[test]
fn an_empty_gesture_leaves_no_step() {
    let mut d = doc();
    d.begin_gesture("nothing");
    assert!(!d.end_gesture());
    assert!(!d.end_gesture(), "ending twice is harmless");
    d.cancel_gesture();
    assert_eq!(d.undo_depth(), 0);
}

#[test]
fn a_gesture_that_ends_with_a_rejected_edit_still_undoes_cleanly() {
    let mut d = doc();
    let before = d.project().clone();
    let cue_id = d.project().folders[0].cues[0].id;
    d.begin_gesture("Move");
    let mut c = d.project().cue(cue_id).unwrap().clone();
    c.start = ms(5000);
    d.edit("ok", Command::SetCue { cue: c.clone() }).unwrap();
    c.start = ms(-1);
    assert!(d.edit("bad", Command::SetCue { cue: c }).is_err());
    d.end_gesture();
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
}

// --------------------------------------------------------- dirty tracking

#[test]
fn dirty_tracking_follows_saves_edits_and_undo() {
    let mut d = doc();
    assert!(!d.is_dirty());
    let uid = first_folder(&d);
    let meta = FolderMeta {
        name: "X".into(),
        ..d.project().folders[0].meta()
    };
    d.edit("rename", Command::SetFolderMeta { uid, meta })
        .unwrap();
    assert!(d.is_dirty());
    d.mark_saved();
    assert!(!d.is_dirty());
    d.undo().unwrap();
    assert!(d.is_dirty(), "undoing past the save point is a change");
    d.redo().unwrap();
    // Redoing back to the saved content is still a new revision; "dirty" is conservative.
    assert!(d.is_dirty());
    assert!(d.revision() > 1);
}

#[test]
fn the_history_is_bounded() {
    let mut d = Document::new(sample()).with_limit(5);
    let uid = first_folder(&d);
    for i in 0..20 {
        let meta = FolderMeta {
            name: format!("Name {i}"),
            ..d.project().folders[0].meta()
        };
        d.edit("rename", Command::SetFolderMeta { uid, meta })
            .unwrap();
    }
    assert_eq!(d.undo_depth(), 5);
    for _ in 0..5 {
        d.undo().unwrap();
    }
    assert!(d.undo().is_err());
    assert_eq!(d.project().folders[0].name, "Name 14");
}

#[test]
fn replacing_the_project_clears_the_history() {
    let mut d = doc();
    let uid = first_folder(&d);
    let meta = FolderMeta {
        name: "X".into(),
        ..d.project().folders[0].meta()
    };
    d.edit("rename", Command::SetFolderMeta { uid, meta })
        .unwrap();
    d.begin_gesture("open");
    let r = d.revision();
    d.replace(Project::new("fresh", hs_timecode::Fps::F25));
    assert!(!d.can_undo() && !d.can_redo() && !d.in_gesture());
    assert!(d.revision() > r);
    assert_eq!(d.project().name, "fresh");
    d.clear_history();
}

#[test]
fn ids_are_never_reused_after_undo() {
    let mut d = doc();
    let uid = first_folder(&d);
    let lane = d.project().folders[0].lanes[0].id;
    let a = Cue::trigger(CueId(d.project().next_id), lane, ms(1), "/a");
    let a_id = a.id;
    d.edit(
        "a",
        Command::InsertCue {
            folder: uid,
            at: 0,
            cue: a,
        },
    )
    .unwrap();
    d.undo().unwrap();
    let next = d.project().next_id;
    assert!(next > a_id.0, "{next} should be above {}", a_id.0);
}

#[test]
fn the_validator_is_happy_after_every_edit_in_a_long_sequence() {
    let mut d = doc();
    let uid = first_folder(&d);
    let lane = d.project().folders[0].lanes[0].id;
    for i in 0..200u64 {
        let id = CueId(d.project().next_id);
        let cue = Cue::trigger(
            id,
            lane,
            ms(i as i64 * 7),
            format!("/composition/layers/1/clips/{}/connect", i % 9 + 1),
        );
        d.edit(
            "add",
            Command::InsertCue {
                folder: uid,
                at: (i as usize) % 4,
                cue,
            },
        )
        .unwrap();
        assert!(validate(d.project()).is_ok());
    }
    for _ in 0..200 {
        d.undo().unwrap();
        assert!(validate(d.project()).is_ok());
    }
    assert_eq!(d.project().cue_count(), 3);
}

// ----------------------------------------------------------- property test

#[derive(Debug, Clone)]
enum Op {
    Add(i64, usize),
    Remove(usize),
    Move(usize, i64),
    Rename(usize),
    Mute(usize),
    Undo,
    Redo,
    AddLane,
    RemoveLane(usize),
    Settings(u32),
    Batch(i64),
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0i64..10_000, 0usize..4).prop_map(|(t, a)| Op::Add(t, a)),
        2 => (0usize..50).prop_map(Op::Remove),
        3 => (0usize..50, -2000i64..2000).prop_map(|(i, d)| Op::Move(i, d)),
        1 => (0usize..50).prop_map(Op::Rename),
        1 => (0usize..50).prop_map(Op::Mute),
        3 => Just(Op::Undo),
        2 => Just(Op::Redo),
        1 => Just(Op::AddLane),
        1 => (0usize..6).prop_map(Op::RemoveLane),
        1 => (1u32..200).prop_map(Op::Settings),
        1 => (-500i64..500).prop_map(Op::Batch),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// Whatever happens: the project stays valid, undo returns to the previous state,
    /// redo returns to the following one, and ids are never duplicated.
    #[test]
    fn random_editing_keeps_the_project_valid_and_undo_exact(ops in prop::collection::vec(op_strategy(), 1..60)) {
        let mut d = doc();
        let uid = first_folder(&d);
        // States before each undo step, to compare after undoing.
        let mut history: Vec<Project> = Vec::new();
        let mut future: Vec<Project> = Vec::new();

        for op in ops {
            let before = without_counter(d.project());
            let ok = match &op {
                Op::Add(t, a) => {
                    let lane = d.project().folders[0].lanes.iter().find(|l| l.kind != LaneKind::Audio).map(|l| l.id);
                    lane.map(|lane| {
                        let id = CueId(d.project().next_id);
                        let cue = Cue::trigger(id, lane, ms(*t), format!("/composition/layers/1/clips/{}/connect", a + 1));
                        let at = d.project().folders[0].cues.len() / 2;
                        d.edit("add", Command::InsertCue { folder: uid, at, cue }).is_ok()
                    }).unwrap_or(false)
                }
                Op::Remove(i) => pick_cue(&d, *i).map(|id| d.edit("remove", Command::RemoveCue { cue: id }).is_ok()).unwrap_or(false),
                Op::Move(i, delta) => pick_cue(&d, *i).and_then(|id| {
                    let cmd = shift_cues(d.project(), &[id], ms(*delta));
                    if cmd.is_noop() { None } else { Some(d.edit("move", cmd).is_ok()) }
                }).unwrap_or(false),
                Op::Rename(i) => pick_cue(&d, *i).map(|id| {
                    let mut c = d.project().cue(id).unwrap().clone();
                    c.name.push('x');
                    d.edit("rename", Command::SetCue { cue: c }).is_ok()
                }).unwrap_or(false),
                Op::Mute(i) => pick_cue(&d, *i).map(|id| {
                    let mut c = d.project().cue(id).unwrap().clone();
                    c.muted = !c.muted;
                    d.edit("mute", Command::SetCue { cue: c }).is_ok()
                }).unwrap_or(false),
                Op::AddLane => {
                    let id = LaneId(d.project().next_id);
                    let at = d.project().folders[0].lanes.len();
                    d.edit("lane", Command::InsertLane { folder: uid, at, lane: Lane::new(id, "L", LaneKind::Video) }).is_ok()
                }
                Op::RemoveLane(i) => {
                    let lanes = &d.project().folders[0].lanes;
                    if lanes.is_empty() { false } else {
                        let lane = lanes[i % lanes.len()].id;
                        d.edit("rm lane", Command::RemoveLane { folder: uid, lane }).is_ok()
                    }
                }
                Op::Settings(hz) => {
                    let mut s = d.project().settings();
                    s.sched.float_hz = *hz;
                    d.edit("settings", Command::SetSettings { settings: s }).is_ok()
                }
                Op::Batch(delta) => {
                    let ids: Vec<CueId> = d.project().folders[0].cues.iter().map(|c| c.id).collect();
                    let cmd = shift_cues(d.project(), &ids, ms(*delta));
                    if cmd.is_noop() { false } else { d.edit("batch", cmd).is_ok() }
                }
                Op::Undo => {
                    match d.undo() {
                        Ok(_) => {
                            let expected = history.pop().expect("history in step");
                            prop_assert_eq!(without_counter(d.project()), expected.clone());
                            future.push(before.clone());
                            true
                        }
                        Err(_) => { prop_assert!(history.is_empty()); false }
                    }
                }
                Op::Redo => {
                    match d.redo() {
                        Ok(_) => {
                            let expected = future.pop().expect("future in step");
                            prop_assert_eq!(without_counter(d.project()), expected);
                            history.push(before.clone());
                            true
                        }
                        Err(_) => { prop_assert!(future.is_empty()); false }
                    }
                }
            };
            let is_edit = !matches!(op, Op::Undo | Op::Redo);
            if is_edit && ok {
                history.push(before.clone());
                future.clear();
            }
            let report = validate(d.project());
            prop_assert!(report.is_ok(), "{op:?} left the project invalid:\n{report}");
        }
    }
}

fn pick_cue(d: &Document, i: usize) -> Option<CueId> {
    let cues = &d.project().folders[0].cues;
    if cues.is_empty() {
        None
    } else {
        Some(cues[i % cues.len()].id)
    }
}

#[test]
fn the_cue_args_survive_an_undo_of_a_removal() {
    let mut d = doc();
    let id = d.project().folders[0].cues[1].id;
    let before = d.project().cue(id).unwrap().clone();
    d.edit("rm", Command::RemoveCue { cue: id }).unwrap();
    d.undo().unwrap();
    assert_eq!(d.project().cue(id).unwrap(), &before);
    assert!(matches!(&before.mode, CueMode::Piano { on, .. } if on == &[Arg::Int(1)]));
}

// ------------------------------------------------- rollback after rejection

/// Every kind of edit that can be rejected must leave the project exactly as it was.
#[test]
fn every_rejected_edit_rolls_back_completely() {
    let base = sample();
    let uid = base.folders[0].uid;
    let video = base.folders[0].lanes[0].id;
    let audio = base.folders[0].lanes[1].id;
    let cue0 = base.folders[0].cues[0].clone();
    let clip0 = base.folders[0].audio_clips[0].clone();

    let mut bad_color_folder = base.folders[0].meta();
    bad_color_folder.color = "nope".into();
    let mut neg_offset = base.folders[0].meta();
    neg_offset.offset = ms(-1);
    let mut empty_name = base.folders[0].meta();
    empty_name.name = " ".into();

    // A folder with a duplicated id inside, one with a cue on a missing lane, one with a bad color.
    let mut dup_inside = Folder::new(FolderUid(base.next_id), "NEW_1", "New");
    dup_inside
        .lanes
        .push(Lane::new(LaneId(base.next_id + 1), "L", LaneKind::Video));
    dup_inside
        .lanes
        .push(Lane::new(LaneId(base.next_id + 1), "L2", LaneKind::Video));
    let mut taken_id = Folder::new(FolderUid(base.next_id), "NEW_2", "New");
    taken_id
        .lanes
        .push(Lane::new(LaneId(cue0.id.0), "L", LaneKind::Video));
    let mut orphan = Folder::new(FolderUid(base.next_id), "NEW_3", "New");
    orphan.cues.push(Cue::trigger(
        CueId(base.next_id + 1),
        LaneId(9999),
        ms(0),
        "/a",
    ));
    let mut colorless = Folder::new(FolderUid(base.next_id), "NEW_4", "New");
    colorless.color = "red".into();

    let mut nan_clip = clip0.clone();
    nan_clip.gain_db = f32::NAN;
    let mut ghost_asset = clip0.clone();
    ghost_asset.asset = AssetId(SHA_B.into());
    let new_clip_bad = AudioClip {
        id: ClipId(base.next_id),
        asset: AssetId(SHA_B.into()),
        ..clip0.clone()
    };
    let new_clip_wrong_lane = AudioClip {
        id: ClipId(base.next_id),
        lane: video,
        ..clip0.clone()
    };
    let new_cue_bad = Cue::trigger(CueId(base.next_id), video, ms(-5), "/a");
    let new_cue_noaddr = Cue::trigger(CueId(base.next_id), video, ms(5), "bad");
    let mut cue_dup_id = cue0.clone();
    cue_dup_id.name = "dup".into();

    let cases: Vec<(&str, Command)> = vec![
        (
            "folder meta bad color",
            Command::SetFolderMeta {
                uid,
                meta: bad_color_folder,
            },
        ),
        (
            "folder meta negative offset",
            Command::SetFolderMeta {
                uid,
                meta: neg_offset,
            },
        ),
        (
            "folder meta empty name",
            Command::SetFolderMeta {
                uid,
                meta: empty_name,
            },
        ),
        (
            "folder with duplicate inner ids",
            Command::InsertFolder {
                at: 0,
                folder: dup_inside,
            },
        ),
        (
            "folder reusing a live id",
            Command::InsertFolder {
                at: 0,
                folder: taken_id,
            },
        ),
        (
            "folder with orphan cue",
            Command::InsertFolder {
                at: 0,
                folder: orphan,
            },
        ),
        (
            "folder with bad color",
            Command::InsertFolder {
                at: 0,
                folder: colorless,
            },
        ),
        ("clip with NaN gain", Command::SetClip { clip: nan_clip }),
        (
            "clip with unknown asset",
            Command::SetClip { clip: ghost_asset },
        ),
        (
            "new clip with unknown asset",
            Command::InsertClip {
                folder: uid,
                at: 0,
                clip: new_clip_bad,
            },
        ),
        (
            "new clip on a video lane",
            Command::InsertClip {
                folder: uid,
                at: 0,
                clip: new_clip_wrong_lane,
            },
        ),
        (
            "new cue starting before 0",
            Command::InsertCue {
                folder: uid,
                at: 0,
                cue: new_cue_bad,
            },
        ),
        (
            "new cue with bad address",
            Command::InsertCue {
                folder: uid,
                at: 0,
                cue: new_cue_noaddr,
            },
        ),
        (
            "cue id reused",
            Command::InsertCue {
                folder: uid,
                at: 0,
                cue: cue_dup_id,
            },
        ),
        (
            "lane id reused",
            Command::InsertLane {
                folder: uid,
                at: 0,
                lane: Lane::new(video, "dup", LaneKind::Video),
            },
        ),
        (
            "marker id reused",
            Command::InsertMarker {
                folder: uid,
                at: 0,
                marker: Marker {
                    id: base.folders[0].markers[0].id,
                    at: ms(0),
                    name: "dup".into(),
                },
            },
        ),
        (
            "marker past the end",
            Command::InsertMarker {
                folder: uid,
                at: 9,
                marker: Marker {
                    id: MarkerId(base.next_id),
                    at: ms(0),
                    name: "x".into(),
                },
            },
        ),
        (
            "lane past the end",
            Command::InsertLane {
                folder: uid,
                at: 9,
                lane: Lane::new(LaneId(base.next_id), "x", LaneKind::Video),
            },
        ),
        (
            "clip past the end",
            Command::InsertClip {
                folder: uid,
                at: 9,
                clip: AudioClip {
                    id: ClipId(base.next_id),
                    ..clip0.clone()
                },
            },
        ),
        (
            "lane kind change with content",
            Command::SetLane {
                folder: uid,
                lane: Lane {
                    kind: LaneKind::Rec,
                    ..base.folders[0].lanes[0].clone()
                },
            },
        ),
        (
            "audio lane kind change with content",
            Command::SetLane {
                folder: uid,
                lane: Lane {
                    kind: LaneKind::Video,
                    ..base.folders[0].lanes[1].clone()
                },
            },
        ),
        (
            "set unknown lane",
            Command::SetLane {
                folder: uid,
                lane: Lane::new(LaneId(9999), "x", LaneKind::Note),
            },
        ),
        (
            "set unknown cue",
            Command::SetCue {
                cue: Cue::trigger(CueId(9999), video, ms(0), "/a"),
            },
        ),
        (
            "set unknown clip",
            Command::SetClip {
                clip: AudioClip {
                    id: ClipId(9999),
                    ..clip0.clone()
                },
            },
        ),
        (
            "insert into unknown folder",
            Command::InsertCue {
                folder: FolderUid(9999),
                at: 0,
                cue: Cue::trigger(CueId(base.next_id), video, ms(0), "/a"),
            },
        ),
    ];
    for (what, command) in cases {
        let mut p = base.clone();
        let result = apply(&mut p, command.clone());
        assert!(result.is_err(), "{what} should have been rejected");
        assert_eq!(
            p, base,
            "{what}: the project changed although the edit failed"
        );
        // And through a Document: no history entry, still clean.
        let mut d = Document::new(base.clone());
        assert!(d.edit(what, command).is_err());
        assert_eq!(d.project(), &base, "{what} (document)");
        assert!(!d.can_undo(), "{what}: left an undo step");
        assert!(!d.is_dirty(), "{what}: marked dirty");
    }
    let _ = audio;
}

#[test]
fn a_batch_with_a_late_failure_rolls_back_every_kind_of_earlier_step() {
    let base = sample();
    let uid = base.folders[0].uid;
    let video = base.folders[0].lanes[0].id;
    let mut p = base.clone();
    let batch = Command::Batch(vec![
        Command::InsertLane {
            folder: uid,
            at: 0,
            lane: Lane::new(LaneId(base.next_id), "New", LaneKind::Note),
        },
        Command::InsertCue {
            folder: uid,
            at: 0,
            cue: Cue::trigger(CueId(base.next_id + 1), video, ms(5), "/a"),
        },
        Command::RemoveCue {
            cue: base.folders[0].cues[0].id,
        },
        Command::RemoveLane {
            folder: uid,
            lane: base.folders[0].lanes[1].id,
        },
        Command::SetFolderMeta {
            uid,
            meta: FolderMeta {
                name: "Changed".into(),
                ..base.folders[0].meta()
            },
        },
        Command::RemoveCue { cue: CueId(9999) }, // fails
    ]);
    assert!(apply(&mut p, batch).is_err());
    assert_eq!(p, base, "including the id counter");
}

#[test]
fn undo_refuses_during_a_drag_and_keeps_the_history_intact() {
    let mut d = doc();
    let uid = first_folder(&d);
    let meta = FolderMeta {
        name: "One".into(),
        ..d.project().folders[0].meta()
    };
    d.edit("rename", Command::SetFolderMeta { uid, meta })
        .unwrap();
    d.begin_gesture("drag");
    d.begin_gesture("nested start is ignored");
    assert!(matches!(d.undo(), Err(ProjectError::Rejected(_))));
    assert!(matches!(d.redo(), Err(ProjectError::Rejected(_))));
    d.cancel_gesture();
    assert!(d.can_undo(), "the earlier step is still there");
    d.undo().unwrap();
    assert_eq!(d.project().folders[0].name, "First song");
}

#[test]
fn undo_that_cannot_apply_keeps_its_step_so_the_user_can_retry() {
    // Make an undo impossible by tampering with the project behind the document's back.
    let mut d = doc();
    let lane = d.project().folders[0].lanes[0].id;
    let uid = first_folder(&d);
    let cue = Cue::trigger(CueId(d.project().next_id), lane, ms(5), "/a");
    let cue_id = cue.id;
    d.edit(
        "add",
        Command::InsertCue {
            folder: uid,
            at: 0,
            cue,
        },
    )
    .unwrap();
    // Replace the project with one that lacks the cue; the undo (RemoveCue) now fails.
    let mut other = d.project().clone();
    other.folders[0].cues.retain(|c| c.id != cue_id);
    let revision_before = d.revision();
    let mut broken = d.clone();
    broken.replace_project_keeping_history_for_test(other);
    let _ = revision_before;
    assert!(matches!(broken.undo(), Err(ProjectError::NotFound(_))));
    assert!(broken.can_undo(), "the step was put back");
}

#[test]
fn problems_in_other_folders_do_not_block_edits_in_this_one() {
    let mut p = sample();
    let second_uid = FolderUid(p.next_id);
    let mut second = Folder::new(second_uid, "SONG_2", "Second");
    second.color = "#00ff00".into();
    apply(
        &mut p,
        Command::InsertFolder {
            at: 1,
            folder: second,
        },
    )
    .unwrap();
    // Break the second folder directly, then edit the first.
    p.folders[1].color = "broken".into();
    let mut cue = p.folders[0].cues[0].clone();
    cue.name = "ok".into();
    assert!(apply(&mut p, Command::SetCue { cue }).is_ok());
}

#[test]
fn rename_to_an_invalid_folder_id_is_rejected() {
    let mut p = sample();
    let uid = p.folders[0].uid;
    let mut meta = p.folders[0].meta();
    meta.id = "no spaces allowed".into();
    assert!(matches!(
        apply(&mut p, Command::SetFolderMeta { uid, meta }),
        Err(ProjectError::Invalid(_))
    ));
    assert_eq!(p.folders[0].id, "SONG_1");
}
