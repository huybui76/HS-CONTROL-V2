use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hs_timecode::ShowTime;
use serde::{Deserialize, Serialize};

/// A reading of a monotonic clock, in nanoseconds since that clock's own origin.
///
/// It only means something when compared with another reading of the same clock.
/// It is deliberately a different type from [`ShowTime`] so the two cannot be mixed up.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct MonoTime(u64);

impl MonoTime {
    pub const ZERO: Self = Self(0);

    pub const fn from_nanos(ns: u64) -> Self {
        Self(ns)
    }

    pub const fn as_nanos(self) -> u64 {
        self.0
    }

    /// This reading moved by `delta` (negative goes back). Saturates at 0 and `u64::MAX`.
    pub fn offset_by(self, delta: ShowTime) -> Self {
        let ns = delta.as_nanos();
        if ns >= 0 {
            Self(self.0.saturating_add(ns.unsigned_abs()))
        } else {
            Self(self.0.saturating_sub(ns.unsigned_abs()))
        }
    }

    /// Time elapsed since `earlier`. Never negative: if `earlier` is in the future
    /// (a misbehaving clock) the result is zero. Saturates at `ShowTime::MAX`.
    pub fn elapsed_since(self, earlier: Self) -> ShowTime {
        let ns = self.0.saturating_sub(earlier.0);
        ShowTime::from_nanos(i64::try_from(ns).unwrap_or(i64::MAX))
    }
}

/// A source of monotonic time. Everything that needs "now" asks one of these, never
/// `SystemTime`, so tests can drive time by hand.
pub trait Clock: Send + Sync {
    fn now(&self) -> MonoTime;
}

impl<T: Clock + ?Sized> Clock for Arc<T> {
    fn now(&self) -> MonoTime {
        (**self).now()
    }
}

impl<T: Clock + ?Sized> Clock for &T {
    fn now(&self) -> MonoTime {
        (**self).now()
    }
}

/// The real clock: `Instant`, which never goes backwards and ignores wall-clock changes.
#[derive(Debug, Clone, Copy)]
pub struct InternalClock {
    origin: Instant,
}

impl InternalClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }

    /// A clock whose zero is `origin`. Lets several components (engine, simulator,
    /// benchmark) share one timebase.
    pub fn with_origin(origin: Instant) -> Self {
        Self { origin }
    }

    pub fn origin(&self) -> Instant {
        self.origin
    }
}

impl Default for InternalClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for InternalClock {
    fn now(&self) -> MonoTime {
        MonoTime(u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX))
    }
}

/// A clock that only moves when told to. Clones share the same time, so a test can keep
/// one handle and give another to the code under test.
#[derive(Debug, Clone, Default)]
pub struct FakeClock {
    ns: Arc<AtomicU64>,
}

impl FakeClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn advance_nanos(&self, ns: u64) {
        // Saturating add via a CAS loop: a test must not wrap around.
        let mut current = self.ns.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(ns);
            match self
                .ns
                .compare_exchange_weak(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }

    pub fn advance(&self, by: Duration) {
        self.advance_nanos(u64::try_from(by.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Jump to an absolute reading (may go backwards; used to test misbehaving clocks).
    pub fn set(&self, to: MonoTime) {
        self.ns.store(to.as_nanos(), Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> MonoTime {
        MonoTime(self.ns.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_time_elapsed_is_clamped() {
        let a = MonoTime::from_nanos(100);
        let b = MonoTime::from_nanos(350);
        assert_eq!(b.elapsed_since(a), ShowTime::from_nanos(250));
        assert_eq!(a.elapsed_since(b), ShowTime::ZERO);
        assert_eq!(
            MonoTime::from_nanos(u64::MAX).elapsed_since(MonoTime::ZERO),
            ShowTime::MAX
        );
        assert_eq!(MonoTime::default(), MonoTime::ZERO);
    }

    #[test]
    fn offset_by_moves_both_ways_and_saturates() {
        let t = MonoTime::from_nanos(1_000);
        assert_eq!(
            t.offset_by(ShowTime::from_nanos(500)),
            MonoTime::from_nanos(1_500)
        );
        assert_eq!(
            t.offset_by(ShowTime::from_nanos(-400)),
            MonoTime::from_nanos(600)
        );
        assert_eq!(t.offset_by(ShowTime::from_nanos(-5_000)), MonoTime::ZERO);
        assert_eq!(t.offset_by(ShowTime::MIN), MonoTime::ZERO);
        let top = MonoTime::from_nanos(u64::MAX - 1);
        assert_eq!(top.offset_by(ShowTime::MAX), MonoTime::from_nanos(u64::MAX));
    }

    #[test]
    fn fake_clock_moves_only_when_told() {
        let clock = FakeClock::new();
        assert_eq!(clock.now(), MonoTime::ZERO);
        clock.advance(Duration::from_millis(5));
        clock.advance_nanos(7);
        assert_eq!(clock.now(), MonoTime::from_nanos(5_000_007));
        clock.set(MonoTime::from_nanos(1));
        assert_eq!(clock.now(), MonoTime::from_nanos(1));
    }

    #[test]
    fn fake_clock_clones_share_time() {
        let a = FakeClock::new();
        let b = a.clone();
        a.advance_nanos(10);
        assert_eq!(b.now(), MonoTime::from_nanos(10));
    }

    #[test]
    fn fake_clock_saturates() {
        let clock = FakeClock::new();
        clock.advance_nanos(u64::MAX);
        clock.advance_nanos(5);
        assert_eq!(clock.now(), MonoTime::from_nanos(u64::MAX));
        clock.set(MonoTime::ZERO);
        clock.advance(Duration::MAX);
        assert_eq!(clock.now(), MonoTime::from_nanos(u64::MAX));
    }

    #[test]
    fn internal_clock_is_monotonic_and_moves() {
        let clock = InternalClock::default();
        let mut last = clock.now();
        for _ in 0..1000 {
            let now = clock.now();
            assert!(now >= last);
            last = now;
        }
        std::thread::sleep(Duration::from_millis(2));
        assert!(clock.now().elapsed_since(last) >= ShowTime::from_millis(2));
    }

    #[test]
    fn clocks_can_share_an_origin() {
        let origin = Instant::now();
        let a = InternalClock::with_origin(origin);
        let b = InternalClock::with_origin(origin);
        assert_eq!(a.origin(), b.origin());
        std::thread::sleep(Duration::from_millis(2));
        let (ta, tb) = (a.now().as_nanos(), b.now().as_nanos());
        assert!(ta >= 2_000_000 && tb >= ta, "{ta} {tb}");
    }

    #[test]
    fn smart_pointers_forward_to_the_clock() {
        let clock = FakeClock::new();
        clock.advance_nanos(3);
        let arc: Arc<dyn Clock> = Arc::new(clock.clone());
        assert_eq!(arc.now(), MonoTime::from_nanos(3));
        let by_ref: &dyn Clock = &clock;
        assert_eq!(Clock::now(&by_ref), MonoTime::from_nanos(3));
    }

    #[test]
    fn mono_time_serializes_as_integer() {
        assert_eq!(
            serde_json::to_string(&MonoTime::from_nanos(9)).unwrap(),
            "9"
        );
    }
}
