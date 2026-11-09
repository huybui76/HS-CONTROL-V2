//! Turn a folder's cues into the structure the scheduler walks: validated cues sorted by
//! start, plus one timeline of boundary events sorted by time.

use std::collections::{HashMap, HashSet};

use hs_osc::resolume::{parse_connect, ConnectTarget};
use hs_osc::{validate_address, AddressError};
use hs_timecode::ShowTime;
use thiserror::Error;

use crate::types::{CueBody, CueId, CueSpec, Keyframe};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum CompileError {
    #[error("cue {0:?} appears twice")]
    DuplicateCue(CueId),
    #[error("cue {0:?} starts before 0")]
    NegativeStart(CueId),
    #[error("cue {0:?} has a negative duration")]
    NegativeDuration(CueId),
    #[error("cue {0:?} ends past the representable range")]
    EndOverflow(CueId),
    #[error("cue {cue:?} has a bad address: {error}")]
    BadAddress { cue: CueId, error: AddressError },
    #[error("cue {0:?} is a Float with no keyframes")]
    EmptyCurve(CueId),
    #[error("cue {0:?} has a keyframe value that is not a finite number")]
    NonFiniteKeyframe(CueId),
    #[error("cue {0:?} has a keyframe outside the cue's duration")]
    KeyframeOutOfRange(CueId),
    #[error("cue {0:?} uses chase but its address is not a clip connect address")]
    ChaseNeedsClipConnect(CueId),
    #[error("cue {0:?} uses chase with a video duration that is not positive")]
    ChaseDuration(CueId),
}

/// What happens at a boundary of a cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventKind {
    Fire,
    PianoOn,
    PianoOff,
    FloatStart,
    FloatEnd,
}

impl EventKind {
    /// Order among events at the same time: things that end go before things that start,
    /// so back-to-back cues on one address release before they re-trigger. A zero-length
    /// Piano is the exception (see `compile`).
    fn order(self) -> u8 {
        match self {
            EventKind::PianoOff | EventKind::FloatEnd => 0,
            EventKind::Fire | EventKind::PianoOn | EventKind::FloatStart => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Event {
    pub time: ShowTime,
    pub kind: EventKind,
    /// Index into [`CompiledShow::cues`].
    pub cue: usize,
}

/// A cue after validation. Keys are sorted; the spec is otherwise unchanged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompiledCue {
    pub spec: CueSpec,
    pub end: ShowTime,
    /// `(layer, clip)` for chase cues.
    pub clip: Option<(u32, u32)>,
}

/// One folder's cues, ready to schedule. Muted cues are left out entirely.
#[derive(Debug, Clone)]
pub struct CompiledShow {
    folder: u64,
    revision: u64,
    pub(crate) cues: Vec<CompiledCue>,
    pub(crate) events: Vec<Event>,
    pub(crate) max_dur: ShowTime,
    by_id: HashMap<CueId, usize>,
}

impl CompiledShow {
    /// `folder` identifies which folder this is; `revision` changes whenever the cues are
    /// edited. The scheduler uses them to tell "jumped to another song" (forget what fired)
    /// from "edited the same song" (keep it).
    pub fn compile(folder: u64, revision: u64, cues: Vec<CueSpec>) -> Result<Self, CompileError> {
        let mut seen = HashSet::with_capacity(cues.len());
        let mut compiled = Vec::with_capacity(cues.len());
        for mut spec in cues {
            if !seen.insert(spec.id) {
                return Err(CompileError::DuplicateCue(spec.id));
            }
            let id = spec.id;
            if spec.start < ShowTime::ZERO {
                return Err(CompileError::NegativeStart(id));
            }
            if spec.dur < ShowTime::ZERO {
                return Err(CompileError::NegativeDuration(id));
            }
            let end = spec.start.saturating_add(spec.dur);
            if end == ShowTime::MAX {
                return Err(CompileError::EndOverflow(id));
            }
            validate_address(&spec.address)
                .map_err(|error| CompileError::BadAddress { cue: id, error })?;

            let mut clip = None;
            match &mut spec.body {
                CueBody::Trigger {
                    chase: Some(chase), ..
                } => {
                    if chase.video_duration <= ShowTime::ZERO {
                        return Err(CompileError::ChaseDuration(id));
                    }
                    match parse_connect(&spec.address) {
                        Some(ConnectTarget::Clip { layer, clip: c }) => clip = Some((layer, c)),
                        _ => return Err(CompileError::ChaseNeedsClipConnect(id)),
                    }
                }
                CueBody::Float { keys, .. } => normalize_keys(id, keys, spec.dur)?,
                CueBody::Trigger { chase: None, .. } | CueBody::Piano { .. } => {}
            }
            if spec.muted {
                continue;
            }
            compiled.push(CompiledCue { spec, end, clip });
        }

        compiled.sort_by_key(|c| (c.spec.start, c.spec.id));
        let max_dur = compiled
            .iter()
            .map(|c| c.spec.dur)
            .max()
            .unwrap_or(ShowTime::ZERO);

        let mut events = Vec::with_capacity(compiled.len() * 2);
        for (cue, c) in compiled.iter().enumerate() {
            let (start, end) = (c.spec.start, c.end);
            match c.spec.body {
                CueBody::Trigger { .. } => {
                    events.push(Event {
                        time: start,
                        kind: EventKind::Fire,
                        cue,
                    });
                }
                CueBody::Piano { .. } => {
                    events.push(Event {
                        time: start,
                        kind: EventKind::PianoOn,
                        cue,
                    });
                    events.push(Event {
                        time: end,
                        kind: EventKind::PianoOff,
                        cue,
                    });
                }
                CueBody::Float { .. } => {
                    events.push(Event {
                        time: start,
                        kind: EventKind::FloatStart,
                        cue,
                    });
                    events.push(Event {
                        time: end,
                        kind: EventKind::FloatEnd,
                        cue,
                    });
                }
            }
        }
        // A zero-length Piano or Float must start and then end, so its end sorts after its start.
        let rank = |e: &Event, cues: &[CompiledCue]| -> u8 {
            let ends = matches!(e.kind, EventKind::PianoOff | EventKind::FloatEnd);
            let pulse = ends && cues[e.cue].spec.dur == ShowTime::ZERO;
            if pulse {
                2
            } else {
                e.kind.order()
            }
        };
        events.sort_by_key(|e| (e.time, rank(e, &compiled), compiled[e.cue].spec.id));

        let by_id = compiled
            .iter()
            .enumerate()
            .map(|(i, c)| (c.spec.id, i))
            .collect();
        Ok(Self {
            folder,
            revision,
            cues: compiled,
            events,
            max_dur,
            by_id,
        })
    }

    pub fn folder(&self) -> u64 {
        self.folder
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Number of cues that can send (muted ones excluded).
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Index of an unmuted cue by id.
    pub(crate) fn index_of(&self, id: CueId) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    /// Indexes of cues with `start <= position < end` (a zero-length cue is never "in range").
    pub(crate) fn covering(&self, position: ShowTime) -> impl Iterator<Item = usize> + '_ {
        // Only cues starting in [position - max_dur, position] can cover `position`.
        let earliest = position.saturating_sub(self.max_dur);
        let from = self.cues.partition_point(|c| c.spec.start < earliest);
        let to = self.cues.partition_point(|c| c.spec.start <= position);
        (from..to.max(from)).filter(move |&i| position < self.cues[i].end)
    }

    /// Index of the first event strictly after `time`.
    pub(crate) fn first_event_after(&self, time: ShowTime) -> usize {
        self.events.partition_point(|e| e.time <= time)
    }
}

fn normalize_keys(id: CueId, keys: &mut [Keyframe], dur: ShowTime) -> Result<(), CompileError> {
    if keys.is_empty() {
        return Err(CompileError::EmptyCurve(id));
    }
    if keys.iter().any(|k| !k.value.is_finite()) {
        return Err(CompileError::NonFiniteKeyframe(id));
    }
    if keys.iter().any(|k| k.at < ShowTime::ZERO || k.at > dur) {
        return Err(CompileError::KeyframeOutOfRange(id));
    }
    // Stable sort keeps two keys at the same time in the order given (a "step").
    keys.sort_by_key(|k| k.at);
    Ok(())
}
