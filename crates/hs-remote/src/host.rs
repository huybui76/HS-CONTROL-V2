//! The seam between the server and the application.
//!
//! The server must not know what a document is: it needs a state to hand out, an anchor to
//! send, and a way to apply a command. The desktop app implements this over its own state;
//! the tests implement it over a fake. That is what lets the whole HTTP and WebSocket
//! surface be tested without a window, a project or an audio device.

use hs_timecode::ShowTime;
use serde_json::Value;

/// A command from the remote. The app maps these onto its own command set.
///
/// Deliberately small. A remote is a phone or a tablet held in one hand during a show: it
/// needs play, stop, the next cue and a way to correct a wrong clip, not the whole editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCommand {
    /// Return to the start of the folder.
    ReturnToStart,
    Play,
    Pause,
    Stop,
    /// Jump to the start of the next cue.
    NextCue,
    /// Trigger a cue by id, wherever the playhead is.
    TriggerCue {
        cue: u64,
    },
    /// Select a folder by uid.
    SelectFolder {
        uid: u64,
    },
    /// Move the playhead to an absolute position.
    Seek {
        position: ShowTime,
    },
    /// Nudge by frames; negative goes back.
    Nudge {
        frames: i64,
    },
}

impl RemoteCommand {
    /// The wire name, which is also the stable name the page sends.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ReturnToStart => "return_to_start",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::Stop => "stop",
            Self::NextCue => "next_cue",
            Self::TriggerCue { .. } => "trigger_cue",
            Self::SelectFolder { .. } => "select_folder",
            Self::Seek { .. } => "seek",
            Self::Nudge { .. } => "nudge",
        }
    }
}

/// A reading of the playback anchor.
///
/// `mono` is the server's monotonic time at the moment the reading was taken, in nanoseconds
/// since the server started; `show` is the position at that instant. A client that knows how
/// far its own clock runs ahead of the server's (from the ping round trip) can compute the
/// live position at any later moment without another round trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockReading {
    pub mono: u64,
    pub show: ShowTime,
    pub playing: bool,
}

/// Something that can answer the remote.
pub trait Host: Send + Sync {
    /// The state the page renders, as JSON. The same document the desktop window sees.
    fn state(&self) -> Value;

    /// The playback anchor *now*.
    fn clock(&self) -> ClockReading;

    /// Apply a command. Returns why it was refused, if it was.
    fn apply(&self, command: RemoteCommand) -> Result<(), String>;

    /// A fingerprint of the state, used to decide whether a push is needed. Cheap: the server
    /// asks on every tick and only sends the state when this changes.
    fn revision(&self) -> u64;

    /// The project hash the LAN sync compares. Empty when the app has no project.
    fn project_hash(&self) -> String {
        String::new()
    }

    /// The show, for a backup to download. `None` means this node does not share it.
    ///
    /// Separate from the state on purpose: the state is a few kilobytes and goes out ten times
    /// a second, the project is a bundle and goes out once when a backup asks.
    fn project_bytes(&self) -> Option<Vec<u8>> {
        None
    }

    /// The state as bytes, for `GET /api/state`. Defaults to serialising [`Host::state`].
    fn state_json(&self) -> String {
        self.state().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_a_distinct_wire_name() {
        let commands = [
            RemoteCommand::ReturnToStart,
            RemoteCommand::Play,
            RemoteCommand::Pause,
            RemoteCommand::Stop,
            RemoteCommand::NextCue,
            RemoteCommand::TriggerCue { cue: 1 },
            RemoteCommand::SelectFolder { uid: 1 },
            RemoteCommand::Seek {
                position: ShowTime::ZERO,
            },
            RemoteCommand::Nudge { frames: 1 },
        ];
        let mut names: Vec<&str> = commands.iter().map(RemoteCommand::name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "two commands share a name");
    }

    #[test]
    fn the_default_project_hash_is_empty() {
        struct Fake;
        impl Host for Fake {
            fn state(&self) -> Value {
                Value::Null
            }
            fn clock(&self) -> ClockReading {
                ClockReading {
                    mono: 0,
                    show: ShowTime::ZERO,
                    playing: false,
                }
            }
            fn apply(&self, _command: RemoteCommand) -> Result<(), String> {
                Ok(())
            }
            fn revision(&self) -> u64 {
                0
            }
        }
        assert_eq!(Fake.project_hash(), "");
        assert_eq!(Fake.state_json(), "null");
    }
}
