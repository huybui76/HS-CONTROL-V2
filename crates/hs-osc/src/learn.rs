//! OSC learn: collect the addresses a controller or Resolume sent during a window and rank
//! them, so the user can wiggle a fader and pick the address that moved.
//!
//! Pure data structure, no I/O and no clock: callers pass the receive time in.

use std::collections::HashMap;

use hs_clock::MonoTime;
use hs_timecode::ShowTime;

use crate::arg::Arg;

/// Max distinct addresses kept. Resolume can send thousands; the learn UI needs few.
pub const MAX_LEARNED_ADDRESSES: usize = 512;
/// Max values remembered per address.
pub const MAX_VALUES_PER_ADDRESS: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct LearnedAddress {
    pub address: String,
    pub count: u64,
    pub first_seen: MonoTime,
    pub last_seen: MonoTime,
    /// Arguments of the most recent message.
    pub last_args: Vec<Arg>,
    /// First numeric value of each message with a float argument, in arrival order,
    /// with its receive time. Used to rebuild a Float curve.
    pub values: Vec<(MonoTime, f32)>,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

impl LearnedAddress {
    /// Whether the address looks like a continuous control (a fader or knob).
    pub fn looks_continuous(&self) -> bool {
        self.values.len() >= 2 && self.min != self.max
    }
}

#[derive(Debug, Default)]
pub struct LearnSession {
    entries: HashMap<String, LearnedAddress>,
    dropped_addresses: u64,
}

impl LearnSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.dropped_addresses = 0;
    }

    /// Addresses that did not fit under [`MAX_LEARNED_ADDRESSES`].
    pub fn dropped_addresses(&self) -> u64 {
        self.dropped_addresses
    }

    pub fn record(&mut self, at: MonoTime, address: &str, args: &[Arg]) {
        if !self.entries.contains_key(address) {
            if self.entries.len() >= MAX_LEARNED_ADDRESSES {
                self.dropped_addresses += 1;
                return;
            }
            self.entries.insert(
                address.to_owned(),
                LearnedAddress {
                    address: address.to_owned(),
                    count: 0,
                    first_seen: at,
                    last_seen: at,
                    last_args: Vec::new(),
                    values: Vec::new(),
                    min: None,
                    max: None,
                },
            );
        }
        let Some(entry) = self.entries.get_mut(address) else {
            return;
        };
        entry.count += 1;
        entry.last_seen = at;
        entry.last_args = args.to_vec();
        let number = args
            .iter()
            .find(|a| a.is_float() && a.is_finite())
            .and_then(Arg::as_f32);
        if let Some(v) = number {
            if entry.values.len() < MAX_VALUES_PER_ADDRESS {
                entry.values.push((at, v));
            }
            entry.min = Some(entry.min.map_or(v, |m| m.min(v)));
            entry.max = Some(entry.max.map_or(v, |m| m.max(v)));
        }
    }

    /// Addresses ranked for the picker: moving controls first, then by message count,
    /// then by address so the order is stable.
    pub fn ranked(&self) -> Vec<LearnedAddress> {
        let mut list: Vec<_> = self.entries.values().cloned().collect();
        list.sort_by(|a, b| {
            b.looks_continuous()
                .cmp(&a.looks_continuous())
                .then(b.count.cmp(&a.count))
                .then_with(|| a.address.cmp(&b.address))
        });
        list
    }

    pub fn get(&self, address: &str) -> Option<&LearnedAddress> {
        self.entries.get(address)
    }
}

/// One point of a recorded curve, relative to the first sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    pub at: ShowTime,
    pub value: f32,
}

/// Turn raw samples into a curve: times relative to the first sample, consecutive
/// duplicates removed, and at most `max_points` kept (evenly thinned, first and last
/// always kept). Returns an empty curve for fewer than one sample.
pub fn curve_from_values(values: &[(MonoTime, f32)], max_points: usize) -> Vec<CurvePoint> {
    let Some(&(origin, _)) = values.first() else {
        return Vec::new();
    };
    let mut points: Vec<CurvePoint> = Vec::with_capacity(values.len());
    for &(at, value) in values {
        if points
            .last()
            .is_some_and(|p| (p.value - value).abs() <= f32::EPSILON)
        {
            continue;
        }
        points.push(CurvePoint {
            at: at.elapsed_since(origin),
            value,
        });
    }
    // A flat run still needs its last time so the curve keeps its duration.
    if let (Some(&(last_at, last_value)), Some(tail)) = (values.last(), points.last()) {
        let end = last_at.elapsed_since(origin);
        if end > tail.at {
            points.push(CurvePoint {
                at: end,
                value: last_value,
            });
        }
    }
    if max_points >= 2 && points.len() > max_points {
        let last = points.len() - 1;
        let mut thinned = Vec::with_capacity(max_points);
        for i in 0..max_points {
            // Index i of max_points maps onto 0..=last, endpoints included.
            thinned.push(points[i * last / (max_points - 1)]);
        }
        thinned.dedup_by(|a, b| a.at == b.at);
        return thinned;
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ms: u64) -> MonoTime {
        MonoTime::from_nanos(ms * 1_000_000)
    }

    #[test]
    fn counts_and_remembers_the_last_args() {
        let mut s = LearnSession::new();
        s.record(t(1), "/a", &[Arg::Int(1)]);
        s.record(t(2), "/a", &[Arg::Int(0)]);
        let a = s.get("/a").unwrap();
        assert_eq!(a.count, 2);
        assert_eq!((a.first_seen, a.last_seen), (t(1), t(2)));
        assert_eq!(a.last_args, vec![Arg::Int(0)]);
        assert!(a.values.is_empty(), "ints are triggers, not curve samples");
        assert!(!a.looks_continuous());
    }

    #[test]
    fn float_values_build_a_range() {
        let mut s = LearnSession::new();
        for (ms, v) in [(0, 0.1), (10, 0.9), (20, 0.4)] {
            s.record(t(ms), "/fader", &[Arg::Float(v)]);
        }
        let a = s.get("/fader").unwrap();
        assert_eq!((a.min, a.max), (Some(0.1), Some(0.9)));
        assert_eq!(a.values.len(), 3);
        assert!(a.looks_continuous());
    }

    #[test]
    fn non_finite_floats_are_ignored() {
        let mut s = LearnSession::new();
        s.record(t(0), "/f", &[Arg::Float(f32::NAN)]);
        s.record(t(1), "/f", &[Arg::Float(f32::INFINITY)]);
        assert_eq!(s.get("/f").unwrap().count, 2);
        assert!(s.get("/f").unwrap().values.is_empty());
    }

    #[test]
    fn a_constant_float_is_not_continuous() {
        let mut s = LearnSession::new();
        s.record(t(0), "/f", &[Arg::Float(0.5)]);
        s.record(t(1), "/f", &[Arg::Float(0.5)]);
        assert!(!s.get("/f").unwrap().looks_continuous());
    }

    #[test]
    fn ranking_puts_moving_controls_first_then_busy_then_alphabetical() {
        let mut s = LearnSession::new();
        for _ in 0..50 {
            s.record(t(0), "/busy_trigger", &[Arg::Int(1)]);
        }
        s.record(t(0), "/z_fader", &[Arg::Float(0.0)]);
        s.record(t(1), "/z_fader", &[Arg::Float(1.0)]);
        s.record(t(0), "/b", &[Arg::Int(1)]);
        s.record(t(0), "/a", &[Arg::Int(1)]);
        let order: Vec<_> = s.ranked().into_iter().map(|e| e.address).collect();
        assert_eq!(order, ["/z_fader", "/busy_trigger", "/a", "/b"]);
    }

    #[test]
    fn address_count_is_bounded() {
        let mut s = LearnSession::new();
        for i in 0..MAX_LEARNED_ADDRESSES + 10 {
            s.record(t(0), &format!("/a/{i}"), &[]);
        }
        assert_eq!(s.ranked().len(), MAX_LEARNED_ADDRESSES);
        assert_eq!(s.dropped_addresses(), 10);
        // Known addresses keep updating after the cap.
        s.record(t(1), "/a/0", &[]);
        assert_eq!(s.get("/a/0").unwrap().count, 2);
        s.clear();
        assert!(s.ranked().is_empty());
        assert_eq!(s.dropped_addresses(), 0);
    }

    #[test]
    fn value_count_is_bounded() {
        let mut s = LearnSession::new();
        for i in 0..MAX_VALUES_PER_ADDRESS + 100 {
            s.record(t(i as u64), "/f", &[Arg::Float((i % 7) as f32)]);
        }
        assert_eq!(s.get("/f").unwrap().values.len(), MAX_VALUES_PER_ADDRESS);
    }

    #[test]
    fn curve_is_relative_deduplicated_and_keeps_its_duration() {
        let values = [
            (t(100), 0.0),
            (t(110), 0.0),
            (t(120), 0.5),
            (t(130), 0.5),
            (t(140), 0.5),
        ];
        let curve = curve_from_values(&values, 100);
        let times: Vec<_> = curve.iter().map(|p| p.at.as_nanos() / 1_000_000).collect();
        let vals: Vec<_> = curve.iter().map(|p| p.value).collect();
        assert_eq!(times, [0, 20, 40]);
        assert_eq!(vals, [0.0, 0.5, 0.5]);
    }

    #[test]
    fn curve_edge_cases() {
        assert!(curve_from_values(&[], 10).is_empty());
        let one = curve_from_values(&[(t(5), 0.3)], 10);
        assert_eq!(
            one,
            vec![CurvePoint {
                at: ShowTime::ZERO,
                value: 0.3
            }]
        );
    }

    #[test]
    fn curve_thinning_keeps_endpoints() {
        let values: Vec<_> = (0..1000).map(|i| (t(i), (i % 2) as f32)).collect();
        let curve = curve_from_values(&values, 16);
        assert_eq!(curve.len(), 16);
        assert_eq!(curve[0].at, ShowTime::ZERO);
        assert_eq!(curve[15].at, ShowTime::from_millis(999));
        assert!(curve.windows(2).all(|w| w[0].at < w[1].at));
    }
}
