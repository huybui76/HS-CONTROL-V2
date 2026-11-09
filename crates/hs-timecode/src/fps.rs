use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::show_time::ShowTime;

const NANOS_PER_SEC: i128 = 1_000_000_000;

/// Supported frame rates. Fractional rates are exact rationals, never floats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Fps {
    #[serde(rename = "23.976")]
    F23_976,
    #[serde(rename = "24")]
    F24,
    #[serde(rename = "25")]
    F25,
    /// 29.97 non-drop (labels run slowly away from wall clock).
    #[serde(rename = "29.97")]
    F29_97,
    /// 29.97 drop-frame (labels track wall clock).
    #[serde(rename = "29.97df")]
    F29_97Df,
    #[serde(rename = "30")]
    F30,
}

impl Fps {
    pub const ALL: [Fps; 6] = [
        Fps::F23_976,
        Fps::F24,
        Fps::F25,
        Fps::F29_97,
        Fps::F29_97Df,
        Fps::F30,
    ];

    /// Numerator of the exact rate in frames per second.
    pub const fn numerator(self) -> u32 {
        match self {
            Fps::F23_976 => 24_000,
            Fps::F24 => 24,
            Fps::F25 => 25,
            Fps::F29_97 | Fps::F29_97Df => 30_000,
            Fps::F30 => 30,
        }
    }

    /// Denominator of the exact rate (1001 for the NTSC family).
    pub const fn denominator(self) -> u32 {
        match self {
            Fps::F23_976 | Fps::F29_97 | Fps::F29_97Df => 1001,
            Fps::F24 | Fps::F25 | Fps::F30 => 1,
        }
    }

    /// Frames per timecode second: the highest frame number shown is `nominal() - 1`.
    pub const fn nominal(self) -> u32 {
        match self {
            Fps::F23_976 | Fps::F24 => 24,
            Fps::F25 => 25,
            Fps::F29_97 | Fps::F29_97Df | Fps::F30 => 30,
        }
    }

    pub const fn is_drop(self) -> bool {
        matches!(self, Fps::F29_97Df)
    }

    /// Time at which `frame` starts: the first nanosecond that belongs to it.
    ///
    /// Rounded up, so `time_to_frame(frame_to_time(n)) == n` always holds. Saturates at
    /// the `ShowTime` limits.
    pub fn frame_to_time(self, frame: i64) -> ShowTime {
        let num = i128::from(self.numerator());
        let den = i128::from(self.denominator());
        let scaled = i128::from(frame) * den * NANOS_PER_SEC;
        // ceil(scaled / num) for positive num.
        let ns = -((-scaled).div_euclid(num));
        ShowTime::from_nanos(i64::try_from(ns).unwrap_or(if ns < 0 { i64::MIN } else { i64::MAX }))
    }

    /// Frame that contains `time` (floor). Negative times give negative frames.
    pub fn time_to_frame(self, time: ShowTime) -> i64 {
        let num = i128::from(self.numerator());
        let den = i128::from(self.denominator());
        let frame = (i128::from(time.as_nanos()) * num).div_euclid(den * NANOS_PER_SEC);
        // |ns| * num / (den * 1e9) is far below i64::MAX for every supported rate.
        i64::try_from(frame).unwrap_or(if frame < 0 { i64::MIN } else { i64::MAX })
    }

    /// Start time of the frame nearest to `time` (half a frame rounds up).
    pub fn snap(self, time: ShowTime) -> ShowTime {
        let num = i128::from(self.numerator());
        let den = i128::from(self.denominator());
        let unit = den * NANOS_PER_SEC;
        let nearest = (2 * i128::from(time.as_nanos()) * num + unit).div_euclid(2 * unit);
        self.frame_to_time(i64::try_from(nearest).unwrap_or(0))
    }
}

impl fmt::Display for Fps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Fps::F23_976 => "23.976",
            Fps::F24 => "24",
            Fps::F25 => "25",
            Fps::F29_97 => "29.97",
            Fps::F29_97Df => "29.97df",
            Fps::F30 => "30",
        })
    }
}

/// Returned when a string is not one of the supported frame rates.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported frame rate {0:?}")]
pub struct ParseFpsError(pub String);

impl FromStr for Fps {
    type Err = ParseFpsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Fps::ALL
            .into_iter()
            .find(|fps| fps.to_string() == s)
            .ok_or_else(|| ParseFpsError(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_rates_are_exact() {
        assert_eq!(
            (Fps::F23_976.numerator(), Fps::F23_976.denominator()),
            (24_000, 1001)
        );
        assert_eq!(
            (Fps::F29_97.numerator(), Fps::F29_97.denominator()),
            (30_000, 1001)
        );
        assert_eq!((Fps::F25.numerator(), Fps::F25.denominator()), (25, 1));
        assert_eq!(Fps::F23_976.nominal(), 24);
        assert_eq!(Fps::F29_97Df.nominal(), 30);
        assert!(Fps::F29_97Df.is_drop());
        assert!(!Fps::F29_97.is_drop());
    }

    #[test]
    fn integer_rates_land_on_exact_nanoseconds() {
        assert_eq!(Fps::F25.frame_to_time(1), ShowTime::from_nanos(40_000_000));
        assert_eq!(Fps::F24.frame_to_time(24), ShowTime::from_secs(1));
        assert_eq!(Fps::F30.frame_to_time(-30), ShowTime::from_secs(-1));
    }

    #[test]
    fn ntsc_frame_duration_rounds_up() {
        // 1001 / 30000 s = 33_366_666.67 ns
        assert_eq!(
            Fps::F29_97.frame_to_time(1),
            ShowTime::from_nanos(33_366_667)
        );
        assert_eq!(Fps::F29_97.frame_to_time(30_000), ShowTime::from_secs(1001));
    }

    #[test]
    fn time_to_frame_floors_including_negatives() {
        let fps = Fps::F25;
        assert_eq!(fps.time_to_frame(ShowTime::from_nanos(39_999_999)), 0);
        assert_eq!(fps.time_to_frame(ShowTime::from_nanos(40_000_000)), 1);
        assert_eq!(fps.time_to_frame(ShowTime::from_nanos(-1)), -1);
        assert_eq!(fps.time_to_frame(ShowTime::from_nanos(-40_000_000)), -1);
        assert_eq!(fps.time_to_frame(ShowTime::from_nanos(-40_000_001)), -2);
    }

    #[test]
    fn snap_rounds_to_nearest_frame() {
        let fps = Fps::F25; // 40 ms frames
        assert_eq!(fps.snap(ShowTime::from_millis(19)), ShowTime::ZERO);
        assert_eq!(
            fps.snap(ShowTime::from_millis(20)),
            ShowTime::from_millis(40)
        );
        assert_eq!(
            fps.snap(ShowTime::from_millis(59)),
            ShowTime::from_millis(40)
        );
        assert_eq!(fps.snap(ShowTime::from_millis(-19)), ShowTime::ZERO);
        assert_eq!(
            fps.snap(ShowTime::from_millis(-21)),
            ShowTime::from_millis(-40)
        );
    }

    #[test]
    fn extreme_values_saturate_instead_of_panicking() {
        for fps in Fps::ALL {
            let _ = fps.frame_to_time(i64::MAX);
            let _ = fps.frame_to_time(i64::MIN);
            let _ = fps.time_to_frame(ShowTime::MAX);
            let _ = fps.time_to_frame(ShowTime::MIN);
            let _ = fps.snap(ShowTime::MAX);
            let _ = fps.snap(ShowTime::MIN);
        }
        assert_eq!(Fps::F25.frame_to_time(i64::MAX), ShowTime::MAX);
        assert_eq!(Fps::F25.frame_to_time(i64::MIN), ShowTime::MIN);
    }

    #[test]
    fn display_and_from_str_roundtrip() {
        for fps in Fps::ALL {
            assert_eq!(fps.to_string().parse::<Fps>().unwrap(), fps);
        }
        assert!("29.97 df".parse::<Fps>().is_err());
        assert!("".parse::<Fps>().is_err());
        assert_eq!(
            "60".parse::<Fps>().unwrap_err().to_string(),
            "unsupported frame rate \"60\""
        );
    }

    #[test]
    fn serde_uses_the_display_names() {
        for fps in Fps::ALL {
            let json = serde_json::to_string(&fps).unwrap();
            assert_eq!(json, format!("\"{fps}\""));
            assert_eq!(serde_json::from_str::<Fps>(&json).unwrap(), fps);
        }
    }
}
