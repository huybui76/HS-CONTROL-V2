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
///
/// Each cue is one definition plus one placement, which is the shape a v1 show takes after
/// the upgrade. `cue_defs[i]` and `placements[i]` line up, and the placement ids are the
/// highest in the project, so the existing id expectations hold.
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
    f.cue_defs.push(CueDef {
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
        ..CueDef::trigger(trig, "/composition/layers/1/clips/2/connect")
    });
    let piano = CueId(p.alloc_id());
    f.cue_defs.push(CueDef {
        mode: CueMode::Piano {
            on: vec![Arg::Int(1)],
            off: vec![Arg::Int(0)],
        },
        target: CueTarget::Only(vec!["resolume".into()]),
        ..CueDef::trigger(piano, "/composition/layers/2/clips/1/connect")
    });
    let fader = CueId(p.alloc_id());
    f.cue_defs.push(CueDef {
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
        color: "#3dffa0".into(),
        note: "fade in".into(),
        ..CueDef::trigger(fader, "/composition/layers/2/video/opacity")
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

    for (cue, lane, start, dur) in [
        (trig, v1, ms(1000), ms(4000)),
        (piano, v1, ms(6000), ms(1000)),
        (fader, rec, ms(8000), ms(2000)),
    ] {
        let id = PlacementId(p.alloc_id());
        f.placements
            .push(CuePlacement::new(id, cue, lane, start, dur));
    }

    p.folders.push(f);
    p
}

pub fn first_cue_mut(p: &mut Project) -> &mut CueDef {
    &mut p.folders[0].cue_defs[0]
}

pub fn first_placement_mut(p: &mut Project) -> &mut CuePlacement {
    &mut p.folders[0].placements[0]
}

// ---------------------------------------------------------------- test cues

/// The pre-split shape of a cue, for the tests.
///
/// A v1 cue was one record holding both the reusable half and its single position. Tests are
/// written in those terms because that is the mental model of a cue list, and
/// [`LegacyCue::split`] turns one into the pair the model now stores. Existing tests keep
/// reading `cue.start` or `cue.name` without having to care which side owns it.
#[derive(Debug, Clone, PartialEq)]
pub struct LegacyCue {
    pub id: CueId,
    pub lane: LaneId,
    pub name: String,
    pub start: ShowTime,
    pub dur: ShowTime,
    pub muted: bool,
    pub address: String,
    pub target: CueTarget,
    pub mode: CueMode,
    pub color: String,
    pub note: String,
    pub midi: Option<MidiBinding>,
}

impl LegacyCue {
    /// A Trigger sending `1` to `address`.
    pub fn trigger(id: CueId, lane: LaneId, start: ShowTime, address: impl Into<String>) -> Self {
        Self {
            id,
            lane,
            name: String::new(),
            start,
            dur: ShowTime::from_secs(1),
            muted: false,
            address: address.into(),
            target: CueTarget::All,
            mode: CueMode::Trigger {
                args: vec![Arg::Int(1)],
                chase: None,
            },
            color: DEFAULT_COLOR.to_owned(),
            note: String::new(),
            midi: None,
        }
    }

    pub fn def(&self) -> CueDef {
        CueDef {
            id: self.id,
            name: self.name.clone(),
            address: self.address.clone(),
            target: self.target.clone(),
            mode: self.mode.clone(),
            color: self.color.clone(),
            note: self.note.clone(),
            midi: self.midi,
        }
    }

    pub fn placement(&self, id: PlacementId) -> CuePlacement {
        CuePlacement {
            id,
            cue: self.id,
            lane: self.lane,
            start: self.start,
            dur: self.dur,
            muted: self.muted,
        }
    }
}
