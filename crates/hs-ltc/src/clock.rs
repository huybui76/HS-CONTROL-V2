//! Turning decoded LTC frames into a clock the show can follow.
//!
//! A raw decoder reports frames as it sees them; a show needs something steadier than that.
//! This module adds the behaviour an operator expects:
//!
//! * **Jam sync**: after a configurable number of consecutive, agreeing frames the clock
//!   locks and starts reporting a position.
//! * **Freewheel**: when frames stop arriving (a dropout, a damaged patch, a machine
//!   spooling), the clock keeps running for a configured number of frames before giving up,
//!   so a 200 ms gap does not stop a show.
//! * **No signal**: after the freewheel runs out the state is reported as
//!   [`LtcState::NoSignal`], which the UI shows as a yellow badge and the engine treats as
//!   "switch to the system clock".
//! * **Offset**: LTC reads the machine's timecode, which is rarely zero at the first cue.
//!   The offset maps it onto the folder's timeline.
//!
//! The clock is driven by *counts of decoded frames*, not by the system clock, so it is
//! testable without waiting: feed it frames and it advances.

use hs_timecode::{Fps, ShowTime};

use crate::decoder::Decoded;

/// What the show should believe about LTC right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LtcState {
    /// Not enough good frames yet, or the signal was lost.
    NoSignal,
    /// Frames are arriving and agree; the clock is locked.
    Locked,
    /// No frame arrived for a while, but not long enough to declare NoSignal: the clock is
    /// running on from the last frame so the show does not stutter.
    Freewheel,
}

impl LtcState {
    /// The badge colour the UI shows: green locked, yellow freewheeling or absent.
    pub fn is_good(self) -> bool {
        self == LtcState::Locked
    }
}

/// Settings, from the project's LTC configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockConfig {
    /// Consecutive agreeing frames needed before locking.
    pub jam_frames: u32,
    /// Frames the clock keeps running without input before NoSignal.
    pub freewheel_frames: u32,
    /// How far ahead of real time the clock may run before it is considered stuck.
    pub offset: ShowTime,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            jam_frames: 2,
            freewheel_frames: 10,
            offset: ShowTime::ZERO,
        }
    }
}

/// The clock itself.
#[derive(Debug, Clone)]
pub struct LtcClock {
    config: ClockConfig,
    fps: Fps,
    state: LtcState,
    /// Consecutive agreeing frames seen while not locked.
    agreeing: u32,
    /// The last frame accepted, in LTC frames.
    last_frame: Option<i64>,
    /// How many frames have been missed since the last accepted one.
    missed: u32,
    /// Set when a decoded frame disagreed with the previous one.
    glitches: u64,
    /// Frames accepted in total, for diagnostics.
    accepted: u64,
}

impl LtcClock {
    pub fn new(fps: Fps, config: ClockConfig) -> Self {
        Self {
            config,
            fps,
            state: LtcState::NoSignal,
            agreeing: 0,
            last_frame: None,
            missed: 0,
            glitches: 0,
            accepted: 0,
        }
    }

    pub fn state(&self) -> LtcState {
        self.state
    }

    pub fn glitches(&self) -> u64 {
        self.glitches
    }

    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    /// Feed one decoded frame. Returns whether the clock accepted it as the timeline.
    ///
    /// A frame is accepted when it is one frame after the last accepted one. A frame that
    /// repeats, goes backwards, or jumps by more than a few frames is treated as damage: it
    /// does not move the clock, because a wrong jump is the one failure this app must never
    /// have. A *backwards* stream (a tape spooling) is accepted and moves the clock
    /// backwards, because the operator can see that the machine is rewinding.
    pub fn on_frame(&mut self, decoded: &Decoded) -> bool {
        let Some(frame_index) = self.frame_index(decoded) else {
            self.glitches += 1;
            return false;
        };

        match self.last_frame {
            None => {
                self.agreeing += 1;
                if self.agreeing >= self.config.jam_frames {
                    self.lock(frame_index);
                    true
                } else {
                    // Hold the first frame as the reference but do not move the clock yet.
                    self.last_frame = Some(frame_index);
                    false
                }
            }
            Some(previous) => {
                let delta = frame_index - previous;
                // One frame forward is normal; two forward means one frame was missed but
                // the stream is still real; anything else is damage or a genuine jump,
                // which the operator should authorise rather than the decoder guessing.
                if delta == 1 || delta == 2 {
                    self.lock(frame_index);
                    true
                } else if (-2..0).contains(&delta) {
                    // A backwards stream: accept and follow it down.
                    self.lock(frame_index);
                    true
                } else {
                    self.glitches += 1;
                    false
                }
            }
        }
    }

    fn lock(&mut self, frame_index: i64) {
        self.last_frame = Some(frame_index);
        self.state = LtcState::Locked;
        self.agreeing = 0;
        self.missed = 0;
        self.accepted += 1;
    }

    /// The clock ticked with no frame (a buffer boundary with no complete frame). After
    /// `freewheel_frames` such ticks the state becomes NoSignal.
    pub fn on_tick(&mut self) {
        if self.state == LtcState::NoSignal {
            return;
        }
        self.missed += 1;
        if self.missed >= self.config.freewheel_frames {
            // Freewheel ran out: the signal is gone.
            self.state = LtcState::NoSignal;
            self.agreeing = 0;
        } else {
            self.state = LtcState::Freewheel;
        }
    }

    /// Current show position, with the offset applied. `None` when there is no signal.
    pub fn position(&self) -> Option<ShowTime> {
        let frame = self.last_frame?;
        if self.state == LtcState::NoSignal {
            return None;
        }
        Some(self.fps.frame_to_time(frame) + self.config.offset)
    }

    /// Force NoSignal, e.g. when the operator turns LTC off.
    pub fn lose_signal(&mut self) {
        self.state = LtcState::NoSignal;
        self.agreeing = 0;
        self.last_frame = None;
    }

    /// Frame index of a decoded frame at this clock's rate, or `None` if it is not valid.
    fn frame_index(&self, decoded: &Decoded) -> Option<i64> {
        if decoded.reverse {
            // A reversed frame names a real time: it is handled the same way, and the
            // comparison in `on_frame` will see it decreasing.
        }
        let tc = decoded.frame.to_timecode(self.fps).ok()?;
        tc.to_frame(self.fps).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use hs_timecode::Timecode;

    fn decoded(h: u8, m: u8, s: u8, f: u8, fps: Fps, reverse: bool) -> Decoded {
        Decoded {
            frame: Frame::from_timecode(Timecode::new(u64::from(h), m, s, f, fps).unwrap(), 0),
            start: 0,
            end: 100,
            reverse,
            period: 24.0,
        }
    }

    fn at(seconds: u8, frames: u8, fps: Fps) -> Decoded {
        decoded(0, 0, seconds, frames, fps, false)
    }

    #[test]
    fn two_agreeing_frames_lock_the_clock() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        assert_eq!(clock.state(), LtcState::NoSignal);
        assert!(!clock.on_frame(&at(0, 0, fps)));
        assert_eq!(clock.state(), LtcState::NoSignal, "one frame is not enough");
        assert!(clock.on_frame(&at(0, 1, fps)));
        assert_eq!(clock.state(), LtcState::Locked);
        assert_eq!(clock.position(), Some(fps.frame_to_time(1)));
    }

    #[test]
    fn the_offset_maps_ltc_onto_the_show_timeline() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(
            fps,
            ClockConfig {
                offset: ShowTime::from_secs(3600),
                ..ClockConfig::default()
            },
        );
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        assert_eq!(
            clock.position(),
            Some(ShowTime::from_secs(3600) + fps.frame_to_time(1))
        );
    }

    #[test]
    fn a_frame_missing_does_not_break_the_lock() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        // One frame lost: timecode advances by two.
        assert!(clock.on_frame(&at(0, 3, fps)));
        assert_eq!(clock.state(), LtcState::Locked);
    }

    #[test]
    fn a_jump_is_refused_and_reported_as_a_glitch() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        let before = clock.position();
        // Jump five seconds: damage or an edit, not something the decoder may decide.
        assert!(!clock.on_frame(&at(5, 0, fps)));
        assert_eq!(clock.position(), before, "the clock must not jump");
        assert_eq!(clock.glitches(), 1);
    }

    #[test]
    fn freewheel_keeps_running_then_gives_up() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(
            fps,
            ClockConfig {
                freewheel_frames: 5,
                ..ClockConfig::default()
            },
        );
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        for _ in 0..4 {
            clock.on_tick();
            assert_eq!(clock.state(), LtcState::Freewheel);
            assert!(clock.position().is_some(), "freewheel keeps a position");
        }
        clock.on_tick();
        assert_eq!(clock.state(), LtcState::NoSignal);
        assert_eq!(clock.position(), None);
    }

    #[test]
    fn a_frame_after_freewheel_relocks_immediately() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(
            fps,
            ClockConfig {
                freewheel_frames: 3,
                ..ClockConfig::default()
            },
        );
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        for _ in 0..3 {
            clock.on_tick();
        }
        assert_eq!(clock.state(), LtcState::NoSignal);
        // The signal comes back where it left off.
        assert!(clock.on_frame(&at(0, 2, fps)));
        assert_eq!(clock.state(), LtcState::Locked);
    }

    #[test]
    fn a_backwards_stream_is_followed() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        clock.on_frame(&at(1, 0, fps));
        clock.on_frame(&at(1, 1, fps));
        assert!(
            clock.on_frame(&at(0, 24, fps)),
            "one frame back is a rewind"
        );
        assert_eq!(clock.state(), LtcState::Locked);
    }

    #[test]
    fn garbage_frames_never_move_the_clock() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        // A frame with more frames than the rate allows, built directly because the
        // validating constructor refuses to make one (which is the first line of defence).
        let bad = Decoded {
            frame: Frame {
                hours: 0,
                minutes: 0,
                seconds: 0,
                frames: 30,
                drop_frame: false,
                colour_frame: false,
                user_bits: 0,
                bgf: [false; 3],
                parity: false,
            },
            start: 0,
            end: 100,
            reverse: false,
            period: 24.0,
        };
        assert!(!clock.on_frame(&bad));
        assert_eq!(clock.state(), LtcState::NoSignal);
        assert_eq!(clock.position(), None);
        assert!(clock.glitches() >= 1);
    }

    #[test]
    fn losing_the_signal_resets_the_lock() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        clock.lose_signal();
        assert_eq!(clock.state(), LtcState::NoSignal);
        assert_eq!(clock.position(), None);
        // It must jam again from scratch.
        assert!(!clock.on_frame(&at(0, 2, fps)));
    }

    #[test]
    fn accepted_counts_frames_and_state_is_good_only_when_locked() {
        let fps = Fps::F25;
        let mut clock = LtcClock::new(fps, ClockConfig::default());
        clock.on_frame(&at(0, 0, fps));
        clock.on_frame(&at(0, 1, fps));
        clock.on_frame(&at(0, 2, fps));
        assert_eq!(
            clock.accepted(),
            2,
            "the very first frame only seeds the reference"
        );
        assert!(clock.state().is_good());
        assert!(!LtcState::Freewheel.is_good());
        assert!(!LtcState::NoSignal.is_good());
    }

    #[test]
    fn a_long_dropout_then_recovery_follows_the_documented_cycle() {
        // The DoD case: 500 ms of silence, then the signal returns.
        let fps = Fps::F25;
        let mut clock = LtcClock::new(
            fps,
            ClockConfig {
                freewheel_frames: 12,
                ..ClockConfig::default()
            },
        );
        for f in 0..10 {
            clock.on_frame(&at(0, f, fps));
        }
        assert_eq!(clock.state(), LtcState::Locked);
        // 500 ms at 25 fps is 12.5 frames. The limit is 12, so it gives up on the twelfth.
        for _ in 0..11 {
            clock.on_tick();
        }
        assert_eq!(
            clock.state(),
            LtcState::Freewheel,
            "still freewheeling just short of the limit"
        );
        clock.on_tick();
        assert_eq!(clock.state(), LtcState::NoSignal);
        // Signal returns at the frame that follows: it relocks.
        assert!(clock.on_frame(&at(0, 10, fps)));
        assert_eq!(clock.state(), LtcState::Locked);
        assert_eq!(clock.position(), Some(fps.frame_to_time(10)));
    }
}
