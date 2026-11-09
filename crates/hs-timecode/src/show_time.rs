use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use serde::{Deserialize, Serialize};

/// A position on the show timeline in nanoseconds. May be negative.
///
/// Arithmetic saturates instead of panicking: a live show must never crash on an
/// absurd offset typed into a text box.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ShowTime(i64);

const NANOS_PER_MILLI: i64 = 1_000_000;
const NANOS_PER_SEC: i64 = 1_000_000_000;

impl ShowTime {
    pub const ZERO: Self = Self(0);
    pub const MIN: Self = Self(i64::MIN);
    pub const MAX: Self = Self(i64::MAX);

    pub const fn from_nanos(ns: i64) -> Self {
        Self(ns)
    }

    pub const fn from_millis(ms: i64) -> Self {
        Self(ms.saturating_mul(NANOS_PER_MILLI))
    }

    pub const fn from_secs(s: i64) -> Self {
        Self(s.saturating_mul(NANOS_PER_SEC))
    }

    pub const fn as_nanos(self) -> i64 {
        self.0
    }

    /// Seconds as a float, for display and UI only. Never use it for scheduling.
    #[allow(clippy::cast_precision_loss)]
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1e9
    }

    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }
}

impl Add for ShowTime {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        self.saturating_add(rhs)
    }
}

impl Sub for ShowTime {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self.saturating_sub(rhs)
    }
}

impl Neg for ShowTime {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.saturating_neg())
    }
}

impl AddAssign for ShowTime {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

impl SubAssign for ShowTime {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_and_accessors() {
        assert_eq!(ShowTime::from_secs(2).as_nanos(), 2_000_000_000);
        assert_eq!(ShowTime::from_millis(-3).as_nanos(), -3_000_000);
        assert_eq!(ShowTime::from_nanos(7), ShowTime::from_nanos(7));
        assert_eq!(ShowTime::default(), ShowTime::ZERO);
        assert!((ShowTime::from_millis(1500).as_secs_f64() - 1.5).abs() < 1e-12);
        assert!(ShowTime::from_nanos(-1).is_negative());
        assert!(!ShowTime::ZERO.is_negative());
    }

    #[test]
    fn arithmetic_works() {
        let a = ShowTime::from_secs(5);
        let b = ShowTime::from_secs(2);
        assert_eq!(a + b, ShowTime::from_secs(7));
        assert_eq!(b - a, ShowTime::from_secs(-3));
        assert_eq!(-a, ShowTime::from_secs(-5));
        let mut c = a;
        c += b;
        c -= ShowTime::from_secs(1);
        assert_eq!(c, ShowTime::from_secs(6));
    }

    #[test]
    fn arithmetic_saturates() {
        assert_eq!(ShowTime::MAX + ShowTime::from_nanos(1), ShowTime::MAX);
        assert_eq!(ShowTime::MIN - ShowTime::from_nanos(1), ShowTime::MIN);
        assert_eq!(-ShowTime::MIN, ShowTime::MAX);
        assert_eq!(ShowTime::from_secs(i64::MAX), ShowTime::MAX);
        assert_eq!(ShowTime::from_millis(i64::MIN), ShowTime::MIN);
    }

    #[test]
    fn serializes_as_plain_integer() {
        assert_eq!(
            serde_json::to_string(&ShowTime::from_nanos(42)).unwrap(),
            "42"
        );
        let back: ShowTime = serde_json::from_str("-9").unwrap();
        assert_eq!(back, ShowTime::from_nanos(-9));
    }
}
