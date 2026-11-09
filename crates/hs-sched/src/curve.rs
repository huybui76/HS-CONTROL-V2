//! Float curve evaluation.

use hs_timecode::ShowTime;

use crate::types::{Interp, Keyframe};

/// Value of a curve `at` (relative to the cue start). `keys` must be non-empty and sorted
/// by `at`. Before the first key the first value is held, after the last key the last.
pub fn evaluate(keys: &[Keyframe], interp: Interp, at: ShowTime) -> f32 {
    let Some(first) = keys.first() else {
        return 0.0;
    };
    let Some(last) = keys.last() else { return 0.0 };
    // Number of keys at or before `at`.
    let after = keys.partition_point(|k| k.at <= at);
    if after == 0 {
        return first.value;
    }
    if after == keys.len() {
        return last.value;
    }
    // keys[after - 1].at <= at < keys[after].at, so the span below is positive.
    let (a, b) = (keys[after - 1], keys[after]);
    match interp {
        Interp::Hold => a.value,
        Interp::Linear => lerp(a, b, at, false),
        Interp::Ease => lerp(a, b, at, true),
    }
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn lerp(a: Keyframe, b: Keyframe, at: ShowTime, ease: bool) -> f32 {
    let span = (b.at - a.at).as_nanos() as f64;
    let done = (at - a.at).as_nanos() as f64;
    let mut t = (done / span).clamp(0.0, 1.0);
    if ease {
        t = t * t * (3.0 - 2.0 * t);
    }
    let value = f64::from(a.value) + (f64::from(b.value) - f64::from(a.value)) * t;
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(ms: i64, value: f32) -> Keyframe {
        Keyframe {
            at: ShowTime::from_millis(ms),
            value,
        }
    }

    fn at(ms: i64) -> ShowTime {
        ShowTime::from_millis(ms)
    }

    #[test]
    fn linear_interpolates_between_keys() {
        let keys = [k(0, 0.0), k(1000, 1.0)];
        assert_eq!(evaluate(&keys, Interp::Linear, at(0)), 0.0);
        assert!((evaluate(&keys, Interp::Linear, at(250)) - 0.25).abs() < 1e-6);
        assert!((evaluate(&keys, Interp::Linear, at(999)) - 0.999).abs() < 1e-6);
        assert_eq!(evaluate(&keys, Interp::Linear, at(1000)), 1.0);
    }

    #[test]
    fn holds_before_and_after_the_curve() {
        let keys = [k(100, 0.2), k(200, 0.8)];
        for interp in [Interp::Linear, Interp::Hold, Interp::Ease] {
            assert_eq!(evaluate(&keys, interp, at(-50)), 0.2);
            assert_eq!(evaluate(&keys, interp, at(0)), 0.2);
            assert_eq!(evaluate(&keys, interp, at(5000)), 0.8);
        }
    }

    #[test]
    fn hold_keeps_the_earlier_value_until_the_next_key() {
        let keys = [k(0, 0.0), k(100, 0.5), k(200, 1.0)];
        assert_eq!(evaluate(&keys, Interp::Hold, at(99)), 0.0);
        assert_eq!(evaluate(&keys, Interp::Hold, at(100)), 0.5);
        assert_eq!(evaluate(&keys, Interp::Hold, at(199)), 0.5);
        assert_eq!(evaluate(&keys, Interp::Hold, at(200)), 1.0);
    }

    #[test]
    fn ease_is_smoothstep() {
        let keys = [k(0, 0.0), k(1000, 1.0)];
        assert!((evaluate(&keys, Interp::Ease, at(500)) - 0.5).abs() < 1e-6);
        // Slower than linear near the ends.
        assert!(evaluate(&keys, Interp::Ease, at(100)) < 0.1);
        assert!(evaluate(&keys, Interp::Ease, at(900)) > 0.9);
    }

    #[test]
    fn multiple_segments() {
        let keys = [k(0, 0.0), k(100, 1.0), k(200, 0.0)];
        assert!((evaluate(&keys, Interp::Linear, at(50)) - 0.5).abs() < 1e-6);
        assert!((evaluate(&keys, Interp::Linear, at(150)) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_step_made_of_two_keys_at_the_same_time_does_not_divide_by_zero() {
        let keys = [k(0, 0.0), k(100, 0.0), k(100, 1.0), k(200, 1.0)];
        assert_eq!(evaluate(&keys, Interp::Linear, at(99)), 0.0);
        assert_eq!(evaluate(&keys, Interp::Linear, at(100)), 1.0);
        assert_eq!(evaluate(&keys, Interp::Linear, at(150)), 1.0);
    }

    #[test]
    fn single_key_is_a_constant() {
        let keys = [k(500, 0.7)];
        assert_eq!(evaluate(&keys, Interp::Linear, at(0)), 0.7);
        assert_eq!(evaluate(&keys, Interp::Linear, at(900)), 0.7);
    }

    #[test]
    fn empty_curve_is_zero_not_a_panic() {
        assert_eq!(evaluate(&[], Interp::Linear, at(0)), 0.0);
    }
}
