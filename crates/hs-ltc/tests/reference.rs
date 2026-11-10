//! Decoding a real LTC stream recorded by someone else.
//!
//! `fixtures/timecode.raw` and `fixtures/timecode.txt` come from the libltc project
//! (LGPL, https://github.com/x42/libltc, `tests/`). The `.raw` is 8-bit unsigned mono
//! audio at 22.05 kHz; the `.txt` is what libltc's own decoder reports for it. Decoding the
//! same file with this crate and comparing frame by frame is the strongest available check
//! that the bit layout, the biphase timing and the framing are all right: a one-bit error
//! anywhere would show up as wrong timecodes.
//!
//! The file is a fixture, kept in the repository, and is not used by the app.

use hs_ltc::Decoder;
use hs_timecode::Fps;

const RAW: &[u8] = include_bytes!("fixtures/timecode.raw");
const EXPECTED: &str = include_str!("fixtures/timecode.txt");

/// 8-bit unsigned, centre 128, MONO at 22.05 kHz.
fn samples() -> Vec<f32> {
    RAW.iter()
        .map(|b| (f32::from(*b) - 128.0) / 128.0)
        .collect()
}

/// Parse `2000-00-00 +0000 00:05:27:17 | 626 1511` into the timecode.
fn expected_frames() -> Vec<String> {
    EXPECTED
        .lines()
        .filter_map(|line| {
            let tc = line
                .split_whitespace()
                .find(|w| w.matches(':').count() == 3)?;
            Some(tc.to_owned())
        })
        .collect()
}

/// The fixture is 25 fps (22.05 kHz / 882 samples per frame).
const FPS: Fps = Fps::F25;
const RATE: u32 = 22_050;
const SAMPLES_PER_FRAME: f32 = 882.0;

#[test]
fn the_fixture_has_the_documented_shape() {
    assert_eq!(RATE as f32 / (25.0 * 80.0), SAMPLES_PER_FRAME / 80.0 * 1.0);
    let frames = expected_frames();
    assert!(frames.len() > 40, "{} expected frames", frames.len());
    assert_eq!(frames[0], "00:05:27:17");
    // 882 samples per frame at 22.05 kHz = 40 ms.
    assert!((SAMPLES_PER_FRAME / RATE as f32 - 0.04).abs() < 1e-6);
}

#[test]
fn a_real_recording_decodes_to_the_reference_timecodes() {
    let audio = samples();
    let mut decoder = Decoder::new(SAMPLES_PER_FRAME / 80.0);
    let decoded = decoder.push(&audio);
    let expected = expected_frames();
    eprintln!(
        "decoded {} frames, {} expected, {} rejected, {} bits dropped",
        decoded.len(),
        expected.len(),
        decoder.rejected(),
        decoder.dropped_bits()
    );
    assert!(
        !decoded.is_empty(),
        "nothing decoded from the reference recording"
    );

    // Line the two lists up: the decoder needs a frame to confirm its first reading, so it
    // may start a little later.
    let got: Vec<String> = decoded
        .iter()
        .map(|d| {
            d.frame
                .to_timecode(FPS)
                .map(|t| t.to_string())
                .unwrap_or_else(|_| "invalid".into())
        })
        .collect();
    for (i, g) in got.iter().enumerate().take(10) {
        eprintln!(
            "got {g} expected {}",
            expected.get(i).map_or("-", String::as_str)
        );
    }

    // Every decoded frame must appear in the reference list, in order.
    let mut cursor = 0usize;
    let mut matched = 0usize;
    for frame in &got {
        if let Some(pos) = expected[cursor..].iter().position(|e| e == frame) {
            cursor += pos + 1;
            matched += 1;
        }
    }
    let ratio = matched as f64 / got.len() as f64;
    eprintln!(
        "{matched}/{} decoded frames match the reference ({:.1} %)",
        got.len(),
        ratio * 100.0
    );
    assert!(
        ratio >= 0.99,
        "only {:.1} % of frames match the reference",
        ratio * 100.0
    );

    // And none may be a time the reference never saw: no invented frames.
    let invented: Vec<&String> = got.iter().filter(|g| !expected.contains(g)).collect();
    assert!(invented.is_empty(), "invented frames: {invented:?}");
}
