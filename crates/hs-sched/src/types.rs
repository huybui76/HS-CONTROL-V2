//! Inputs of the scheduler: cues as the model describes them, and the settings.

use hs_osc::{Arg, OutputId, Target};
use hs_timecode::ShowTime;

/// Identifies a cue. Unique across the whole project, not just within a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CueId(pub u64);

/// One point of a Float curve. `at` is relative to the cue start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe {
    pub at: ShowTime,
    pub value: f32,
}

/// How a Float curve moves between two keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interp {
    #[default]
    Linear,
    /// Keep the earlier value until the next keyframe.
    Hold,
    /// Smoothstep between keyframes.
    Ease,
}

/// SMPTE chase: when the show starts or seeks into the middle of a Resolume clip, connect
/// the clip and move its transport to the matching position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChaseSpec {
    /// Length of the video in the clip. Position sent is `elapsed / video_duration`.
    pub video_duration: ShowTime,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CueBody {
    /// Send `args` once at the start. With `chase`, seeking into the cue also positions the clip.
    Trigger {
        args: Vec<Arg>,
        chase: Option<ChaseSpec>,
    },
    /// Send `on` at the start and `off` at the end.
    Piano { on: Vec<Arg>, off: Vec<Arg> },
    /// Send a value that follows `keys` while the cue lasts. Keys are sorted on compile.
    Float { keys: Vec<Keyframe>, interp: Interp },
}

/// One cue, as the scheduler needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct CueSpec {
    pub id: CueId,
    pub start: ShowTime,
    pub dur: ShowTime,
    /// Muted cues never send anything.
    pub muted: bool,
    pub address: String,
    pub target: Target,
    pub body: CueBody,
}

/// How early to send to one output to make up for its delay.
/// Positive means the destination is slow, so we send earlier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLead {
    pub id: OutputId,
    pub lead: ShowTime,
}

/// Scheduler settings.
#[derive(Debug, Clone, PartialEq)]
pub struct SchedConfig {
    /// Send this much before the cue time, for every output.
    pub prefire: ShowTime,
    /// On play or seek, a Trigger whose start was at most this long ago still fires.
    /// The default is a guess, not measured on a show.
    pub catch_up: ShowTime,
    /// A Trigger released more than this late is dropped, not fired in a burst.
    pub max_late: ShowTime,
    /// "On time" means sent within this of its due time. Used by statistics and selftest.
    pub strict_tol: ShowTime,
    /// The scheduler releases events this far ahead of their due time so the engine can
    /// send them at the exact moment. It must exceed the engine's tick interval.
    pub lookahead: ShowTime,
    /// Float cues send at most this many values per second.
    pub float_hz: u32,
    /// Float cues skip a value that differs from the last sent one by no more than this.
    pub float_epsilon: f32,
    /// Stop sends "off" to every Piano that is on.
    pub release_pianos_on_stop: bool,
    /// Address template for the SMPTE chase position, with `{layer}` and `{clip}`.
    pub position_template: String,
    /// Enabled outputs and their lead. Empty means "no per-output offsets".
    pub outputs: Vec<OutputLead>,
}

impl Default for SchedConfig {
    fn default() -> Self {
        Self {
            prefire: ShowTime::ZERO,
            catch_up: ShowTime::from_millis(100),
            max_late: ShowTime::from_millis(50),
            strict_tol: ShowTime::from_millis(2),
            lookahead: ShowTime::from_millis(5),
            float_hz: 60,
            float_epsilon: 1e-4,
            release_pianos_on_stop: true,
            position_template: hs_osc::resolume::DEFAULT_POSITION_TEMPLATE.to_owned(),
            outputs: Vec::new(),
        }
    }
}
