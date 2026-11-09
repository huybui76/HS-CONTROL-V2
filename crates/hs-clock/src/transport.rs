//! The show transport: what is playing, where, and since when.
//!
//! The transport never counts ticks. It stores one *anchor* `(mono, show)` meaning "at
//! monotonic time `mono` the show position was `show`", and derives the position as
//! `show + (now - mono)`. Nothing accumulates, so the error after ten minutes is the same
//! as after ten milliseconds: zero for a fake clock, clock resolution for a real one.
//!
//! Every command takes `now` explicitly. That keeps the state machine pure: the engine
//! reads its clock once per tick and the tests control time by hand.

use hs_timecode::{Fps, ShowTime};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::clock::MonoTime;

/// Identifies a folder (one song/show) in the project. The transport does not check that
/// it exists; the model layer does.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FolderId(String);

impl FolderId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

/// What the user (or a remote, MIDI, OSC, LTC) asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Start, or resume from the current position. No-op while playing.
    Play,
    /// Hold the current position. No-op unless playing.
    Pause,
    /// Stop and return to the start (position 0) of the current folder.
    Stop,
    /// Move to a position in the current folder, keeping the play state.
    Seek(ShowTime),
    /// Switch folder and move to a position in it, keeping the play state.
    Jump {
        folder: FolderId,
        position: ShowTime,
    },
    /// Move relative to the current position, keeping the play state.
    Nudge(ShowTime),
}

impl Command {
    /// Nudge by a whole number of frames (negative goes back).
    pub fn nudge_frames(frames: i64, fps: Fps) -> Self {
        Self::Nudge(fps.frame_to_time(frames))
    }
}

/// Which command produced an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Play,
    Pause,
    Stop,
    Seek,
    Jump,
    Nudge,
}

/// "At monotonic time `mono` the show position was `show`."
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub mono: MonoTime,
    pub show: ShowTime,
}

/// Emitted for every real state change. The scheduler compares `seq` with the last one it
/// saw: a new `seq` means "the timeline moved, chase".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportEvent {
    /// Starts at 1 and grows by exactly one per event.
    pub seq: u64,
    pub cause: Cause,
    pub state: PlayState,
    pub folder: Option<FolderId>,
    /// Position right after the command took effect.
    pub position: ShowTime,
    pub anchor: Anchor,
}

/// Everything a remote needs to interpolate the position without asking again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportSnapshot {
    /// `seq` of the last event; 0 if nothing has happened yet.
    pub seq: u64,
    pub state: PlayState,
    pub folder: Option<FolderId>,
    pub position: ShowTime,
    pub anchor: Anchor,
    /// Playback speed. Always 1.0 in this version.
    pub rate: f64,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum TransportError {
    #[error("playback rate {0} is not supported (only 1.0)")]
    UnsupportedRate(f64),
}

/// The only playback rate this version supports.
pub const RATE: f64 = 1.0;

#[derive(Debug, Clone)]
pub struct Transport {
    state: PlayState,
    folder: Option<FolderId>,
    anchor: Anchor,
    seq: u64,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport {
    /// Stopped at position 0, no folder selected.
    pub fn new() -> Self {
        Self {
            state: PlayState::Stopped,
            folder: None,
            anchor: Anchor {
                mono: MonoTime::ZERO,
                show: ShowTime::ZERO,
            },
            seq: 0,
        }
    }

    pub fn state(&self) -> PlayState {
        self.state
    }

    pub fn folder(&self) -> Option<&FolderId> {
        self.folder.as_ref()
    }

    /// `seq` of the last event; 0 if nothing has happened yet.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Position at monotonic time `now`. A `now` earlier than the anchor (a clock that
    /// stepped back) counts as no time elapsed, so the position never moves backwards.
    pub fn position(&self, now: MonoTime) -> ShowTime {
        match self.state {
            PlayState::Playing => self.anchor.show + now.elapsed_since(self.anchor.mono),
            PlayState::Stopped | PlayState::Paused => self.anchor.show,
        }
    }

    /// The current anchor, without copying the rest of the snapshot.
    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Monotonic time at which the show reaches `position`, or `None` unless playing.
    /// Positions before the anchor give times before the anchor's `mono`.
    pub fn mono_for(&self, position: ShowTime) -> Option<MonoTime> {
        (self.state == PlayState::Playing)
            .then(|| self.anchor.mono.offset_by(position - self.anchor.show))
    }

    pub fn snapshot(&self, now: MonoTime) -> TransportSnapshot {
        TransportSnapshot {
            seq: self.seq,
            state: self.state,
            folder: self.folder.clone(),
            position: self.position(now),
            anchor: self.anchor,
            rate: RATE,
        }
    }

    /// Run a command. Returns the event if anything changed, `None` for a no-op
    /// (play while playing, pause while not playing, stop while stopped at 0).
    ///
    /// Positions are clamped to `>= 0`: seeking or nudging before the start lands on 0.
    pub fn apply(&mut self, now: MonoTime, command: Command) -> Option<TransportEvent> {
        let here = self.position(now);
        let (cause, state, folder, position) = match command {
            Command::Play => {
                if self.state == PlayState::Playing {
                    return None;
                }
                (Cause::Play, PlayState::Playing, self.folder.clone(), here)
            }
            Command::Pause => {
                if self.state != PlayState::Playing {
                    return None;
                }
                (Cause::Pause, PlayState::Paused, self.folder.clone(), here)
            }
            Command::Stop => {
                if self.state == PlayState::Stopped && here == ShowTime::ZERO {
                    return None;
                }
                (
                    Cause::Stop,
                    PlayState::Stopped,
                    self.folder.clone(),
                    ShowTime::ZERO,
                )
            }
            Command::Seek(to) => (Cause::Seek, self.state, self.folder.clone(), clamp(to)),
            Command::Jump { folder, position } => {
                (Cause::Jump, self.state, Some(folder), clamp(position))
            }
            Command::Nudge(delta) => (
                Cause::Nudge,
                self.state,
                self.folder.clone(),
                clamp(here + delta),
            ),
        };

        self.state = state;
        self.folder = folder;
        self.anchor = Anchor {
            mono: now,
            show: position,
        };
        self.seq += 1;
        Some(TransportEvent {
            seq: self.seq,
            cause,
            state: self.state,
            folder: self.folder.clone(),
            position,
            anchor: self.anchor,
        })
    }

    /// Only 1.0 is supported for now; anything else is rejected and nothing changes.
    pub fn set_rate(&mut self, rate: f64) -> Result<(), TransportError> {
        if rate.to_bits() == RATE.to_bits() {
            Ok(())
        } else {
            Err(TransportError::UnsupportedRate(rate))
        }
    }
}

fn clamp(position: ShowTime) -> ShowTime {
    position.max(ShowTime::ZERO)
}
