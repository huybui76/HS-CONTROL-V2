mod common;

use std::collections::BTreeMap;
use std::fs;

use common::*;
use hs_project::autosave::{list_snapshots, Autosaver, Recovery};
use hs_project::bundle;

fn no_audio() -> BTreeMap<hs_model::AssetId, Vec<u8>> {
    BTreeMap::new()
}

/// A project without audio assets, so no audio bytes are needed to save it.
fn small() -> hs_model::Project {
    let mut p = sample();
    p.assets.clear();
    p.folders[0].audio_clips.clear();
    p
}

#[test]
fn a_first_run_is_clean_and_takes_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let (saver, recovery) = Autosaver::start(dir.path(), 5).unwrap();
    assert_eq!(recovery, Recovery::Clean);
    assert!(dir.path().join("session.lock").exists());
    assert_eq!(saver.dir(), dir.path());
    saver.finish();
    assert!(
        !dir.path().join("session.lock").exists(),
        "a clean exit removes the lock"
    );
}

#[test]
fn saving_writes_openable_copies_and_keeps_only_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let (mut saver, _) = Autosaver::start(dir.path(), 3).unwrap();
    let mut p = small();
    for i in 0..8 {
        p.name = format!("version {i}");
        saver.save(&p, &no_audio()).unwrap();
    }
    let snaps = list_snapshots(dir.path());
    assert_eq!(snaps.len(), 3);
    assert!(
        snaps.windows(2).all(|w| w[0].sequence > w[1].sequence),
        "newest first"
    );
    let newest = bundle::open(&snaps[0].path).unwrap().project.unwrap();
    assert_eq!(newest.name, "version 7");
    let oldest_kept = bundle::open(&snaps[2].path).unwrap().project.unwrap();
    assert_eq!(oldest_kept.name, "version 5");
}

/// DoD: a run that did not exit cleanly is detected and the newest copy is offered.
#[test]
fn a_crash_is_detected_on_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (mut saver, _) = Autosaver::start(dir.path(), 5).unwrap();
        let mut p = small();
        p.name = "before the crash".into();
        saver.save(&p, &no_audio()).unwrap();
        // Simulate a crash: the process dies without running `finish` or `Drop`.
        std::mem::forget(saver);
    }
    // The lock names a process that is no longer ours: pretend it died long ago.
    fs::write(dir.path().join("session.lock"), "4000000").unwrap();

    let (saver2, recovery) = Autosaver::start(dir.path(), 5).unwrap();
    match recovery {
        Recovery::Crashed { snapshots } => {
            assert_eq!(snapshots.len(), 1);
            let p = bundle::open(&snapshots[0].path).unwrap().project.unwrap();
            assert_eq!(p.name, "before the crash");
        }
        other => panic!("expected a crash, got {other:?}"),
    }
    // The new run takes over the lock and carries on numbering after the old copies.
    let mut saver2 = saver2;
    let path = saver2.save(&small(), &no_audio()).unwrap();
    assert!(path.file_name().unwrap().to_string_lossy().contains("-2."));
}

#[test]
fn an_unreadable_lock_file_counts_as_a_crash_not_a_running_instance() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("session.lock"), "not a number").unwrap();
    let (_saver, recovery) = Autosaver::start(dir.path(), 5).unwrap();
    assert!(matches!(recovery, Recovery::Crashed { .. }));
}

#[test]
fn a_live_other_process_is_reported_and_its_lock_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    // PID 1 (init/launchd) is always alive on Unix and not ours.
    #[cfg(unix)]
    {
        fs::write(dir.path().join("session.lock"), "1").unwrap();
        let (saver, recovery) = Autosaver::start(dir.path(), 5).unwrap();
        assert_eq!(recovery, Recovery::OtherInstanceRunning { pid: 1 });
        drop(saver);
        assert!(
            dir.path().join("session.lock").exists(),
            "we must not delete another instance's lock"
        );
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[test]
fn our_own_pid_in_the_lock_is_a_leftover_not_another_instance() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("session.lock"),
        std::process::id().to_string(),
    )
    .unwrap();
    let (_s, recovery) = Autosaver::start(dir.path(), 5).unwrap();
    assert!(matches!(recovery, Recovery::Crashed { .. }));
}

#[test]
fn leftover_temporary_files_are_cleaned_up_at_start() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join(".autosave-1-1.hsshow.123.0.tmp"),
        b"half a file",
    )
    .unwrap();
    let (_s, _) = Autosaver::start(dir.path(), 5).unwrap();
    assert!(!dir.path().join(".autosave-1-1.hsshow.123.0.tmp").exists());
}

#[test]
fn damaged_autosaves_are_listed_but_fail_to_open_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("autosave-100-9.hsshow"), b"garbage").unwrap();
    let snaps = list_snapshots(dir.path());
    assert_eq!(snaps.len(), 1);
    assert!(bundle::open(&snaps[0].path).is_err());
    // Unrelated files are not mistaken for autosaves.
    fs::write(dir.path().join("notes.txt"), b"x").unwrap();
    fs::write(dir.path().join("autosave-abc.hsshow"), b"x").unwrap();
    assert_eq!(list_snapshots(dir.path()).len(), 1);
    assert!(list_snapshots(&dir.path().join("missing")).is_empty());
}

#[test]
fn discard_all_removes_the_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (mut saver, _) = Autosaver::start(dir.path(), 5).unwrap();
    saver.save(&small(), &no_audio()).unwrap();
    saver.save(&small(), &no_audio()).unwrap();
    assert_eq!(list_snapshots(dir.path()).len(), 2);
    saver.discard_all();
    assert!(list_snapshots(dir.path()).is_empty());
}

#[test]
fn saving_an_invalid_project_does_not_write_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (mut saver, _) = Autosaver::start(dir.path(), 5).unwrap();
    let mut p = small();
    p.folders[0].placements[0].start = ms(-1);
    assert!(saver.save(&p, &no_audio()).is_err());
    assert!(list_snapshots(dir.path()).is_empty());
}

#[test]
fn the_directory_is_created_if_missing() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    let (_s, recovery) = Autosaver::start(&nested, 5).unwrap();
    assert_eq!(recovery, Recovery::Clean);
    assert!(nested.is_dir());
}

#[test]
fn a_keep_of_zero_still_keeps_one() {
    let dir = tempfile::tempdir().unwrap();
    let (mut saver, _) = Autosaver::start(dir.path(), 0).unwrap();
    saver.save(&small(), &no_audio()).unwrap();
    saver.save(&small(), &no_audio()).unwrap();
    assert_eq!(list_snapshots(dir.path()).len(), 1);
}
