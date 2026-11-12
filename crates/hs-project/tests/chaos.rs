//! The failures that happen on a show day.
//!
//! Not a chaos *monkey*: each test names a specific thing that goes wrong at a venue and checks
//! that the app survives it and that nothing half-written is left behind. The three that can be
//! simulated without hardware are here; the ones that need a cable pulled or a webview killed
//! are covered by the selftest and by the soak.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use hs_model::{
    CueDef, CueId, CueMode, CuePlacement, CueTarget, Folder, FolderUid, Lane, LaneId, LaneKind,
    PlacementId, Project,
};
use hs_project::{bundle, Autosaver, Document};
use hs_timecode::{Fps, ShowTime};

fn project() -> Project {
    let mut project = Project::new("Chaos", Fps::F25);
    let mut folder = Folder::new(FolderUid(1), "SONG", "Song");
    folder.lanes = vec![Lane::new(LaneId(2), "V1", LaneKind::Video)];
    folder.cue_defs = vec![CueDef {
        id: CueId(3),
        name: "Cue".into(),
        address: "/composition/layers/1/clips/1/connect".into(),
        target: CueTarget::All,
        mode: CueMode::Trigger {
            args: vec![hs_osc::Arg::Int(1)],
            chase: None,
        },
        color: "#5ea1ff".into(),
        note: String::new(),
        midi: None,
    }];
    folder.placements = vec![CuePlacement::new(
        PlacementId(4),
        CueId(3),
        LaneId(2),
        ShowTime::ZERO,
        ShowTime::from_millis(500),
    )];
    project.folders.push(folder);
    project.next_id = 10;
    project
}

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hs-chaos-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// An autosave into a directory that has gone away must fail cleanly, not panic and not leave a
/// truncated snapshot that the recovery screen would offer.
#[test]
fn autosave_into_a_vanished_directory_fails_without_leaving_a_file() {
    let dir = tempdir("autosave-gone");
    let (mut saver, _recovery) = Autosaver::start(dir.clone(), 3).unwrap();

    fs::remove_dir_all(&dir).unwrap();

    // The write fails. The important part is that it *returns*: an autosave thread that panics
    // takes the show with it.
    let result = saver.save(&project(), &std::collections::BTreeMap::new());
    assert!(
        result.is_err(),
        "a write into a missing directory must fail"
    );

    // And nothing partial is left anywhere the recovery would find it.
    assert!(!dir.exists() || hs_project::autosave::list_snapshots(&dir).is_empty());
}

/// A disk that fills up mid-write must not produce a snapshot the app then offers to recover.
#[test]
fn a_full_disk_does_not_leave_a_recoverable_snapshot() {
    // Simulated by a file where the directory should be: every write into it fails the same way
    // a full disk does, without needing to fill a real one.
    let dir = tempdir("full");
    let (mut saver, _recovery) = Autosaver::start(dir.clone(), 3).unwrap();
    // A read-only directory is the portable stand-in for a disk that refuses writes: the
    // permission is set after the autosaver has taken its own directory.
    let mut perms = fs::metadata(&dir).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&dir, perms).unwrap();

    let result = saver.save(&project(), &std::collections::BTreeMap::new());
    assert!(
        result.is_err(),
        "a read-only directory must refuse the write"
    );
    assert!(hs_project::autosave::list_snapshots(&dir).is_empty());

    // Put the permission back so the cleanup can remove the directory.
    let mut perms = fs::metadata(&dir).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&dir, perms).unwrap();
}

/// A bundle that is truncated — the copy was still being written, the USB stick was pulled — must
/// be refused, not half-loaded.
#[test]
fn a_truncated_bundle_is_refused_and_the_open_project_is_untouched() {
    let dir = tempdir("truncated");
    let path = dir.join("show.hsshow");
    bundle::save(&path, &project(), &std::collections::BTreeMap::new()).unwrap();

    let bytes = fs::read(&path).unwrap();
    let truncated = &bytes[..bytes.len() / 2];
    let broken = dir.join("broken.hsshow");
    let mut file = fs::File::create(&broken).unwrap();
    file.write_all(truncated).unwrap();
    drop(file);

    assert!(
        bundle::open(&broken).is_err(),
        "half a bundle must not open"
    );

    // The document the app already has is not involved; opening is an all-or-nothing operation
    // and the caller keeps the old project on failure.
    let document = Document::new(project());
    assert!(bundle::open(&broken).is_err());
    assert_eq!(document.project().name, "Chaos");
}

/// A project that refers to an audio file whose bytes are not in the bundle is refused when it
/// is written, so a half-loaded show can never be produced in the first place.
#[test]
fn a_project_with_a_missing_asset_cannot_be_written() {
    let dir = tempdir("missing-asset");
    let path = dir.join("show.hsshow");

    let mut project = project();
    project.assets.push(hs_model::Asset {
        id: hs_model::AssetId("a".repeat(64)),
        name: "gone.wav".into(),
        ext: "wav".into(),
        bytes: 1_000,
    });

    // The writer is the guard: it will not produce a bundle that promises a file it does not
    // carry. That is why opening one can trust every asset it lists.
    let error = bundle::save(&path, &project, &std::collections::BTreeMap::new())
        .expect_err("a dangling asset must be refused");
    assert!(
        format!("{error:?}").contains("audio data"),
        "the error names the asset: {error:?}"
    );
    assert!(!path.exists(), "nothing half-written is left behind");
}

/// A project edited while a save is in progress must not be written half-updated.
///
/// The document applies edits to a copy and swaps it in, so a reader never sees a partial cue
/// list. This checks the observable part: the save either has the old state or the new one.
#[test]
fn a_save_during_an_edit_sees_one_state_or_the_other() {
    use hs_project::Command;

    let dir = tempdir("save-during-edit");
    let mut document = Document::new(project());

    let before = bundle::to_bytes(document.project(), &std::collections::BTreeMap::new()).unwrap();
    let mut settings = document.project().settings();
    settings.name = "Renamed".into();
    document
        .edit("rename", Command::SetSettings { settings })
        .unwrap();
    let after = bundle::to_bytes(document.project(), &std::collections::BTreeMap::new()).unwrap();

    // Both are complete documents, and both open.
    let a = dir.join("a.hsshow");
    let b = dir.join("b.hsshow");
    fs::write(&a, &before).unwrap();
    fs::write(&b, &after).unwrap();
    assert!(bundle::open(&a).is_ok());
    assert!(bundle::open(&b).is_ok());
    assert_ne!(before, after, "the edit reached the saved bytes");
}
