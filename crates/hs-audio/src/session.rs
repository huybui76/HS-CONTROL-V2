//! From a project folder to a playable plan.
//!
//! The model stores clips in show time with trim points, gain, fades and mute; the mixer
//! wants frames. This is the one place that bridges them, so the conversion exists once and
//! is tested against the model's own rules.

use std::sync::Arc;

use hs_model::{Folder, LaneKind};
use hs_timecode::ShowTime;

use crate::decode::DecodedAudio;
use crate::library::Library;
use crate::mix::{Clip, ClipSpec, Plan};

/// What could not be turned into sound.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlanReport {
    /// Clips skipped, with why. They play silence; the UI shows this.
    pub skipped: Vec<(u64, String)>,
}

/// Build the plan for one folder at the device's rate and channel count.
///
/// A clip is skipped (and reported) when its asset is missing or failed to decode, when it
/// is on a lane that is not an audio lane, or when it would play nothing.
pub fn plan_for_folder(
    folder: &Folder,
    library: &mut Library,
    rate: u32,
    channels: usize,
) -> (Plan, PlanReport) {
    let mut report = PlanReport::default();
    let mut clips = Vec::new();

    for clip in &folder.audio_clips {
        // Lane must exist and be an audio lane.
        match folder.lane(clip.lane) {
            None => {
                report
                    .skipped
                    .push((clip.id.0, "lane does not exist".into()));
                continue;
            }
            Some(lane) if lane.kind != LaneKind::Audio => {
                report
                    .skipped
                    .push((clip.id.0, "lane is not an audio lane".into()));
                continue;
            }
            Some(_) => {}
        }
        // `get_at` resamples on demand when the device rate changed after loading.
        let Some(audio) = library.get_at(&clip.asset, rate) else {
            report
                .skipped
                .push((clip.id.0, format!("audio {} is not loaded", clip.asset)));
            continue;
        };

        let spec = ClipSpec {
            start: clip.start,
            trim_in: clip.trim_in,
            trim_out: clip.trim_out,
            gain_db: clip.gain_db,
            fade_in: clip.fade_in,
            fade_out: clip.fade_out,
            muted: false,
        };
        match Clip::build(Arc::clone(&audio), rate, &spec) {
            Some(built) => {
                let mut built = built;
                built.muted = false;
                clips.push(built);
            }
            None => report
                .skipped
                .push((clip.id.0, "plays nothing (empty or out of range)".into())),
        }
    }
    (Plan::new(rate, channels, clips), report)
}

/// Mute state for a plan: muted when the transport is stopped, or when the folder is in
/// the past. Cheap enough to call on every transport change.
pub fn plan_muted(plan: Plan, muted: bool) -> Plan {
    if muted {
        plan.muted()
    } else {
        plan
    }
}

/// Where playback must start to be in sync at `position`: the plan is rendered from this
/// frame, and the device's buffered audio is accounted for by the caller.
pub fn frame_at(position: ShowTime, rate: u32) -> i64 {
    crate::mix::frame_of(position, rate)
}

/// Last show time at which some clip on the folder can still be heard. Uses the trim end
/// when known, otherwise the length of the file (which the caller must supply).
pub fn plan_end(
    folder: &Folder,
    frames_of: impl Fn(&hs_model::AssetId) -> Option<usize>,
    rate: u32,
) -> ShowTime {
    folder
        .audio_clips
        .iter()
        .filter_map(|c| {
            let end = match c.trim_out {
                Some(end) => end,
                None => {
                    let frames = frames_of(&c.asset)?;
                    let frames = i128::try_from(frames).unwrap_or(i128::MAX);
                    let nanos = frames * 1_000_000_000 / i128::from(rate.max(1));
                    ShowTime::from_nanos(i64::try_from(nanos).unwrap_or(i64::MAX))
                }
            };
            Some(c.start.saturating_add(end.saturating_sub(c.trim_in)))
        })
        .max()
        .unwrap_or(ShowTime::ZERO)
}

/// Frames decoded for one asset, for the UI's memory display.
pub fn asset_frames(audio: &DecodedAudio) -> usize {
    audio.frames()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hs_model::{
        AudioClip, CueDef, CuePlacement, Folder as ModelFolder, FolderUid, Lane, LaneId, Project,
    };

    fn ms(v: i64) -> ShowTime {
        ShowTime::from_millis(v)
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// A folder with an audio lane, a video lane and one clip.
    fn folder() -> (ModelFolder, LaneId, LaneId) {
        let mut f = ModelFolder::new(FolderUid(1), "S", "Song");
        let audio = LaneId(2);
        let video = LaneId(3);
        f.lanes.push(Lane::new(audio, "A1", LaneKind::Audio));
        f.lanes.push(Lane::new(video, "V1", LaneKind::Video));
        f.audio_clips.push(AudioClip {
            id: hs_model::ClipId(4),
            lane: audio,
            asset: hs_model::AssetId(A.into()),
            start: ms(1000),
            trim_in: ms(500),
            trim_out: Some(ms(2500)),
            gain_db: -6.0,
            fade_in: ms(100),
            fade_out: ms(200),
        });
        (f, audio, video)
    }

    fn library_with(rate: u32, frames: usize) -> Library {
        let mut lib = Library::new(rate);
        let samples: Vec<f32> = (0..frames * 2)
            .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
            .collect();
        let bytes = crate::decode::wav_f32(rate, 2, &samples);
        lib.insert(hs_model::AssetId(A.into()), &bytes, "a.wav", "wav", None)
            .unwrap();
        lib
    }

    #[test]
    fn a_clip_from_the_model_becomes_the_same_frames() {
        let (f, audio_lane, _) = folder();
        let mut lib = library_with(48_000, 48_000 * 4);
        let (plan, report) = plan_for_folder(&f, &mut lib, 48_000, 2);
        assert!(report.skipped.is_empty(), "{report:?}");
        assert_eq!(plan.clips.len(), 1);
        let c = &plan.clips[0];
        assert_eq!(c.start, 48_000, "1 s in");
        assert_eq!(c.src_start, 24_000, "trim in 500 ms");
        assert_eq!(c.len, 96_000, "2 s of source");
        assert!((c.gain - 10f32.powf(-6.0 / 20.0)).abs() < 1e-5);
        assert_eq!((c.fade_in, c.fade_out), (4800, 9600));
        assert_eq!(plan.rate, 48_000);
        assert_eq!(plan.channels, 2);
        assert_eq!(audio_lane, f.audio_clips[0].lane);
    }

    #[test]
    fn a_missing_asset_is_skipped_and_reported() {
        let (f, _, _) = folder();
        let mut empty = Library::new(48_000);
        let (plan, report) = plan_for_folder(&f, &mut empty, 48_000, 2);
        assert!(plan.clips.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert!(
            report.skipped[0].1.contains("not loaded"),
            "{}",
            report.skipped[0].1
        );
    }

    #[test]
    fn a_clip_on_the_wrong_lane_is_reported() {
        let (mut f, _, video) = folder();
        f.audio_clips[0].lane = video;
        let (plan, report) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert!(plan.clips.is_empty());
        assert!(report.skipped[0].1.contains("not an audio lane"));
    }

    #[test]
    fn a_clip_on_a_missing_lane_is_reported() {
        let (mut f, _, _) = folder();
        f.audio_clips[0].lane = LaneId(999);
        let (_, report) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert!(report.skipped[0].1.contains("does not exist"));
    }

    #[test]
    fn a_clip_trimmed_past_the_file_is_reported() {
        let (mut f, _, _) = folder();
        // The library file is only 1 s long; trim from 30 s.
        f.audio_clips[0].trim_in = ms(30_000);
        let (plan, report) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert!(plan.clips.is_empty());
        assert!(report.skipped[0].1.contains("plays nothing"));
    }

    #[test]
    fn a_clip_with_no_trim_out_plays_to_the_end_of_the_file() {
        let (mut f, _, _) = folder();
        f.audio_clips[0].trim_in = ms(0);
        f.audio_clips[0].trim_out = None;
        let (plan, _) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert_eq!(plan.clips[0].len, 48_000);
    }

    #[test]
    fn several_clips_on_one_lane_all_play() {
        let (mut f, audio, _) = folder();
        let mut second = f.audio_clips[0].clone();
        second.id = hs_model::ClipId(5);
        second.start = ms(5000);
        f.audio_clips.push(second);
        let _ = audio;
        let (plan, _) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert_eq!(plan.clips.len(), 2);
        assert!(plan.clips[0].start < plan.clips[1].start);
    }

    #[test]
    fn the_plan_follows_the_device_rate_and_channel_count() {
        let (mut f, _, _) = folder();
        f.audio_clips[0].trim_out = None;
        let mut lib = library_with(48_000, 48_000);
        for (rate, channels) in [(44_100u32, 1usize), (48_000, 2), (96_000, 2)] {
            let (plan, report) = plan_for_folder(&f, &mut lib, rate, channels);
            assert!(report.skipped.is_empty(), "{rate}: {report:?}");
            assert_eq!((plan.rate, plan.channels), (rate, channels));
            // A one-second file with 500 ms trimmed in leaves 500 ms to play, at whatever
            // rate the plan runs: half a second of frames.
            assert_eq!(plan.clips[0].len, rate as usize / 2, "{rate}");
        }
    }

    #[test]
    fn muting_a_plan_makes_every_clip_silent() {
        let (f, _, _) = folder();
        let (plan, _) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        let muted = plan_muted(plan.clone(), true);
        assert!(muted.clips.iter().all(|c| c.muted));
        let open = plan_muted(plan, false);
        assert!(open.clips.iter().all(|c| !c.muted));
    }

    #[test]
    fn frame_at_matches_the_mixer() {
        assert_eq!(frame_at(ms(1000), 48_000), 48_000);
        assert_eq!(frame_at(ShowTime::ZERO, 48_000), 0);
        assert_eq!(frame_at(ms(1000), 0), 0);
    }

    #[test]
    fn a_project_with_no_audio_gives_an_empty_plan() {
        let p = Project::new("silent", hs_timecode::Fps::F25);
        let f = ModelFolder::new(FolderUid(1), "S", "Song");
        let _ = p;
        let (plan, report) = plan_for_folder(&f, &mut Library::new(48_000), 48_000, 2);
        assert!(plan.clips.is_empty());
        assert!(report.skipped.is_empty());
        assert_eq!(plan_end(&f, |_| None, 48_000), ShowTime::ZERO);
        assert_eq!(plan_end(&f, |_| Some(48_000), 96_000), ShowTime::ZERO);
    }

    #[test]
    fn cues_do_not_affect_the_audio_plan() {
        let (mut f, audio, _) = folder();
        f.cue_defs.push(CueDef::trigger(hs_model::CueId(9), "/a"));
        f.placements.push(CuePlacement::new(
            hs_model::PlacementId(10),
            hs_model::CueId(9),
            audio,
            ms(0),
            ms(1000),
        ));
        let (plan, report) = plan_for_folder(&f, &mut library_with(48_000, 48_000), 48_000, 2);
        assert_eq!(plan.clips.len(), 1, "cues are the scheduler's job");
        assert!(report.skipped.is_empty());
    }

    #[test]
    fn asset_frames_is_the_frame_count() {
        let lib = library_with(48_000, 1234);
        assert_eq!(
            asset_frames(lib.get(&hs_model::AssetId(A.into())).unwrap()),
            1234
        );
    }
}
