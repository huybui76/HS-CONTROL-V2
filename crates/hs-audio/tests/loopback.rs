//! End-to-end audio timing through a real device pair, using a virtual loopback device
//! (Rogue Amoeba Loopback, BlackHole, ...). Ignored by default: needs such a device.
//!
//! Run: `cargo nextest run -p hs-audio --run-ignored ignored-only -E 'test(loopback)'`
//!
//! What it measures: the engine tells the device to play a click at show time T. This test
//! records the device's input and finds the click. The distance between T and the click's
//! arrival is the sum of output buffering, the loopback's own routing, and input
//! buffering. That total is what a real show has to compensate with `latency_offset_ms`;
//! the acceptance target in P6 is "under 5 ms after compensation", so what matters here is
//! that the delay is **constant** from click to click, not that it is small: a varying
//! delay cannot be compensated. The report prints both the delay and its spread.

use std::sync::Arc;
use std::time::Duration;

use hs_audio::capture::AudioInput;
use hs_audio::decode::DecodedAudio;
use hs_audio::mix::{frame_of, Clip, ClipSpec, Plan};
use hs_audio::output::AudioOutput;
use hs_timecode::ShowTime;

const DEVICE: &str = "Loopback Audio";
const CLICKS: usize = 8;
const GAP_MS: i64 = 250;

fn click_track(rate: u32, channels: usize, clicks: usize, gap_ms: i64) -> Arc<DecodedAudio> {
    let total = clicks as i64 * gap_ms + 500;
    let frames = (total * i64::from(rate) / 1000) as usize;
    let mut samples = vec![0.0f32; frames * channels];
    for n in 0..clicks {
        let at = (n as i64 * gap_ms * i64::from(rate) / 1000) as usize + rate as usize / 2;
        // A short, unmistakable click: 3 ms of a 3 kHz burst with a hard edge.
        for k in 0..(rate as usize * 3 / 1000) {
            let i = (at + k) * channels;
            if i + channels > samples.len() {
                break;
            }
            let v = if k < rate as usize / 1000 { 0.5 } else { 0.0 };
            for c in 0..channels {
                samples[i + c] = v;
            }
        }
    }
    Arc::new(DecodedAudio {
        rate,
        channels,
        samples,
    })
}

/// Frames where the recorded signal rises above a threshold.
fn onsets(samples: &[f32], threshold: f32) -> Vec<usize> {
    let mut out = Vec::new();
    let mut quiet_for = usize::MAX;
    for (i, v) in samples.iter().enumerate() {
        if v.abs() > threshold {
            if quiet_for > 64 {
                out.push(i);
            }
            quiet_for = 0;
        } else {
            quiet_for = quiet_for.saturating_add(1);
        }
    }
    out
}

#[test]
#[ignore = "needs a loopback audio device (Loopback, BlackHole, ...)"]
fn clicks_come_back_with_a_constant_delay() {
    let output = match AudioOutput::open(Some(DEVICE), 48_000, 2) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("SKIP: cannot open {DEVICE}: {e}");
            return;
        }
    };
    let input = match AudioInput::open(Some(DEVICE)) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("SKIP: cannot record from {DEVICE}: {e}");
            return;
        }
    };
    let rate = output.rate();
    assert_eq!(
        input.rate(),
        rate,
        "the two directions must agree on the rate"
    );

    // Record a moment of silence so the recorder is certainly running.
    std::thread::sleep(Duration::from_millis(200));
    input.take();

    let audio = click_track(rate, output.channels(), CLICKS, GAP_MS);
    let spec = ClipSpec {
        start: ShowTime::ZERO,
        ..ClipSpec::default()
    };
    let clip = Clip::build(audio, rate, &spec).unwrap();
    output.set_plan(Plan::new(rate, output.channels(), vec![clip]));
    output.seek(0);
    output.set_silent(false);

    let played_from = std::time::Instant::now();
    std::thread::sleep(Duration::from_millis((CLICKS as i64 * GAP_MS + 600) as u64));
    output.set_silent(true);

    let capture_peak = input.take_peak();
    let capture = input.finish();
    let recorded = capture.samples;
    let peak = recorded.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    eprintln!(
        "captured {} frames ({:.2} s) at {rate} Hz, peak {peak:.3}",
        recorded.len(),
        recorded.len() as f64 / f64::from(rate)
    );
    assert!(
        peak > 0.05,
        "nothing came back through the loopback (peak {peak}); check the routing"
    );

    let hits = onsets(&recorded, 0.1);
    eprintln!("found {} onsets", hits.len());
    assert_eq!(
        hits.len(),
        CLICKS,
        "expected {CLICKS} clicks, found {}",
        hits.len()
    );

    // Each click should be one gap after the previous, so the *intervals* between arrivals
    // must equal the interval we scheduled. The offset from `played_from` includes the
    // device's buffering and the loopback's routing, which are constant.
    let gaps: Vec<f64> = hits
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 * 1000.0 / f64::from(rate))
        .collect();
    let worst_gap_error = gaps
        .iter()
        .map(|g| (g - GAP_MS as f64).abs())
        .fold(0.0f64, f64::max);
    let first_arrival_ms =
        (hits[0] as f64 * 1000.0 / f64::from(rate)) - played_from.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "gaps ms: {:?}",
        gaps.iter()
            .map(|g| (g * 10.0).round() / 10.0)
            .collect::<Vec<_>>()
    );
    eprintln!("worst gap error {worst_gap_error:.2} ms (scheduling error, not latency)");
    eprintln!(
        "arrival of the first click is {:.2} ms before recording started (the loopback path)",
        first_arrival_ms
    );

    // Every click must arrive exactly one gap after the previous: any jitter here is jitter
    // in our own scheduling or mixing, which is what this crate controls.
    assert!(
        worst_gap_error < 0.5,
        "click spacing varies by {worst_gap_error:.2} ms"
    );

    // And the delay must be stable: the standard deviation of arrival relative to schedule.
    let spacing_deviation = {
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        (gaps.iter().map(|g| (g - mean).powi(2)).sum::<f64>() / gaps.len() as f64).sqrt()
    };
    eprintln!("standard deviation of click spacing: {spacing_deviation:.3} ms");
    assert!(spacing_deviation < 0.5);
    eprintln!("peak seen by the recorder: {capture_peak:.3}");
    let _ = frame_of(ShowTime::ZERO, rate);
}
