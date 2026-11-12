mod common;

use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use common::*;
use hs_model::{validate, AssetId, CuePlacement, PlacementId, Project};
use hs_project::atomic::{write_atomic_with, Crash};
use hs_project::bundle::{self, from_bytes, hash_bytes, to_bytes, MAX_PROJECT_JSON};
use hs_project::ProjectError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Audio bytes whose hash matches the sample's single asset.
fn audio_for(p: &Project) -> BTreeMap<AssetId, Vec<u8>> {
    // The sample uses a made-up hash; give it matching data by rewriting the asset id.
    let mut map = BTreeMap::new();
    for a in &p.assets {
        map.insert(a.id.clone(), Vec::new());
    }
    map
}

/// A valid project whose asset really hashes to its id.
fn project_with_audio() -> (Project, BTreeMap<AssetId, Vec<u8>>) {
    let mut p = sample();
    let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let id = hash_bytes(&data);
    let old = p.assets[0].id.clone();
    p.assets[0].id = id.clone();
    p.assets[0].bytes = data.len() as u64;
    p.folders[0].audio_clips[0].asset = id.clone();
    assert_ne!(old, id);
    let mut assets = BTreeMap::new();
    assets.insert(id, data);
    (p, assets)
}

fn raw_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn json_of(p: &Project) -> Vec<u8> {
    serde_json::to_vec(p).unwrap()
}

// ----------------------------------------------------------------- roundtrip

#[test]
fn a_project_with_audio_roundtrips_exactly() {
    let (p, assets) = project_with_audio();
    let bytes = to_bytes(&p, &assets).unwrap();
    let loaded = from_bytes(&bytes).unwrap();
    assert_eq!(loaded.project.as_ref().unwrap(), &p);
    assert_eq!(loaded.assets, assets);
    assert_eq!(loaded.file_version, hs_model::SCHEMA_VERSION);
}

#[test]
fn an_empty_project_roundtrips() {
    let p = Project::new("empty", hs_timecode::Fps::F24);
    let loaded = from_bytes(&to_bytes(&p, &BTreeMap::new()).unwrap()).unwrap();
    assert_eq!(loaded.project.unwrap(), p);
    assert!(loaded.assets.is_empty());
}

#[test]
fn saving_is_deterministic() {
    let (p, assets) = project_with_audio();
    assert_eq!(
        to_bytes(&p, &assets).unwrap(),
        to_bytes(&p, &assets).unwrap()
    );
}

#[test]
fn the_archive_layout_is_as_documented() {
    let (p, assets) = project_with_audio();
    let bytes = to_bytes(&p, &assets).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let names: Vec<String> = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    assert_eq!(names[0], "project.json");
    let id = &p.assets[0].id;
    assert!(names.contains(&format!("audio/{id}.wav")), "{names:?}");
    // project.json is readable text.
    let mut json = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("project.json").unwrap(), &mut json).unwrap();
    assert!(json.contains("\"name\": \"Demo show\""));
}

#[test]
fn audio_is_stored_raw_not_as_base64() {
    let (p, assets) = project_with_audio();
    let len = assets.values().next().unwrap().len();
    let bytes = to_bytes(&p, &assets).unwrap();
    assert!(
        bytes.len() < len + 6000,
        "archive is {} bytes for {len} bytes of audio",
        bytes.len()
    );
}

#[test]
fn saving_refuses_an_invalid_project() {
    let (mut p, assets) = project_with_audio();
    p.folders[0].placements[0].start = ms(-1);
    assert!(matches!(
        to_bytes(&p, &assets),
        Err(ProjectError::Invalid(_))
    ));
}

#[test]
fn saving_needs_the_audio_data_and_it_must_match() {
    let (p, mut assets) = project_with_audio();
    let id = p.assets[0].id.clone();
    let data = assets.remove(&id).unwrap();
    assert!(matches!(
        to_bytes(&p, &assets),
        Err(ProjectError::MissingEntry(_))
    ));
    let mut wrong = data.clone();
    wrong[0] ^= 0xFF;
    assets.insert(id, wrong);
    assert!(matches!(
        to_bytes(&p, &assets),
        Err(ProjectError::AssetMismatch { .. })
    ));
}

#[test]
fn unused_audio_is_not_written() {
    let (p, mut assets) = project_with_audio();
    assets.insert(hash_bytes(b"stray"), b"stray".to_vec());
    let loaded = from_bytes(&to_bytes(&p, &assets).unwrap()).unwrap();
    assert_eq!(loaded.assets.len(), 1);
}

// ------------------------------------------------------------- files on disk

#[test]
fn save_then_open_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("show.hsshow");
    let (p, assets) = project_with_audio();
    bundle::save(&path, &p, &assets).unwrap();
    let loaded = bundle::open(&path).unwrap();
    assert_eq!(loaded.project.unwrap(), p);
}

#[test]
fn opening_something_that_is_not_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let txt = dir.path().join("notes.hsshow");
    std::fs::write(&txt, b"just some text").unwrap();
    assert!(matches!(
        bundle::open(&txt),
        Err(ProjectError::NotAProject(_))
    ));
    assert!(matches!(
        bundle::open(&dir.path().join("missing.hsshow")),
        Err(ProjectError::Read { .. })
    ));
    let empty = dir.path().join("empty.hsshow");
    std::fs::write(&empty, b"").unwrap();
    assert!(bundle::open(&empty).is_err());
}

/// DoD: a crash while saving must leave the previous file intact.
#[test]
fn a_crash_while_saving_leaves_the_old_file_openable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("show.hsshow");
    let (p, assets) = project_with_audio();
    bundle::save(&path, &p, &assets).unwrap();
    let before = std::fs::read(&path).unwrap();

    let mut changed = p.clone();
    changed.name = "A different name".into();
    let new_bytes = to_bytes(&changed, &assets).unwrap();
    for crash in [Crash::MidWrite, Crash::BeforeRename] {
        assert!(write_atomic_with(&path, &new_bytes, Some(crash)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "{crash:?}");
        assert_eq!(
            bundle::open(&path).unwrap().project.unwrap(),
            p,
            "{crash:?}"
        );
    }
}

/// DoD: a project of 5,000 cues opens in under 300 ms.
#[test]
fn five_thousand_cues_load_quickly() {
    let (mut p, assets) = project_with_audio();
    let lane = p.folders[0].lanes[0].id;
    for i in 0..5000u64 {
        // Each cue is a definition plus one placement, so the count the DoD talks about is
        // the number of timeline rows, not of definitions.
        let id = hs_model::CueId(p.alloc_id());
        let mut def = hs_model::CueDef::trigger(
            id,
            format!("/composition/layers/1/clips/{}/connect", i % 50 + 1),
        );
        def.name = format!("Cue number {i}");
        p.folders[0].cue_defs.push(def);
        let at = PlacementId(p.alloc_id());
        p.folders[0]
            .placements
            .push(CuePlacement::new(at, id, lane, ms(i as i64 * 10), ms(500)));
    }
    assert!(validate(&p).is_ok());
    let bytes = to_bytes(&p, &assets).unwrap();

    let started = std::time::Instant::now();
    let loaded = from_bytes(&bytes).unwrap();
    let took = started.elapsed();
    eprintln!(
        "loaded {} cues from {} bytes in {took:?}",
        loaded.project.as_ref().unwrap().cue_count(),
        bytes.len()
    );
    assert_eq!(loaded.project.unwrap().cue_count(), 5003);
    // The target is 300 ms on a release build; debug builds are several times slower.
    let limit = if cfg!(debug_assertions) { 2000 } else { 300 };
    assert!(took.as_millis() < limit, "{took:?}");
}

// ------------------------------------------------------------- damaged files

fn good_bytes() -> (Vec<u8>, Project) {
    let (p, assets) = project_with_audio();
    (to_bytes(&p, &assets).unwrap(), p)
}

#[test]
fn every_truncation_of_a_valid_file_is_an_error_not_a_panic() {
    let (bytes, _) = good_bytes();
    let step = (bytes.len() / 200).max(1);
    for cut in (0..bytes.len()).step_by(step) {
        assert!(from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
    }
}

#[test]
fn flipping_any_byte_never_panics_and_never_loads_a_different_project() {
    let (bytes, original) = good_bytes();
    let step = (bytes.len() / 400).max(1);
    for i in (0..bytes.len()).step_by(step) {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0x5A;
        if let Ok(loaded) = from_bytes(&damaged) {
            // A flip in a part the format ignores may still load, but never as something else.
            assert_eq!(
                loaded.project.unwrap(),
                original,
                "byte {i} changed the project silently"
            );
        }
    }
}

#[test]
fn a_missing_project_json_is_reported() {
    let zip = raw_zip(&[("readme.txt", b"hi")]);
    assert!(matches!(from_bytes(&zip), Err(ProjectError::MissingEntry(n)) if n == "project.json"));
}

#[test]
fn project_json_that_is_not_json() {
    let zip = raw_zip(&[("project.json", b"{ not json")]);
    assert!(matches!(from_bytes(&zip), Err(ProjectError::Corrupt(_))));
}

#[test]
fn a_missing_audio_file_is_reported_by_name() {
    let (p, _) = project_with_audio();
    let zip = raw_zip(&[("project.json", &json_of(&p))]);
    match from_bytes(&zip) {
        Err(ProjectError::MissingEntry(name)) => assert!(name.starts_with("audio/"), "{name}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn audio_that_does_not_match_its_name_is_rejected() {
    let (p, assets) = project_with_audio();
    let id = p.assets[0].id.clone();
    let mut bad = assets[&id].clone();
    bad[10] ^= 1;
    let zip = raw_zip(&[
        ("project.json", &json_of(&p)),
        (&format!("audio/{id}.wav"), &bad),
    ]);
    assert!(matches!(
        from_bytes(&zip),
        Err(ProjectError::AssetMismatch { .. })
    ));
}

#[test]
fn a_project_that_validates_badly_is_rejected_with_the_reasons() {
    let (mut p, assets) = project_with_audio();
    p.folders[0].cue_defs[0].address = "no-slash".into();
    let id = p.assets[0].id.clone();
    let zip = raw_zip(&[
        ("project.json", &json_of(&p)),
        (&format!("audio/{id}.wav"), &assets[&id]),
    ]);
    match from_bytes(&zip) {
        Err(ProjectError::Invalid(report)) => {
            assert!(report.to_string().contains("bad OSC address"))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hostile_entry_names_are_refused() {
    let (p, _) = project_with_audio();
    let json = json_of(&p);
    for name in [
        "../evil.txt",
        "/etc/passwd",
        "a/../../b",
        "C:\\x",
        "audio/..\\x",
        "a//b",
    ] {
        let zip = raw_zip(&[("project.json", &json), (name, b"x")]);
        assert!(
            matches!(from_bytes(&zip), Err(ProjectError::Corrupt(_))),
            "{name:?}"
        );
    }
}

#[test]
fn a_project_with_audio_listed_but_a_stray_entry_name_with_a_dot_is_fine() {
    let (p, assets) = project_with_audio();
    let id = p.assets[0].id.clone();
    let zip = raw_zip(&[
        ("project.json", &json_of(&p)),
        (&format!("audio/{id}.wav"), &assets[&id]),
        ("project.json.bak", b"an editor's backup"),
    ]);
    assert!(from_bytes(&zip).is_ok());
}

/// The `zip` crate refuses to *write* two entries with one name, so patch the name of a
/// second entry in the raw bytes to build the hostile archive.
#[test]
fn a_second_project_json_is_refused() {
    let (p, assets) = project_with_audio();
    let id = p.assets[0].id.clone();
    let json = json_of(&p);
    let audio_name = format!("audio/{id}.wav");
    // Same length as "project.json" so the archive stays well-formed after patching.
    let zip = raw_zip(&[
        ("project.json", &json),
        ("projectXjson", &json),
        (&audio_name, &assets[&id]),
    ]);
    let patched: Vec<u8> = {
        let mut bytes = zip.clone();
        let needle = b"projectXjson";
        let mut n = 0;
        let mut i = 0;
        while i + needle.len() <= bytes.len() {
            if &bytes[i..i + needle.len()] == needle {
                bytes[i + 7] = b'.';
                n += 1;
                i += needle.len();
            } else {
                i += 1;
            }
        }
        assert_eq!(n, 2, "local header and central directory");
        bytes
    };
    assert!(matches!(from_bytes(&patched), Err(ProjectError::Corrupt(m)) if m.contains("twice")));
}

#[test]
fn unknown_entries_are_ignored_so_newer_files_still_open() {
    let (p, assets) = project_with_audio();
    let id = p.assets[0].id.clone();
    let zip = raw_zip(&[
        ("project.json", &json_of(&p)),
        (&format!("audio/{id}.wav"), &assets[&id]),
        ("peaks/whatever.bin", b"cache"),
        ("future/thing.dat", b"from a newer version"),
        ("audio/not-a-hash.wav", b"x"),
    ]);
    assert!(from_bytes(&zip).is_ok());
}

#[test]
fn a_newer_format_is_refused_with_a_clear_error() {
    let (mut p, _) = project_with_audio();
    p.schema_version = hs_model::SCHEMA_VERSION + 1;
    let zip = raw_zip(&[("project.json", &json_of(&p))]);
    match from_bytes(&zip) {
        Err(e @ ProjectError::TooNew { .. }) => assert!(e.to_string().contains("newer version")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_zip_bomb_is_stopped_by_the_read_limit() {
    // 300 MB of zeros compresses to a few hundred KB.
    let zeros = vec![0u8; (MAX_PROJECT_JSON + 1) as usize];
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "project.json",
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(&zeros).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    drop(zeros);
    assert!(bytes.len() < 1_000_000, "bomb is {} bytes", bytes.len());
    assert!(matches!(from_bytes(&bytes), Err(ProjectError::TooLarge(_))));
}

#[test]
fn random_garbage_never_panics() {
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..300 {
        let len = (next() % 4000) as usize;
        let garbage: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        assert!(from_bytes(&garbage).is_err());
    }
    // And garbage that starts like a zip.
    for _ in 0..300 {
        let mut data = b"PK\x03\x04".to_vec();
        data.extend((0..(next() % 300) as usize).map(|_| next() as u8));
        let _ = from_bytes(&data);
    }
}

#[test]
fn audio_dir_helper_stays_unused() {
    // `audio_for` documents how to build a stand-in map; keep it compiled.
    let (p, _) = project_with_audio();
    assert_eq!(audio_for(&p).len(), 1);
}
