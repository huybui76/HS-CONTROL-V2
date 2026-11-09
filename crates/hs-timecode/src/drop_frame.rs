//! 29.97 drop-frame label arithmetic.
//!
//! Drop-frame skips labels `;00` and `;01` at the start of every minute except minutes
//! divisible by ten. No picture frame is ever dropped, only the numbers. Per minute that
//! is 1800 - 2 = 1798 frames, per ten minutes 17982.

/// Frames in ten drop-frame minutes.
pub(crate) const FRAMES_PER_10_MIN: u64 = 17_982;
/// Frames in a drop-frame minute that has its two labels dropped.
pub(crate) const FRAMES_PER_DROP_MINUTE: u64 = 1_798;
/// Labels skipped at the start of each affected minute.
pub(crate) const DROPPED_LABELS: u64 = 2;

/// Number of labels skipped before the start of minute `total_minutes` (counted from zero).
pub(crate) const fn dropped_before_minute(total_minutes: u64) -> u64 {
    DROPPED_LABELS * (total_minutes - total_minutes / 10)
}

/// Convert a frame count into the equivalent non-drop 30 fps label count.
///
/// The result is then split into h:m:s:f exactly like 30 fps non-drop.
pub(crate) const fn frame_to_label_count(frame: u64) -> u64 {
    let tens = frame / FRAMES_PER_10_MIN;
    let rest = frame % FRAMES_PER_10_MIN;
    let skipped_in_rest = if rest < DROPPED_LABELS {
        0
    } else {
        DROPPED_LABELS * ((rest - DROPPED_LABELS) / FRAMES_PER_DROP_MINUTE)
    };
    // Each full ten minutes skipped 9 * 2 labels.
    frame + 18 * tens + skipped_in_rest
}

/// True for the labels that do not exist in drop-frame (`MM:00;00` / `MM:00;01`, MM not a multiple of 10).
pub(crate) const fn is_dropped_label(minutes: u8, seconds: u8, frames: u8) -> bool {
    seconds == 0 && frames < 2 && !minutes.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_boundaries() {
        // Last frame of minute 0, first of minute 1 (label ;02).
        assert_eq!(frame_to_label_count(1799), 1799);
        assert_eq!(frame_to_label_count(1800), 1802);
        // Last frame of minute 1 is label 01:59;29 = 3599 labels.
        assert_eq!(frame_to_label_count(3597), 3599);
        assert_eq!(frame_to_label_count(3598), 3602);
    }

    #[test]
    fn tenth_minute_keeps_its_labels() {
        assert_eq!(frame_to_label_count(17_981), 17_999);
        assert_eq!(frame_to_label_count(17_982), 18_000);
    }

    #[test]
    fn dropped_label_detection() {
        assert!(is_dropped_label(1, 0, 0));
        assert!(is_dropped_label(9, 0, 1));
        assert!(!is_dropped_label(1, 0, 2));
        assert!(!is_dropped_label(1, 1, 0));
        assert!(!is_dropped_label(0, 0, 0));
        assert!(!is_dropped_label(10, 0, 1));
        assert!(!is_dropped_label(50, 0, 0));
    }

    #[test]
    fn dropped_before_minute_counts_two_per_non_tenth_minute() {
        assert_eq!(dropped_before_minute(0), 0);
        assert_eq!(dropped_before_minute(1), 2);
        assert_eq!(dropped_before_minute(9), 18);
        assert_eq!(dropped_before_minute(10), 18);
        assert_eq!(dropped_before_minute(11), 20);
    }
}
