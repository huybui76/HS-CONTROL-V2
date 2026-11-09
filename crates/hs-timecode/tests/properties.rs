//! Property tests for hs-timecode. These use only the public API.

use hs_timecode::{Fps, ShowTime, Timecode};
use proptest::prelude::*;

fn any_fps() -> impl Strategy<Value = Fps> {
    prop::sample::select(Fps::ALL.to_vec())
}

/// Frames in 24 hours at the given rate (drop-frame uses its real 24h count).
fn frames_in_24h(fps: Fps) -> i64 {
    if fps.is_drop() {
        107_892 * 24
    } else {
        i64::from(fps.nominal()) * 86_400
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4096))]

    /// frame -> label -> frame is the identity for every rate across 24 h (and negatives).
    #[test]
    fn frame_label_frame_roundtrip(fps in any_fps(), pick in -1.0f64..1.0) {
        let frame = (pick * frames_in_24h(fps) as f64) as i64;
        let label = Timecode::from_frame(frame, fps);
        prop_assert_eq!(label.to_frame(fps).unwrap(), frame);
    }

    /// label text -> parse -> same label.
    #[test]
    fn format_parse_roundtrip(fps in any_fps(), pick in -1.0f64..1.0) {
        let frame = (pick * frames_in_24h(fps) as f64) as i64;
        let label = Timecode::from_frame(frame, fps);
        let reparsed = Timecode::parse(&label.to_string(), fps).unwrap();
        prop_assert_eq!(reparsed, label);
    }

    /// Every generated label is valid: the validating constructor accepts it.
    #[test]
    fn generated_labels_are_valid(fps in any_fps(), frame in 0i64..10_000_000) {
        let l = Timecode::from_frame(frame, fps);
        prop_assert!(Timecode::new(l.hours(), l.minutes(), l.seconds(), l.frames(), fps).is_ok());
    }

    /// Frame start times are strictly increasing and the frame index recovers exactly.
    #[test]
    fn time_frame_roundtrip(fps in any_fps(), frame in -5_000_000i64..5_000_000) {
        let t = fps.frame_to_time(frame);
        prop_assert_eq!(fps.time_to_frame(t), frame);
        prop_assert!(fps.frame_to_time(frame + 1) > t);
    }

    /// Any time maps to the frame whose span contains it.
    #[test]
    fn time_lies_inside_its_frame(fps in any_fps(), ns in -86_400_000_000_000i64..86_400_000_000_000) {
        let t = ShowTime::from_nanos(ns);
        let frame = fps.time_to_frame(t);
        prop_assert!(fps.frame_to_time(frame) <= t);
        prop_assert!(t < fps.frame_to_time(frame + 1));
    }

    /// Frame durations stay within one nanosecond of the exact rational value.
    #[test]
    fn frame_duration_is_exact_to_one_ns(fps in any_fps(), frame in 0i64..1_000_000) {
        let span = fps.frame_to_time(frame + 1).as_nanos() - fps.frame_to_time(frame).as_nanos();
        let exact = 1e9 * f64::from(fps.denominator()) / f64::from(fps.numerator());
        prop_assert!((span as f64 - exact).abs() <= 1.0, "span {span} exact {exact}");
    }

    /// snap lands on a frame start no further than half a frame away, and is idempotent.
    #[test]
    fn snap_is_nearest_and_idempotent(fps in any_fps(), ns in -86_400_000_000_000i64..86_400_000_000_000) {
        let t = ShowTime::from_nanos(ns);
        let s = fps.snap(t);
        let frame = fps.time_to_frame(s);
        prop_assert_eq!(fps.frame_to_time(frame), s);
        let half_frame = fps.frame_to_time(1).as_nanos() / 2 + 1;
        prop_assert!((s.as_nanos() - ns).abs() <= half_frame);
        prop_assert_eq!(fps.snap(s), s);
    }

    /// Adding then subtracting frames returns to the start.
    #[test]
    fn add_frames_inverts(fps in any_fps(), start in -1_000_000i64..1_000_000, delta in -1_000_000i64..1_000_000) {
        let a = Timecode::from_frame(start, fps);
        let b = a.checked_add_frames(delta, fps).unwrap();
        prop_assert_eq!(b.to_frame(fps).unwrap(), start + delta);
        prop_assert_eq!(b.checked_add_frames(-delta, fps).unwrap(), a);
    }

    /// Parsing arbitrary text never panics (fuzz).
    #[test]
    fn parse_never_panics_on_random_text(fps in any_fps(), text in ".{0,40}") {
        let _ = Timecode::parse(&text, fps);
    }

    /// Parsing strings built from timecode-ish characters never panics either, and a
    /// successful parse always yields a label that formats back to something parseable.
    #[test]
    fn parse_never_panics_on_timecode_like_text(fps in any_fps(), text in "[0-9:;\\- +]{0,24}") {
        if let Ok(label) = Timecode::parse(&text, fps) {
            prop_assert_eq!(Timecode::parse(&label.to_string(), fps).unwrap(), label);
        }
    }

    /// Conversions on arbitrary extreme integers never panic.
    #[test]
    fn extreme_values_never_panic(fps in any_fps(), frame in any::<i64>(), ns in any::<i64>()) {
        let label = Timecode::from_frame(frame, fps);
        let _ = label.to_frame(fps);
        let _ = label.to_time(fps);
        let _ = Timecode::from_time(ShowTime::from_nanos(ns), fps);
        let _ = fps.snap(ShowTime::from_nanos(ns));
        let _ = label.checked_add_frames(frame, fps);
    }
}

/// Drop-frame labels never use a skipped number, over the whole 24 h range.
#[test]
fn drop_frame_never_emits_skipped_labels() {
    let fps = Fps::F29_97Df;
    for frame in (0..frames_in_24h(fps)).step_by(1) {
        let l = Timecode::from_frame(frame, fps);
        let skipped = l.seconds() == 0 && l.frames() < 2 && !l.minutes().is_multiple_of(10);
        assert!(!skipped, "frame {frame} produced skipped label {l}");
    }
}

/// Drop-frame labels stay within 2 frames of wall clock over 24 h; non-drop 29.97 drifts ~86 s.
#[test]
fn drop_frame_tracks_wall_clock_while_non_drop_drifts() {
    let day = ShowTime::from_secs(86_400);
    let df_frame = Fps::F29_97Df.time_to_frame(day);
    let df_label = Timecode::from_frame(df_frame, Fps::F29_97Df);
    // 24 h of wall clock reads 24:00:00;xx within a couple of frames.
    assert_eq!(df_label.hours(), 24);
    assert_eq!((df_label.minutes(), df_label.seconds()), (0, 0));
    assert!(df_label.frames() <= 2, "drop-frame drifted: {df_label}");

    let ndf_label = Timecode::from_time(day, Fps::F29_97);
    // Non-drop reads 23:58:33 after 24 h of real time: it runs 86.4 s behind.
    assert_eq!(ndf_label.hours(), 23);
    assert_eq!((ndf_label.minutes(), ndf_label.seconds()), (58, 33));
}
