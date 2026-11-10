//! Show time taken from the audio device while music plays.
//!
//! The system clock and the audio device's clock run at slightly different rates: a
//! consumer interface is typically within 50 ppm of nominal, which over a 30-minute set is
//! about 90 ms. If cues were scheduled on the system clock while the music played on the
//! device's clock, the two would drift apart by that much by the end of a song, and the
//! audience would see it.
//!
//! So while audio is playing, the device is the master: the engine asks for the show
//! position implied by how many frames the device has consumed. The device's count is
//! advanced by its own hardware clock, so it *is* the music.
//!
//! When the device is silent, stopped, or gone, the engine falls back to its monotonic
//! clock at the last known position, so the show never jumps and never stops.
//!
//! The trait exists so `hs-engine` does not depend on `hs-audio`: the desktop app wires the
//! real device in, and the tests here use a fake.

use hs_clock::MonoTime;
use hs_timecode::ShowTime;

use crate::SendProbe;

/// What the engine needs from an audio device.
pub trait AudioClock: Send + Sync + std::fmt::Debug {
    /// Show position implied by the device, if the device is currently playing and its
    /// clock is usable. `None` means "use the monotonic clock".
    fn position(&self, now: MonoTime) -> Option<ShowTime>;

    /// Output latency in show time: what is still buffered and not yet heard. The engine
    /// adds this so cues line up with what the audience hears, not with what was written.
    fn latency(&self) -> ShowTime {
        ShowTime::ZERO
    }

    /// A short name for logs and the UI ("MacBook Pro Speakers").
    fn name(&self) -> String {
        "none".to_owned()
    }

    /// True while the device is the authoritative clock.
    fn is_master(&self) -> bool {
        false
    }

    /// Called by the engine when it wants the source switched, e.g. an operator chose
    /// "follow the music" or "follow the system clock".
    fn set_enabled(&self, _enabled: bool) {}
}

/// No audio: show time always comes from the monotonic clock.
#[derive(Debug, Default)]
pub struct NoAudio;

impl AudioClock for NoAudio {
    fn position(&self, _now: MonoTime) -> Option<ShowTime> {
        None
    }
}

/// A scripted clock for tests: returns fixed positions and can be told to "fail".
#[derive(Debug, Default)]
pub struct FakeAudioClock {
    position: std::sync::Mutex<Option<ShowTime>>,
    latency: std::sync::Mutex<ShowTime>,
    master: std::sync::atomic::AtomicBool,
    probes: std::sync::Mutex<Vec<SendProbe>>,
}

impl FakeAudioClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_position(&self, position: Option<ShowTime>) {
        *self
            .position
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = position;
    }

    pub fn set_latency(&self, latency: ShowTime) {
        *self
            .latency
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = latency;
    }

    pub fn probes(&self) -> Vec<SendProbe> {
        self.probes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl AudioClock for FakeAudioClock {
    fn position(&self, _now: MonoTime) -> Option<ShowTime> {
        *self
            .position
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn latency(&self) -> ShowTime {
        *self
            .latency
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn name(&self) -> String {
        "fake".to_owned()
    }

    fn is_master(&self) -> bool {
        self.master.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn set_enabled(&self, enabled: bool) {
        self.master
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Convert the audio device's fought count into show time.
///
/// `anchor_mono`/`anchor_show` is the moment playback started: the device's frame counter
/// counts from zero there. `frames` is how many frames the device has consumed, and `rate`
/// its sample rate. Saturates rather than panicking on absurd values.
pub fn show_time_from_frames(anchor_show: ShowTime, frames: u64, rate: u32) -> ShowTime {
    if rate == 0 {
        return anchor_show;
    }
    let nanos = i128::from(frames) * 1_000_000_000 / i128::from(rate);
    anchor_show.saturating_add(ShowTime::from_nanos(
        i64::try_from(nanos).unwrap_or(i64::MAX),
    ))
}

/// Show time minus what the device has not played yet.
///
/// Clamped at zero: `ShowTime` is signed (a cue can sit before the start of a show), so
/// `saturating_sub` alone would happily return a negative position here.
pub fn heard(shown: ShowTime, latency: ShowTime) -> ShowTime {
    (shown - latency).max(ShowTime::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_become_show_time() {
        assert_eq!(
            show_time_from_frames(ShowTime::ZERO, 48_000, 48_000),
            ShowTime::from_secs(1)
        );
        assert_eq!(
            show_time_from_frames(ShowTime::from_secs(10), 24_000, 48_000),
            ShowTime::from_millis(10_500)
        );
        assert_eq!(
            show_time_from_frames(ShowTime::ZERO, 0, 48_000),
            ShowTime::ZERO
        );
        assert_eq!(
            show_time_from_frames(ShowTime::from_secs(3), 100, 0),
            ShowTime::from_secs(3),
            "unknown rate keeps the anchor"
        );
        assert_eq!(
            show_time_from_frames(ShowTime::MAX, 48_000, 48_000),
            ShowTime::MAX,
            "saturates"
        );
    }

    #[test]
    fn latency_is_subtracted_without_going_negative() {
        assert_eq!(
            heard(ShowTime::from_millis(1000), ShowTime::from_millis(30)),
            ShowTime::from_millis(970)
        );
        assert_eq!(
            heard(ShowTime::from_millis(10), ShowTime::from_millis(30)),
            ShowTime::ZERO
        );
        assert_eq!(
            heard(ShowTime::from_millis(1000), ShowTime::ZERO),
            ShowTime::from_millis(1000)
        );
    }

    #[test]
    fn the_absence_of_audio_never_claims_a_position() {
        let none = NoAudio;
        assert!(none.position(MonoTime::from_nanos(123)).is_none());
        assert!(!none.is_master());
        assert_eq!(none.latency(), ShowTime::ZERO);
        assert_eq!(none.name(), "none");
        none.set_enabled(true);
    }

    #[test]
    fn the_fake_clock_follows_its_script() {
        let fake = FakeAudioClock::new();
        assert!(fake.position(MonoTime::ZERO).is_none());
        fake.set_position(Some(ShowTime::from_secs(5)));
        fake.set_latency(ShowTime::from_millis(12));
        assert_eq!(fake.position(MonoTime::ZERO), Some(ShowTime::from_secs(5)));
        assert_eq!(fake.latency(), ShowTime::from_millis(12));
        assert!(!fake.is_master());
        fake.set_enabled(true);
        assert!(fake.is_master());
        fake.set_position(None);
        assert!(fake.position(MonoTime::ZERO).is_none());
        assert!(fake.probes().is_empty());
        assert_eq!(fake.name(), "fake");
    }

    #[test]
    fn drifting_by_fifty_ppm_over_half_an_hour_is_ninety_milliseconds() {
        // The number that motivates this module.
        let rate = 48_000u32;
        let nominal = 30.0 * 60.0 * f64::from(rate);
        let actual = nominal * (1.0 - 50e-6);
        let drift_ms = (nominal - actual) / f64::from(rate) * 1000.0;
        assert!((drift_ms - 90.0).abs() < 1.0, "{drift_ms}");
    }
}
