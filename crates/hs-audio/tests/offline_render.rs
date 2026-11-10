//! Rendering checks that need no audio device: the DoD timing claims are verified by
//! rendering exactly as the callback does and looking at the samples.

use std::sync::Arc;

use hs_audio::decode::{decode, wav_f32, DecodedAudio, Source};
use hs_audio::mix::{frame_of, mix, time_of, Clip, ClipSpec, Plan};
use hs_timecode::ShowTime;

const RATE: u32 = 48_000;

fn ms(v: i64) -> ShowTime {
    ShowTime::from_millis(v)
}

/// A click track: a single full-scale sample every `every_ms`, silence elsewhere.
fn click_track(every_ms: i64, total_ms: i64) -> Arc<DecodedAudio> {
    let frames = (total_ms * i64::from(RATE) / 1000) as usize;
    let mut samples = vec![0.0f32; frames];
    let mut at = 0usize;
    while at < frames {
        samples[at] = 1.0;
        at += (every_ms * i64::from(RATE) / 1000) as usize;
    }
    Arc::new(DecodedAudio {
        rate: RATE,
        channels: 1,
        samples,
    })
}

fn render(plan: &Plan, from_frame: i64, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * plan.channels];
    mix(plan, from_frame, &mut out);
    out
}

/// DoD: the click track stays on the beat. Render in callback-sized blocks, exactly as the
/// audio thread does, and check every click lands on its intended frame.
#[test]
fn a_click_track_stays_on_the_beat_across_a_long_playback() {
    let audio = click_track(1000, 60_000);
    let spec = ClipSpec {
        start: ShowTime::ZERO,
        ..ClipSpec::default()
    };
    let clip = Clip::build(audio.clone(), RATE, &spec).unwrap();
    let plan = Plan::new(RATE, 1, vec![clip]);

    let mut position = 0i64;
    let mut clicks = Vec::new();
    // One minute of playback in 128-frame blocks: 22 500 callbacks.
    for _ in 0..(RATE as usize * 60 / 128) {
        let block = render(&plan, position, 128);
        for (i, v) in block.iter().enumerate() {
            if *v > 0.5 {
                clicks.push(position + i as i64);
            }
        }
        position += 128;
    }
    assert_eq!(clicks.len(), 60, "one click per second of a 60 s track");
    for (n, frame) in clicks.iter().enumerate() {
        let expected = n as i64 * i64::from(RATE);
        assert_eq!(
            *frame,
            expected,
            "click {n} drifted by {} frames",
            frame - expected
        );
    }
}

/// DoD: a clip placed at a cue lands on the exact frame at any position, and rendering the
/// same span in different block sizes gives identical samples (no block-boundary error).
#[test]
fn block_size_does_not_change_the_output() {
    let audio: Arc<DecodedAudio> = Arc::new(DecodedAudio {
        rate: RATE,
        channels: 2,
        samples: (0..RATE as usize * 2)
            .map(|i| ((i * 7) % 2001) as f32 / 2001.0 - 0.5)
            .collect(),
    });
    let spec = ClipSpec {
        start: ms(333),
        trim_in: ms(17),
        trim_out: Some(ms(500)),
        gain_db: -3.0,
        ..ClipSpec::default()
    };
    let plan = Plan::new(RATE, 2, vec![Clip::build(audio, RATE, &spec).unwrap()]);

    let one_shot = render(&plan, 12_345, 20_000);
    let mut chunked = Vec::with_capacity(one_shot.len());
    let mut at = 12_345;
    // Odd block sizes on purpose.
    for size in [1usize, 127, 128, 129, 1, 333, 1000].iter().cycle() {
        if chunked.len() >= one_shot.len() {
            break;
        }
        let take = (*size).min((one_shot.len() - chunked.len()) / 2);
        chunked.extend(render(&plan, at, take));
        at += take as i64;
    }
    assert_eq!(chunked.len(), one_shot.len());
    for (i, (a, b)) in one_shot.iter().zip(chunked.iter()).enumerate() {
        assert_eq!(a, b, "sample {i}");
    }
}

/// DoD: a cue at an arbitrary timecode lands within half a frame.
#[test]
fn a_cue_lands_within_half_a_frame_of_its_timecode() {
    for (tc_ms, tc_ns) in [
        (1234i64, 567_890i64),
        (0, 1),
        (7, 999_999),
        (59_999, 500_000),
    ] {
        let t = ShowTime::from_nanos(tc_ms * 1_000_000_000 + tc_ns).max(ShowTime::ZERO);
        let frame = frame_of(t, RATE);
        let back = time_of(frame, RATE);
        let half_frame_ns = 1_000_000_000 / i64::from(RATE) / 2;
        assert!(
            (back - t).as_nanos().abs() <= half_frame_ns,
            "{t:?} -> frame {frame} -> {back:?}"
        );
    }
}

/// A clip built from a project-style clip lands where the model says it does.
#[test]
fn model_times_map_onto_samples() {
    // 1.5 s in, 2.25 s long, trimmed 250 ms into the file.
    let audio: Arc<DecodedAudio> = Arc::new(DecodedAudio {
        rate: RATE,
        channels: 1,
        samples: (0..RATE as usize * 5)
            .map(|i| i as f32 / 500_000.0)
            .collect(),
    });
    let spec = ClipSpec {
        start: ms(1500),
        trim_in: ms(250),
        trim_out: Some(ms(2750)),
        ..ClipSpec::default()
    };
    let clip = Clip::build(audio, RATE, &spec).unwrap();
    assert_eq!(clip.start, 72_000, "1.5 s at 48 kHz");
    assert_eq!(clip.len, 120_000, "2.25 s at 48 kHz");
    assert_eq!(clip.src_start, 12_000, "250 ms into the file");
    assert_eq!(clip.end(), 192_000);
}

/// Decoding a resampled file yields the device rate, so `Clip::build` never rejects it.
#[test]
fn a_file_at_another_rate_is_usable_after_decoding_at_the_device_rate() {
    let input: Vec<f32> = (0..44_100).map(|i| (i as f32 / 44_100.0).sin()).collect();
    let bytes = wav_f32(44_100, 1, &input);
    let audio = decode(&bytes, Source::new("t.wav", "wav"), Some(RATE)).unwrap();
    let clip = Clip::build(Arc::new(audio), RATE, &ClipSpec::default());
    assert!(
        clip.is_some(),
        "decoded at the device rate, so it must be mixable"
    );
    assert_eq!(
        clip.unwrap().len,
        RATE as usize,
        "one second in, one second out"
    );
}
