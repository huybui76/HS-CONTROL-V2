#![allow(dead_code)]

use hs_model::*;
use hs_osc::Arg;
use hs_timecode::{Fps, ShowTime};

pub const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub fn ms(v: i64) -> ShowTime {
    ShowTime::from_millis(v)
}

/// A small but complete project: every cue mode, every lane kind, an audio clip, outputs.
pub fn sample() -> Project {
    let mut p = Project::new("Demo show", Fps::F25);
    p.outputs = vec![
        Output::new("resolume", "Resolume", "127.0.0.1", 7001),
        Output {
            latency_offset_ms: 12,
            ..Output::new("lights", "Lights", "192.168.1.50", 9000)
        },
    ];
    p.assets = vec![Asset {
        id: AssetId(SHA_A.into()),
        name: "TEST SOUND.wav".into(),
        ext: "wav".into(),
        bytes: 314_159,
    }];
    p.remote.enabled = true;
    p.remote.pin = Some("1234".into());
    p.lan.name = "Main".into();

    let folder_uid = FolderUid(p.alloc_id());
    let mut f = Folder::new(folder_uid, "SONG_1", "First song");
    f.offset = ShowTime::from_secs(3600);

    let v1 = LaneId(p.alloc_id());
    let a1 = LaneId(p.alloc_id());
    let rec = LaneId(p.alloc_id());
    f.lanes = vec![
        Lane::new(v1, "V1", LaneKind::Video),
        Lane::new(a1, "A1", LaneKind::Audio),
        Lane::new(rec, "R1", LaneKind::Rec),
    ];

    let trig = CueId(p.alloc_id());
    f.cues.push(Cue {
        name: "Intro".into(),
        mode: CueMode::Trigger {
            args: vec![Arg::Int(1)],
            chase: Some(Chase {
                video_duration: ms(4000),
            }),
        },
        midi: Some(MidiBinding {
            channel: 0,
            kind: MidiKind::Note,
            number: 26,
        }),
        dur: ms(4000),
        ..Cue::trigger(trig, v1, ms(1000), "/composition/layers/1/clips/2/connect")
    });
    let piano = CueId(p.alloc_id());
    f.cues.push(Cue {
        mode: CueMode::Piano {
            on: vec![Arg::Int(1)],
            off: vec![Arg::Int(0)],
        },
        target: CueTarget::Only(vec!["resolume".into()]),
        ..Cue::trigger(piano, v1, ms(6000), "/composition/layers/2/clips/1/connect")
    });
    let fader = CueId(p.alloc_id());
    f.cues.push(Cue {
        mode: CueMode::Float {
            keys: vec![
                Keyframe {
                    at: ms(0),
                    value: 0.0,
                },
                Keyframe {
                    at: ms(2000),
                    value: 1.0,
                },
            ],
            interp: Interp::Ease,
        },
        dur: ms(2000),
        color: "#3dffa0".into(),
        note: "fade in".into(),
        ..Cue::trigger(fader, rec, ms(8000), "/composition/layers/2/video/opacity")
    });

    let clip = ClipId(p.alloc_id());
    f.audio_clips.push(AudioClip {
        id: clip,
        lane: a1,
        asset: AssetId(SHA_A.into()),
        start: ms(0),
        trim_in: ms(0),
        trim_out: Some(ms(30_000)),
        gain_db: -3.0,
        fade_in: ms(100),
        fade_out: ms(500),
    });
    let marker = MarkerId(p.alloc_id());
    f.markers.push(Marker {
        id: marker,
        at: ms(5000),
        name: "Verse".into(),
    });

    p.folders.push(f);
    p
}

pub fn first_cue_mut(p: &mut Project) -> &mut Cue {
    &mut p.folders[0].cues[0]
}
