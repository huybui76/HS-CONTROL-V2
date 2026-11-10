//! End-to-end: encode LTC as audio, play it into a virtual loopback device, and decode it
//! back through a real `LtcInput`. Ignored by default: needs a loopback device.
//!
//! `cargo nextest run -p hs-ltc --run-ignored ignored-only -E 'test(loopback)'`

use std::sync::Arc;
use std::time::Duration;

use hs_ltc::biphase::{encode_frame, EncodeOptions};
use hs_ltc::{ClockConfig, Frame, InputConfig, InputEvent, LtcInput};
use hs_timecode::{Fps, ShowTime, Timecode};

const DEVICE: &str = "Loopback Audio";

/// Render `count` frames starting at `start` as 16-bit stereo audio at 48 kHz.
fn render(start: Timecode, fps: Fps, count: usize) -> (Vec<f32>, Vec<Timecode>) {
    let mut audio = Vec::new();
    let mut written = Vec::new();
    let mut tc = start;
    for _ in 0..count {
        let bits = Frame::from_timecode(tc, 0).to_bits(fps);
        encode_frame(
            &bits,
            48_000,
            fps.numerator() as f64 / fps.denominator() as f64,
            EncodeOptions {
                amplitude: 0.5,
                smoothing: 0.2,
            },
            &mut audio,
        );
        written.push(tc);
        tc = tc.checked_add_frames(1, fps).unwrap();
    }
    // Duplicate to stereo, which is what an interface will hand back.
    let stereo: Vec<f32> = audio.iter().flat_map(|v| [*v, *v]).collect();
    (stereo, written)
}

#[test]
#[ignore = "needs a loopback audio device (Loopback, BlackHole, ...)"]
fn ltc_survives_a_real_round_trip_through_the_sound_card() {
    let fps = Fps::F25;
    let start = Timecode::new(0, 2, 0, 0, fps).unwrap();
    let (audio, written) = render(start, fps, 25 * 5);

    let output = match hs_audio::AudioOutput::open(Some(DEVICE), 48_000, 2) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("SKIP: cannot open {DEVICE}: {e}");
            return;
        }
    };
    let input = match LtcInput::start(InputConfig {
        device: Some(DEVICE.into()),
        channel: 0,
        fps,
        clock: ClockConfig {
            freewheel_frames: 25,
            ..ClockConfig::default()
        },
    }) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("SKIP: cannot open LTC input: {e}");
            return;
        }
    };
    eprintln!("input device {} at {} Hz", input.device(), input.rate());

    // Play the LTC through the loopback.
    let decoded_audio = Arc::new(hs_audio::decode::DecodedAudio {
        rate: 48_000,
        channels: 2,
        samples: audio,
    });
    let clip = hs_audio::Clip::build(
        decoded_audio,
        48_000,
        &hs_audio::mix::ClipSpec {
            start: ShowTime::ZERO,
            ..hs_audio::mix::ClipSpec::default()
        },
    )
    .unwrap();
    output.set_plan(hs_audio::Plan::new(48_000, 2, vec![clip]));
    output.seek(0);
    output.set_silent(false);

    let mut frames = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    while std::time::Instant::now() < deadline && frames.len() < written.len() / 2 {
        if let Ok(event) = input.events().recv_timeout(Duration::from_millis(200)) {
            match event {
                InputEvent::Frame(f) => {
                    if let Ok(tc) = f.frame.to_timecode(fps) {
                        frames.push(tc.to_string());
                    }
                }
                InputEvent::State(_) | InputEvent::Lost(_) => {}
            }
        }
    }
    output.set_silent(true);
    output.close();
    input.stop();

    eprintln!("decoded {} frames through the loopback", frames.len());
    assert!(
        frames.len() >= written.len() / 3,
        "only {} frames came back",
        frames.len()
    );
    let expected: Vec<String> = written.iter().map(ToString::to_string).collect();
    let invented: Vec<&String> = frames.iter().filter(|f| !expected.contains(f)).collect();
    assert!(invented.is_empty(), "invented: {invented:?}");
    eprintln!("first: {} last: {}", frames[0], frames[frames.len() - 1]);
}

#[test]
fn the_render_helper_makes_a_plausible_signal() {
    let fps = Fps::F25;
    let (audio, written) = render(Timecode::new(0, 3, 0, 0, fps).unwrap(), fps, 25);
    assert_eq!(written.len(), 25);
    assert_eq!(audio.len(), 25 * 1920 * 2);
    let peak = audio.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!((peak - 0.5).abs() < 0.1, "peak {peak}");
}
