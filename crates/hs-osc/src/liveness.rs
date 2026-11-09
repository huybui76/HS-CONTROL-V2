//! Is Resolume talking to us? Tracks the last time any packet arrived from each source.
//! Pure and clock-free: callers pass times in.

use std::collections::HashMap;
use std::net::IpAddr;

use hs_clock::MonoTime;
use hs_timecode::ShowTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// Nothing has ever been received.
    Never,
    /// Something arrived within the timeout.
    Alive,
    /// Something arrived before, but not recently.
    Stale,
}

#[derive(Debug, Default)]
pub struct LivenessTracker {
    last: HashMap<IpAddr, MonoTime>,
}

impl LivenessTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn heard(&mut self, from: IpAddr, at: MonoTime) {
        // Keep the newest reading even if a reordered call passes an older time.
        let slot = self.last.entry(from).or_insert(at);
        if at > *slot {
            *slot = at;
        }
    }

    pub fn last_heard(&self, from: IpAddr) -> Option<MonoTime> {
        self.last.get(&from).copied()
    }

    pub fn status_of(&self, from: IpAddr, now: MonoTime, timeout: ShowTime) -> Liveness {
        match self.last.get(&from) {
            None => Liveness::Never,
            Some(&at) if now.elapsed_since(at) <= timeout => Liveness::Alive,
            Some(_) => Liveness::Stale,
        }
    }

    /// How many known sources are alive out of how many were ever heard: the "RES 1/1" badge.
    pub fn summary(&self, now: MonoTime, timeout: ShowTime) -> (usize, usize) {
        let alive = self
            .last
            .values()
            .filter(|&&at| now.elapsed_since(at) <= timeout)
            .count();
        (alive, self.last.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 1));
    const B: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 2));

    fn t(ms: u64) -> MonoTime {
        MonoTime::from_nanos(ms * 1_000_000)
    }

    #[test]
    fn walks_through_never_alive_stale() {
        let timeout = ShowTime::from_secs(2);
        let mut l = LivenessTracker::new();
        assert_eq!(l.status_of(A, t(0), timeout), Liveness::Never);
        l.heard(A, t(1000));
        assert_eq!(l.status_of(A, t(1000), timeout), Liveness::Alive);
        assert_eq!(l.status_of(A, t(3000), timeout), Liveness::Alive); // exactly at the limit
        assert_eq!(l.status_of(A, t(3001), timeout), Liveness::Stale);
        l.heard(A, t(3500));
        assert_eq!(l.status_of(A, t(3501), timeout), Liveness::Alive);
    }

    #[test]
    fn summary_counts_alive_over_known() {
        let timeout = ShowTime::from_secs(1);
        let mut l = LivenessTracker::new();
        assert_eq!(l.summary(t(0), timeout), (0, 0));
        l.heard(A, t(0));
        l.heard(B, t(5000));
        assert_eq!(l.summary(t(5100), timeout), (1, 2));
        assert_eq!(l.summary(t(5000), timeout), (1, 2));
        assert_eq!(l.summary(t(7000), timeout), (0, 2));
    }

    #[test]
    fn older_readings_do_not_rewind_the_last_heard_time() {
        let mut l = LivenessTracker::new();
        l.heard(A, t(500));
        l.heard(A, t(100));
        assert_eq!(l.last_heard(A), Some(t(500)));
        assert_eq!(l.last_heard(B), None);
    }

    #[test]
    fn a_future_reading_counts_as_alive() {
        let mut l = LivenessTracker::new();
        l.heard(A, t(10_000));
        assert_eq!(
            l.status_of(A, t(5), ShowTime::from_secs(1)),
            Liveness::Alive
        );
    }
}
