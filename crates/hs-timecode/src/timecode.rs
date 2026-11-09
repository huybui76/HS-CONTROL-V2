use std::fmt;

use crate::drop_frame;
use crate::error::TimecodeError;
use crate::fps::Fps;
use crate::show_time::ShowTime;

/// An SMPTE-style label `[-]HH:MM:SS:FF` (or `;FF` for drop-frame).
///
/// A `Timecode` is only a label. Which frame it names depends on the [`Fps`] it is
/// converted with, and the constructors validate against that rate so an invalid label
/// (frame 30 at 25 fps, a skipped drop-frame label) cannot exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Timecode {
    negative: bool,
    hours: u64,
    minutes: u8,
    seconds: u8,
    frames: u8,
    drop: bool,
}

impl Timecode {
    /// Build a non-negative timecode, validating every field against `fps`.
    pub fn new(
        hours: u64,
        minutes: u8,
        seconds: u8,
        frames: u8,
        fps: Fps,
    ) -> Result<Self, TimecodeError> {
        let tc = Self {
            negative: false,
            hours,
            minutes,
            seconds,
            frames,
            drop: fps.is_drop(),
        };
        tc.validate(fps)?;
        Ok(tc)
    }

    /// Label of frame number `frame` (0 is `00:00:00:00`). Negative frames give a negative label.
    pub fn from_frame(frame: i64, fps: Fps) -> Self {
        let magnitude = frame.unsigned_abs();
        let labels = if fps.is_drop() {
            drop_frame::frame_to_label_count(magnitude)
        } else {
            magnitude
        };
        let nominal = u64::from(fps.nominal());
        let total_seconds = labels / nominal;
        Self {
            negative: frame < 0,
            hours: total_seconds / 3600,
            // The remainders below are < 60 and < 30, so the narrowing is lossless.
            minutes: u8::try_from((total_seconds / 60) % 60).unwrap_or(0),
            seconds: u8::try_from(total_seconds % 60).unwrap_or(0),
            frames: u8::try_from(labels % nominal).unwrap_or(0),
            drop: fps.is_drop(),
        }
    }

    /// Label of the frame that contains `time`.
    pub fn from_time(time: ShowTime, fps: Fps) -> Self {
        Self::from_frame(fps.time_to_frame(time), fps)
    }

    /// Frame number this label names at `fps`.
    pub fn to_frame(self, fps: Fps) -> Result<i64, TimecodeError> {
        self.validate(fps)?;
        let nominal = u128::from(fps.nominal());
        let total_minutes = self.hours.saturating_mul(60) + u64::from(self.minutes);
        let labels = (u128::from(total_minutes) * 60 + u128::from(self.seconds)) * nominal
            + u128::from(self.frames);
        let magnitude = if self.drop {
            let skipped = u128::from(drop_frame::dropped_before_minute(total_minutes));
            labels - skipped
        } else {
            labels
        };
        let magnitude = i128::try_from(magnitude).map_err(|_| TimecodeError::Overflow)?;
        let signed = if self.negative { -magnitude } else { magnitude };
        i64::try_from(signed).map_err(|_| TimecodeError::Overflow)
    }

    /// Start time of the frame this label names.
    pub fn to_time(self, fps: Fps) -> Result<ShowTime, TimecodeError> {
        Ok(fps.frame_to_time(self.to_frame(fps)?))
    }

    /// Move by a signed number of frames.
    pub fn checked_add_frames(self, delta: i64, fps: Fps) -> Result<Self, TimecodeError> {
        let frame = self
            .to_frame(fps)?
            .checked_add(delta)
            .ok_or(TimecodeError::Overflow)?;
        Ok(Self::from_frame(frame, fps))
    }

    /// Parse `[-]H:M:S:F` or `[-]H:M:S;F`.
    ///
    /// Hours take 1-10 digits, the other fields 1-2. A `;` before the frames is accepted
    /// only for a drop-frame `fps`; a `:` is accepted for drop-frame too, because that is
    /// what people type. Never panics on any input.
    pub fn parse(text: &str, fps: Fps) -> Result<Self, TimecodeError> {
        let text = text.trim();
        let (negative, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        if body.is_empty() {
            return Err(TimecodeError::Syntax("empty"));
        }
        let parts: Vec<&str> = body.split([':', ';']).collect();
        let [hours, minutes, seconds, frames] = <[&str; 4]>::try_from(parts)
            .map_err(|_| TimecodeError::Syntax("expected four fields"))?;
        // Only the separator right before the frames may be ';', and only for drop-frame rates.
        if body.contains(';') {
            let before_frames = &body[..body.len() - frames.len()];
            if body.matches(';').count() != 1 || !before_frames.ends_with(';') {
                return Err(TimecodeError::Syntax("';' only allowed before frames"));
            }
            if !fps.is_drop() {
                return Err(TimecodeError::DropMismatch);
            }
        }

        let hours = parse_digits(hours, 10)?;
        let minutes = parse_field("minutes", minutes, 59)?;
        let seconds = parse_field("seconds", seconds, 59)?;
        let frames = parse_field("frames", frames, u64::from(fps.nominal()) - 1)?;
        let mut tc = Self::new(hours, minutes, seconds, frames, fps)?;
        // "-00:00:00:00" is just zero.
        tc.negative = negative && tc.to_frame(fps)? != 0;
        Ok(tc)
    }

    pub const fn is_negative(self) -> bool {
        self.negative
    }

    pub const fn hours(self) -> u64 {
        self.hours
    }

    pub const fn minutes(self) -> u8 {
        self.minutes
    }

    pub const fn seconds(self) -> u8 {
        self.seconds
    }

    pub const fn frames(self) -> u8 {
        self.frames
    }

    pub const fn is_drop(self) -> bool {
        self.drop
    }

    fn validate(self, fps: Fps) -> Result<(), TimecodeError> {
        if self.drop != fps.is_drop() {
            return Err(TimecodeError::DropMismatch);
        }
        check("minutes", u64::from(self.minutes), 59)?;
        check("seconds", u64::from(self.seconds), 59)?;
        check(
            "frames",
            u64::from(self.frames),
            u64::from(fps.nominal()) - 1,
        )?;
        if fps.is_drop() && drop_frame::is_dropped_label(self.minutes, self.seconds, self.frames) {
            return Err(TimecodeError::DroppedFrame);
        }
        Ok(())
    }
}

fn check(field: &'static str, value: u64, max: u64) -> Result<(), TimecodeError> {
    if value > max {
        Err(TimecodeError::FieldOutOfRange { field, value, max })
    } else {
        Ok(())
    }
}

/// Parse 1..=`max_digits` ASCII digits. Rejects signs, spaces and empty input.
fn parse_digits(text: &str, max_digits: usize) -> Result<u64, TimecodeError> {
    if text.is_empty() || text.len() > max_digits || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(TimecodeError::Syntax(
            "fields must be 1-2 digits (hours up to 10)",
        ));
    }
    text.parse()
        .map_err(|_| TimecodeError::Syntax("bad number"))
}

fn parse_field(field: &'static str, text: &str, max: u64) -> Result<u8, TimecodeError> {
    let value = parse_digits(text, 2)?;
    check(field, value, max)?;
    u8::try_from(value).map_err(|_| TimecodeError::Overflow)
}

impl fmt::Display for Timecode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.negative { "-" } else { "" };
        let sep = if self.drop { ';' } else { ':' };
        write!(
            f,
            "{sign}{:02}:{:02}:{:02}{sep}{:02}",
            self.hours, self.minutes, self.seconds, self.frames
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc(text: &str, fps: Fps) -> Timecode {
        Timecode::parse(text, fps).unwrap()
    }

    #[test]
    fn drop_frame_minute_rollover() {
        let fps = Fps::F29_97Df;
        let last = tc("00:00:59;29", fps).to_frame(fps).unwrap();
        assert_eq!(
            Timecode::from_frame(last + 1, fps).to_string(),
            "00:01:00;02"
        );
    }

    #[test]
    fn drop_frame_tenth_minute_keeps_zero_labels() {
        let fps = Fps::F29_97Df;
        let last = tc("00:09:59;29", fps).to_frame(fps).unwrap();
        assert_eq!(
            Timecode::from_frame(last + 1, fps).to_string(),
            "00:10:00;00"
        );
        assert_eq!(tc("00:10:00;01", fps).to_frame(fps).unwrap(), last + 2);
    }

    #[test]
    fn one_hour_of_drop_frame_is_107892_frames() {
        let fps = Fps::F29_97Df;
        assert_eq!(tc("01:00:00;00", fps).to_frame(fps).unwrap(), 107_892);
        assert_eq!(
            Timecode::from_frame(107_892, fps).to_string(),
            "01:00:00;00"
        );
    }

    #[test]
    fn non_drop_29_97_counts_every_label() {
        let fps = Fps::F29_97;
        assert_eq!(tc("00:01:00:00", fps).to_frame(fps).unwrap(), 1800);
        assert_eq!(tc("01:00:00:00", fps).to_frame(fps).unwrap(), 108_000);
    }

    #[test]
    fn exhaustive_24h_drop_frame_roundtrip() {
        let fps = Fps::F29_97Df;
        let mut previous = String::new();
        for frame in 0..(107_892 * 24) {
            let label = Timecode::from_frame(frame, fps);
            assert_eq!(label.to_frame(fps).unwrap(), frame);
            assert!(Timecode::new(
                label.hours(),
                label.minutes(),
                label.seconds(),
                label.frames(),
                fps
            )
            .is_ok());
            let text = label.to_string();
            assert!(
                text > previous,
                "labels must strictly increase: {previous} -> {text}"
            );
            previous = text;
        }
    }

    #[test]
    fn rejects_skipped_labels() {
        let fps = Fps::F29_97Df;
        assert_eq!(
            Timecode::new(0, 1, 0, 0, fps),
            Err(TimecodeError::DroppedFrame)
        );
        assert_eq!(
            Timecode::new(0, 1, 0, 1, fps),
            Err(TimecodeError::DroppedFrame)
        );
        assert_eq!(
            Timecode::parse("00:09:00;01", fps),
            Err(TimecodeError::DroppedFrame)
        );
        assert!(Timecode::new(0, 10, 0, 0, fps).is_ok());
        assert!(Timecode::new(0, 1, 0, 2, fps).is_ok());
    }

    #[test]
    fn rejects_out_of_range_fields() {
        assert_eq!(
            Timecode::new(0, 0, 0, 25, Fps::F25),
            Err(TimecodeError::FieldOutOfRange {
                field: "frames",
                value: 25,
                max: 24
            })
        );
        assert!(matches!(
            Timecode::new(0, 60, 0, 0, Fps::F25),
            Err(TimecodeError::FieldOutOfRange {
                field: "minutes",
                ..
            })
        ));
        assert!(matches!(
            Timecode::new(0, 0, 60, 0, Fps::F25),
            Err(TimecodeError::FieldOutOfRange {
                field: "seconds",
                ..
            })
        ));
        assert!(Timecode::new(0, 0, 0, 29, Fps::F30).is_ok());
        assert!(Timecode::new(0, 0, 0, 23, Fps::F23_976).is_ok());
        assert!(Timecode::new(0, 0, 0, 24, Fps::F23_976).is_err());
    }

    #[test]
    fn conversion_checks_the_drop_flag() {
        let df = Timecode::new(0, 0, 1, 0, Fps::F29_97Df).unwrap();
        assert_eq!(df.to_frame(Fps::F29_97), Err(TimecodeError::DropMismatch));
        let ndf = Timecode::new(0, 0, 1, 0, Fps::F29_97).unwrap();
        assert_eq!(
            ndf.to_frame(Fps::F29_97Df),
            Err(TimecodeError::DropMismatch)
        );
    }

    #[test]
    fn conversion_rechecks_frames_against_the_target_rate() {
        let label = Timecode::new(0, 0, 0, 29, Fps::F30).unwrap();
        assert!(matches!(
            label.to_frame(Fps::F24),
            Err(TimecodeError::FieldOutOfRange { .. })
        ));
    }

    #[test]
    fn formats_with_the_right_separator_and_sign() {
        assert_eq!(
            Timecode::new(1, 2, 3, 4, Fps::F25).unwrap().to_string(),
            "01:02:03:04"
        );
        assert_eq!(
            Timecode::new(1, 2, 3, 4, Fps::F29_97Df)
                .unwrap()
                .to_string(),
            "01:02:03;04"
        );
        assert_eq!(
            Timecode::from_frame(-25, Fps::F25).to_string(),
            "-00:00:01:00"
        );
        assert_eq!(Timecode::from_frame(0, Fps::F25).to_string(), "00:00:00:00");
        assert_eq!(
            Timecode::from_frame(25 * 3600 * 100, Fps::F25).to_string(),
            "100:00:00:00"
        );
    }

    #[test]
    fn parses_common_inputs() {
        assert_eq!(tc("00:00:01:00", Fps::F25).to_frame(Fps::F25).unwrap(), 25);
        assert_eq!(tc("  0:0:1:0 ", Fps::F25).to_frame(Fps::F25).unwrap(), 25);
        assert_eq!(
            tc("-00:00:01:00", Fps::F25).to_frame(Fps::F25).unwrap(),
            -25
        );
        // Colon before frames is fine for drop-frame (what people type).
        assert_eq!(
            tc("00:01:00:02", Fps::F29_97Df),
            tc("00:01:00;02", Fps::F29_97Df)
        );
        // Negative zero collapses to zero.
        assert!(!tc("-00:00:00:00", Fps::F25).is_negative());
    }

    #[test]
    fn rejects_malformed_text() {
        for bad in [
            "",
            "-",
            " ",
            "1:2:3",
            "1:2:3:4:5",
            "a:b:c:d",
            "00:00:00:",
            ":00:00:00",
            "00::00:00",
            "+0:0:0:0",
            "0:0:0:+1",
            "0:0:0: 1",
            "0:000:0:0",
            "0:0:0:100",
            "00:00:00.00",
            "0:0:0:-1",
            "--0:0:0:0",
            "00;00;00;00",
            "00;00:00:00",
            "00:00:00;00;",
            "٣:0:0:0",
            "00:00:00:00\n00",
        ] {
            assert!(
                Timecode::parse(bad, Fps::F25).is_err(),
                "{bad:?} must not parse"
            );
        }
        // 11-digit hours
        assert!(Timecode::parse("12345678901:00:00:00", Fps::F25).is_err());
        // Leading zeros in hours are fine.
        assert_eq!(tc("000:0:0:0", Fps::F25).to_frame(Fps::F25).unwrap(), 0);
    }

    #[test]
    fn parse_reports_which_field_is_out_of_range() {
        let field = |text: &str| match Timecode::parse(text, Fps::F25) {
            Err(TimecodeError::FieldOutOfRange { field, .. }) => field,
            other => panic!("{text:?} gave {other:?}"),
        };
        assert_eq!(field("0:60:0:0"), "minutes");
        assert_eq!(field("0:0:60:0"), "seconds");
        assert_eq!(field("0:0:0:25"), "frames");
    }

    #[test]
    fn semicolon_requires_a_drop_frame_rate() {
        assert_eq!(
            Timecode::parse("00:00:01;00", Fps::F30),
            Err(TimecodeError::DropMismatch)
        );
        assert!(Timecode::parse("00:00:01;00", Fps::F29_97Df).is_ok());
    }

    #[test]
    fn time_conversions_agree_with_frames() {
        let fps = Fps::F25;
        let label = Timecode::from_time(ShowTime::from_millis(1_000), fps);
        assert_eq!(label.to_string(), "00:00:01:00");
        assert_eq!(label.to_time(fps).unwrap(), ShowTime::from_secs(1));
        // Mid-frame time lands on the frame that contains it.
        assert_eq!(
            Timecode::from_time(ShowTime::from_millis(1_039), fps).to_string(),
            "00:00:01:00"
        );
    }

    #[test]
    fn negative_time_maps_to_negative_label() {
        let fps = Fps::F25;
        let label = Timecode::from_time(ShowTime::from_secs(-1), fps);
        assert_eq!(label.to_string(), "-00:00:01:00");
        assert_eq!(label.to_time(fps).unwrap(), ShowTime::from_secs(-1));
    }

    #[test]
    fn adds_frames_across_boundaries() {
        let fps = Fps::F29_97Df;
        let start = tc("00:00:59;29", fps);
        assert_eq!(
            start.checked_add_frames(1, fps).unwrap().to_string(),
            "00:01:00;02"
        );
        assert_eq!(
            start.checked_add_frames(-30, fps).unwrap().to_string(),
            "00:00:58;29"
        );
        assert_eq!(
            start.checked_add_frames(-1800, fps).unwrap().to_string(),
            "-00:00:00;01"
        );
        assert_eq!(
            start.checked_add_frames(i64::MAX, fps),
            Err(TimecodeError::Overflow)
        );
    }

    #[test]
    fn accessors_expose_the_fields() {
        let l = Timecode::new(12, 34, 56, 7, Fps::F29_97Df).unwrap();
        assert_eq!(
            (l.hours(), l.minutes(), l.seconds(), l.frames()),
            (12, 34, 56, 7)
        );
        assert!(l.is_drop());
        assert!(!l.is_negative());
        assert!(!Timecode::new(0, 0, 0, 0, Fps::F25).unwrap().is_drop());
    }

    #[test]
    fn extreme_hours_overflow_cleanly() {
        let huge = Timecode::new(u64::MAX, 0, 0, 0, Fps::F25).unwrap();
        assert_eq!(huge.to_frame(Fps::F25), Err(TimecodeError::Overflow));
        assert_eq!(huge.to_time(Fps::F25), Err(TimecodeError::Overflow));
        // i64::MIN has no positive counterpart but must not panic.
        let _ = Timecode::from_frame(i64::MIN, Fps::F29_97Df);
        let _ = Timecode::from_frame(i64::MAX, Fps::F29_97Df);
    }
}
