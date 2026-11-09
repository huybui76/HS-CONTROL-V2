//! The scheduler: a pure state machine from "where is the show" to "what to send".
//!
//! # Contract
//!
//! The engine calls [`Scheduler::tick`] often (about every millisecond) with the current
//! show position. The scheduler returns [`Action`]s, each with a `due` show time at which
//! the engine must put the packet on the wire. Actions are released slightly *ahead* of
//! their due time (see [`SchedConfig::lookahead`]) so the engine can wait for the exact
//! moment. The scheduler never reads a clock and never touches the network.
//!
//! # Timing
//!
//! For a cue at time `T` and an output with lead `L`:
//! `due = T - prefire - L`. `prefire` is the same for every output, `L` is per output.
//!
//! # Chase
//!
//! When the engine starts playing, or the position jumps (seek, jump, nudge), the
//! scheduler *chases*: it makes the outside world match the timeline at the new position.
//!
//! * A Piano that covers the position is switched on if it is not already.
//! * A Piano that was on but no longer covers the position is switched off.
//! * A Float that covers the position sends its current value now.
//! * A Trigger with chase that covers the position sends connect, then the clip position.
//! * A plain Trigger whose start was at most `catch_up` ago fires, unless it already fired
//!   and the playhead is still after it (pausing, resuming or nudging forward does not
//!   repeat it; seeking back before it does).
//! * Anything else in the past is ignored.
//!
//! Pause and seek while not playing send nothing; the chase happens when play resumes.
//!
//! # Engine contract
//!
//! * Call `tick` with the *pre-command* state right before applying any transport command,
//!   then apply the command and tick again. This tells the scheduler where the show really
//!   was when the command arrived.
//! * When a command switches folder, tick the old state with the old show first, then swap
//!   in the new [`CompiledShow`] together with the command. Never tick the new show at the
//!   old position.
//! * A Trigger whose `due` is more than `max_late` in the past when the engine finally
//!   sends it is stale: drop it (see [`OscAction::droppable_when_late`]). The scheduler can
//!   only judge lateness when it *releases* an action; the engine judges it again at send time.
//! * On any transport event, discard actions that were released but whose `due` has not
//!   passed. The scheduler takes back its bookkeeping for those (they were never sent)
//!   and releases them again if the show still reaches them.
//!
//! # Late events
//!
//! A Trigger released more than `max_late` after its time is dropped and reported as a
//! [`LateDrop`] (a late flash is worse than none). Piano on/off are never dropped: the
//! state they set must stay correct. Float values are skipped, only the newest matter.
//!
//! # Not covered
//!
//! * A zero-length Piano is ignored by chase (it is a pulse: on then off at its start).
//! * Editing cues while playing does not turn on a Piano that is newly under the playhead.
//! * A chase Trigger whose clip has already finished (`elapsed >= video_duration`) sends
//!   nothing.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use hs_clock::Cause;
use hs_osc::resolume::position_address;
use hs_osc::{Arg, OutputId, Target};
use hs_timecode::ShowTime;
use thiserror::Error;

use crate::compile::{CompiledCue, CompiledShow, EventKind};
use crate::curve::evaluate;
use crate::types::{CueBody, CueId, SchedConfig};

/// Samples of a Float that may be skipped at once after a long stall. Older ones are
/// pointless: only the latest value matters to the receiver.
const MAX_FLOAT_BACKLOG: i64 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConfigError {
    #[error("{0} must not be negative")]
    Negative(&'static str),
    #[error("float_hz must be between 1 and 1000, got {0}")]
    FloatHz(u32),
    #[error("float_epsilon must be finite and not negative")]
    FloatEpsilon,
    #[error("position template must contain {{layer}} and {{clip}} and build a valid address")]
    PositionTemplate,
    #[error("output {0} is listed twice")]
    DuplicateOutput(String),
}

impl SchedConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (name, value) in [
            ("prefire", self.prefire),
            ("catch_up", self.catch_up),
            ("max_late", self.max_late),
            ("strict_tol", self.strict_tol),
            ("lookahead", self.lookahead),
        ] {
            if value < ShowTime::ZERO {
                return Err(ConfigError::Negative(name));
            }
        }
        if !(1..=1000).contains(&self.float_hz) {
            return Err(ConfigError::FloatHz(self.float_hz));
        }
        if !self.float_epsilon.is_finite() || self.float_epsilon < 0.0 {
            return Err(ConfigError::FloatEpsilon);
        }
        if position_address(&self.position_template, 1, 1).is_none() {
            return Err(ConfigError::PositionTemplate);
        }
        for (i, o) in self.outputs.iter().enumerate() {
            if self.outputs[..i].iter().any(|p| p.id == o.id) {
                return Err(ConfigError::DuplicateOutput(o.id.to_string()));
            }
        }
        Ok(())
    }
}

/// What the scheduler needs to know about the transport at this instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickInput {
    /// Current show position.
    pub position: ShowTime,
    pub playing: bool,
    /// `seq` of the latest transport event.
    pub seq: u64,
    /// Cause of the latest transport event. `None` means unknown and is treated as a jump.
    pub cause: Option<Cause>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Trigger,
    ChaseConnect,
    ChasePosition,
    PianoOn,
    PianoOff,
    Float,
}

/// One OSC message to send at `due`.
#[derive(Debug, Clone, PartialEq)]
pub struct OscAction {
    pub cue: CueId,
    pub kind: ActionKind,
    pub target: Target,
    pub address: String,
    pub args: Vec<Arg>,
    /// Show time at which the packet should leave. May be before the current position when
    /// the cue is already due: send immediately.
    pub due: ShowTime,
    /// The cue's own time, before prefire and output lead.
    pub nominal: ShowTime,
}

impl OscAction {
    /// True for actions that must not be sent late: a Trigger that arrives after the music
    /// moved on is worse than none. State changes (Piano, chase) and Float values are
    /// still sent late because the state they set must end up right.
    pub fn droppable_when_late(&self) -> bool {
        self.kind == ActionKind::Trigger
    }
}

/// Something to do. More variants (MIDI) arrive with P8.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Action {
    SendOsc(OscAction),
}

impl Action {
    pub fn due(&self) -> ShowTime {
        match self {
            Action::SendOsc(a) => a.due,
        }
    }
}

/// A Trigger that was not sent because it was released too late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateDrop {
    pub cue: CueId,
    pub nominal: ShowTime,
    pub late_by: ShowTime,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TickOutput {
    /// Ordered by when they are needed; ties keep the order they were produced in.
    pub actions: Vec<Action>,
    pub late_drops: Vec<LateDrop>,
}

#[derive(Debug, Clone)]
struct Held {
    address: String,
    target: Target,
    off: Vec<Arg>,
}

#[derive(Debug, Clone, Copy)]
struct FloatRun {
    next_k: i64,
    last: Option<f32>,
}

#[derive(Default)]
struct Out {
    actions: Vec<(ShowTime, u64, Action)>,
    late_drops: Vec<LateDrop>,
    counter: u64,
}

impl Out {
    fn finish(mut self, pos: ShowTime) -> TickOutput {
        // Anything already due sorts together, in production order; the rest by due time.
        self.actions
            .sort_by_key(|(due, n, _)| (due.max(&pos).to_owned(), *n));
        TickOutput {
            actions: self.actions.into_iter().map(|(_, _, a)| a).collect(),
            late_drops: self.late_drops,
        }
    }
}

struct Msg {
    cue: CueId,
    kind: ActionKind,
    target: Target,
    address: String,
    args: Vec<Arg>,
}

/// Split a target by output lead and push one action per group.
///
/// `immediate` sends now (chase and corrections); otherwise the due time is
/// `nominal - prefire - lead`.
fn emit(
    out: &mut Out,
    config: &SchedConfig,
    pos: ShowTime,
    msg: Msg,
    nominal: ShowTime,
    immediate: bool,
) {
    let groups: Vec<(Target, ShowTime)> = if immediate || config.outputs.is_empty() {
        vec![(msg.target.clone(), ShowTime::ZERO)]
    } else {
        let mut groups: BTreeMap<ShowTime, Vec<OutputId>> = BTreeMap::new();
        match &msg.target {
            Target::All => {
                for o in &config.outputs {
                    groups.entry(o.lead).or_default().push(o.id.clone());
                }
            }
            Target::Only(ids) => {
                for id in ids {
                    // Unknown ids keep zero lead so the pool can still report them.
                    let lead = config
                        .outputs
                        .iter()
                        .find(|o| &o.id == id)
                        .map_or(ShowTime::ZERO, |o| o.lead);
                    groups.entry(lead).or_default().push(id.clone());
                }
            }
        }
        groups
            .into_iter()
            .map(|(lead, ids)| (Target::Only(ids), lead))
            .collect()
    };
    for (target, lead) in groups {
        let due = if immediate {
            pos
        } else {
            nominal - config.prefire - lead
        };
        out.counter += 1;
        out.actions.push((
            due,
            out.counter,
            Action::SendOsc(OscAction {
                cue: msg.cue,
                kind: msg.kind,
                target,
                address: msg.address.clone(),
                args: msg.args.clone(),
                due,
                nominal,
            }),
        ));
    }
}

/// Time of Float sample `k`: `start + ceil(k / hz)`. Rounded up so that
/// `sample_time(k) <= at` holds exactly when `k <= last_k_at(at)`.
fn sample_time(start: ShowTime, k: i64, hz: u32) -> ShowTime {
    let hz = i128::from(hz);
    let ns = (i128::from(k) * 1_000_000_000 + hz - 1).div_euclid(hz);
    start
        + ShowTime::from_nanos(i64::try_from(ns).unwrap_or(if ns < 0 {
            i64::MIN
        } else {
            i64::MAX
        }))
}

/// Index of the last sample at or before `at` (negative before the start).
fn last_k_at(start: ShowTime, at: ShowTime, hz: u32) -> i64 {
    let elapsed = i128::from((at - start).as_nanos());
    let k = (elapsed * i128::from(hz)).div_euclid(1_000_000_000);
    i64::try_from(k).unwrap_or(if k < 0 { i64::MIN } else { i64::MAX })
}

#[derive(Debug)]
pub struct Scheduler {
    config: SchedConfig,
    max_lead: ShowTime,
    last_seq: u64,
    /// Position at the last tick that was playing: how far the engine had sent.
    last_pos: Option<ShowTime>,
    was_playing: bool,
    pending_discontinuity: bool,
    folder_changed: bool,
    cursor: Option<ShowTime>,
    folder: Option<u64>,
    revision: Option<u64>,
    held: BTreeMap<CueId, Held>,
    /// Pianos whose "off" was released but may not have left yet, with the cue's end time.
    ending: BTreeMap<CueId, (Held, ShowTime)>,
    runs: BTreeMap<CueId, FloatRun>,
    fired: HashSet<CueId>,
}

impl Scheduler {
    pub fn new(config: SchedConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        let max_lead = max_lead(&config);
        Ok(Self {
            config,
            max_lead,
            last_seq: 0,
            last_pos: None,
            was_playing: false,
            pending_discontinuity: false,
            folder_changed: false,
            cursor: None,
            folder: None,
            revision: None,
            held: BTreeMap::new(),
            ending: BTreeMap::new(),
            runs: BTreeMap::new(),
            fired: HashSet::new(),
        })
    }

    pub fn config(&self) -> &SchedConfig {
        &self.config
    }

    /// Replace the settings, keeping the running state. A bad config is refused and
    /// the old one stays.
    pub fn set_config(&mut self, config: SchedConfig) -> Result<(), ConfigError> {
        config.validate()?;
        self.max_lead = max_lead(&config);
        self.config = config;
        Ok(())
    }

    /// Pianos currently on, in id order.
    pub fn held_pianos(&self) -> Vec<CueId> {
        self.held.keys().copied().collect()
    }

    /// Switch off every Piano that is on, right now (call on shutdown or panic recovery).
    pub fn release_all(&mut self, at: ShowTime) -> TickOutput {
        let mut out = Out::default();
        self.restore_ending();
        self.release_held(at, &mut out, |_| true);
        self.runs.clear();
        out.finish(at)
    }

    pub fn tick(&mut self, input: &TickInput, show: &CompiledShow) -> TickOutput {
        let pos = input.position;
        let mut out = Out::default();

        let revision_changed = self.revision != Some(show.revision());
        if self.folder != Some(show.folder()) {
            self.pending_discontinuity = true;
            self.folder_changed = true;
        }
        self.folder = Some(show.folder());

        if input.seq != self.last_seq {
            self.rewind_unsent(show);
            let continuous = matches!(input.cause, Some(Cause::Play | Cause::Pause));
            let in_order = input.seq == self.last_seq.wrapping_add(1);
            if !continuous || !in_order {
                self.pending_discontinuity = true;
            }
            if input.cause == Some(Cause::Stop) && !input.playing {
                self.on_stop(pos, &mut out);
            }
            self.last_seq = input.seq;
        }

        if !input.playing {
            self.was_playing = false;
            self.revision = Some(show.revision());
            self.prune_ending(pos);
            // `last_pos` is deliberately not updated: nothing is released while not playing,
            // so it must keep marking how far the last *playing* tick had sent. A seek
            // while paused must not make earlier, already-sent actions look unsent.
            return out.finish(pos);
        }

        let chase = !self.was_playing || self.pending_discontinuity || self.cursor.is_none();
        if chase {
            if self.pending_discontinuity {
                self.forget_fired(show, pos);
            }
            self.pending_discontinuity = false;
            self.chase(show, pos, &mut out);
        } else if revision_changed {
            self.reconcile(show, pos, &mut out);
        }
        self.was_playing = true;
        self.revision = Some(show.revision());

        self.forward(show, pos, &mut out);
        self.prune_ending(pos);
        self.last_pos = Some(pos);
        out.finish(pos)
    }

    /// Take back what was released for a time that the previous tick had not reached.
    ///
    /// The engine discards unsent actions on a transport event, so a Piano "on" or a
    /// Trigger that was only *released* (not yet due) never happened. Without this a Pause
    /// just before a cue would lose the cue, or send an "off" for a Piano that never turned on.
    /// Uses `start - prefire - max_lead`, so an action counts as unsent only when no output
    /// could have sent it yet.
    fn rewind_unsent(&mut self, show: &CompiledShow) {
        let Some(last) = self.last_pos else { return };
        let guard = self.config.prefire + self.max_lead;
        let sent = |id: &CueId| match show.index_of(*id) {
            Some(i) => show.cues[i].spec.start - guard <= last,
            // The cue was deleted; keep the record so a held Piano still gets its "off".
            None => true,
        };
        self.held.retain(|id, _| sent(id));
        self.fired.retain(|id| sent(id));
        // Every entry left in `ending` was pruned as "not sent yet" at the previous tick:
        // its off packet was just thrown away, so the Piano is still on.
        self.restore_ending();
    }

    fn restore_ending(&mut self) {
        for (id, (held, _)) in std::mem::take(&mut self.ending) {
            self.held.entry(id).or_insert(held);
        }
    }

    /// Forget offs that every output has certainly sent by `pos`.
    fn prune_ending(&mut self, pos: ShowTime) {
        let guard = self.config.prefire + self.max_lead;
        self.ending.retain(|_, (_, end)| *end - guard > pos);
    }

    /// After a seek or jump: forget which cues fired, but only those the playhead is now
    /// at or before (they will fire again). Cues already behind the new position stay
    /// marked so nudging forward a frame does not repeat a cue the audience just saw.
    /// Another folder forgets everything: its cue ids mean something else.
    fn forget_fired(&mut self, show: &CompiledShow, pos: ShowTime) {
        if std::mem::take(&mut self.folder_changed) {
            self.fired.clear();
            return;
        }
        self.fired.retain(|id| {
            show.index_of(*id)
                .is_some_and(|i| show.cues[i].spec.start < pos)
        });
    }

    fn on_stop(&mut self, pos: ShowTime, out: &mut Out) {
        if self.config.release_pianos_on_stop {
            self.release_held(pos, out, |_| true);
        }
        self.runs.clear();
        self.fired.clear();
        self.cursor = None;
    }

    /// Send "off" for every held Piano that `pick` selects, and forget it.
    fn release_held(&mut self, pos: ShowTime, out: &mut Out, pick: impl Fn(CueId) -> bool) {
        let ids: Vec<CueId> = self.held.keys().copied().filter(|id| pick(*id)).collect();
        for id in ids {
            if let Some(held) = self.held.remove(&id) {
                let msg = Msg {
                    cue: id,
                    kind: ActionKind::PianoOff,
                    target: held.target,
                    address: held.address,
                    args: held.off,
                };
                emit(out, &self.config, pos, msg, pos, true);
            }
        }
    }

    fn chase(&mut self, show: &CompiledShow, pos: ShowTime, out: &mut Out) {
        self.cursor = Some(pos);
        let covering: Vec<usize> = show.covering(pos).collect();

        // Pianos: reconcile what is on with what should be on.
        let wanted: BTreeSet<CueId> = covering
            .iter()
            .filter(|&&i| matches!(show.cues[i].spec.body, CueBody::Piano { .. }))
            .map(|&i| show.cues[i].spec.id)
            .collect();
        self.release_held(pos, out, |id| !wanted.contains(&id));
        for &i in &covering {
            let cue = &show.cues[i];
            if let CueBody::Piano { on, off } = &cue.spec.body {
                if let Entry::Vacant(slot) = self.held.entry(cue.spec.id) {
                    slot.insert(Held {
                        address: cue.spec.address.clone(),
                        target: cue.spec.target.clone(),
                        off: off.clone(),
                    });
                    let msg = cue_msg(cue, ActionKind::PianoOn, on.clone());
                    emit(out, &self.config, pos, msg, pos, true);
                }
            }
        }

        // Floats: send where the curve is now and continue sampling from the next point.
        self.runs.clear();
        for &i in &covering {
            let cue = &show.cues[i];
            if let CueBody::Float { keys, interp } = &cue.spec.body {
                let value = evaluate(keys, *interp, pos - cue.spec.start);
                let msg = cue_msg(cue, ActionKind::Float, vec![Arg::Float(value)]);
                emit(out, &self.config, pos, msg, pos, true);
                let next_k = last_k_at(cue.spec.start, pos, self.config.float_hz) + 1;
                self.runs.insert(
                    cue.spec.id,
                    FloatRun {
                        next_k,
                        last: Some(value),
                    },
                );
            }
        }

        // Triggers with chase that are under the playhead.
        let mut chased = HashSet::new();
        for &i in &covering {
            let cue = &show.cues[i];
            if matches!(cue.spec.body, CueBody::Trigger { chase: Some(_), .. }) {
                chased.insert(cue.spec.id);
                self.chase_trigger(cue, pos, out);
                self.fired.insert(cue.spec.id);
            }
        }

        // Plain Triggers that started just before the playhead.
        let from = show
            .cues
            .partition_point(|c| c.spec.start < pos - self.config.catch_up);
        let to = show.cues.partition_point(|c| c.spec.start <= pos);
        for cue in &show.cues[from..to.max(from)] {
            if !matches!(cue.spec.body, CueBody::Trigger { .. })
                || chased.contains(&cue.spec.id)
                || self.fired.contains(&cue.spec.id)
            {
                continue;
            }
            self.fired.insert(cue.spec.id);
            self.fire(cue, pos, cue.spec.start, true, out);
        }
    }

    /// Connect the clip, then move it to the position matching `pos`.
    fn chase_trigger(&self, cue: &CompiledCue, pos: ShowTime, out: &mut Out) {
        let CueBody::Trigger {
            args,
            chase: Some(chase),
        } = &cue.spec.body
        else {
            return;
        };
        let Some((layer, clip)) = cue.clip else {
            return;
        };
        let elapsed = pos - cue.spec.start;
        if elapsed < ShowTime::ZERO || elapsed >= chase.video_duration {
            return;
        }
        emit(
            out,
            &self.config,
            pos,
            cue_msg(cue, ActionKind::ChaseConnect, args.clone()),
            pos,
            true,
        );
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let fraction = (elapsed.as_nanos() as f64 / chase.video_duration.as_nanos() as f64) as f32;
        if let Some(address) = position_address(&self.config.position_template, layer, clip) {
            let msg = Msg {
                cue: cue.spec.id,
                kind: ActionKind::ChasePosition,
                target: cue.spec.target.clone(),
                address,
                args: vec![Arg::Float(fraction.clamp(0.0, 1.0))],
            };
            emit(out, &self.config, pos, msg, pos, true);
        }
    }

    fn fire(
        &self,
        cue: &CompiledCue,
        pos: ShowTime,
        nominal: ShowTime,
        immediate: bool,
        out: &mut Out,
    ) {
        let CueBody::Trigger { args, .. } = &cue.spec.body else {
            return;
        };
        emit(
            out,
            &self.config,
            pos,
            cue_msg(cue, ActionKind::Trigger, args.clone()),
            nominal,
            immediate,
        );
    }

    /// After a cue edit during playback: switch off Pianos that are gone or no longer
    /// under the playhead, and re-seed Float runs from the new curves.
    fn reconcile(&mut self, show: &CompiledShow, pos: ShowTime, out: &mut Out) {
        let covering: Vec<usize> = show.covering(pos).collect();
        let pianos: BTreeSet<CueId> = covering
            .iter()
            .filter(|&&i| matches!(show.cues[i].spec.body, CueBody::Piano { .. }))
            .map(|&i| show.cues[i].spec.id)
            .collect();
        self.release_held(pos, out, |id| !pianos.contains(&id));

        let mut runs = BTreeMap::new();
        for &i in &covering {
            let cue = &show.cues[i];
            if matches!(cue.spec.body, CueBody::Float { .. }) {
                let run = self.runs.get(&cue.spec.id).copied().unwrap_or(FloatRun {
                    next_k: last_k_at(cue.spec.start, pos, self.config.float_hz) + 1,
                    last: None,
                });
                runs.insert(cue.spec.id, run);
            }
        }
        self.runs = runs;
    }

    /// Release everything that must leave before `pos + lookahead + prefire + max_lead`.
    fn forward(&mut self, show: &CompiledShow, pos: ShowTime, out: &mut Out) {
        let horizon = pos + self.config.lookahead + self.config.prefire + self.max_lead;
        let cursor = self.cursor.unwrap_or(pos);
        let mut i = show.first_event_after(cursor);
        while let Some(event) = show.events.get(i) {
            if event.time > horizon {
                break;
            }
            self.advance_samples(show, event.time, pos, out);
            self.handle_event(show, event.cue, event.kind, event.time, pos, out);
            i += 1;
        }
        self.advance_samples(show, horizon, pos, out);
        self.cursor = Some(cursor.max(horizon));
    }

    fn handle_event(
        &mut self,
        show: &CompiledShow,
        index: usize,
        kind: EventKind,
        time: ShowTime,
        pos: ShowTime,
        out: &mut Out,
    ) {
        let cue = &show.cues[index];
        let id = cue.spec.id;
        match kind {
            EventKind::Fire => {
                self.fired.insert(id);
                // Lateness is how far past `time - prefire` the packet leaves. Per-output
                // lead is already compensated in the due time, so it does not count here.
                let late = pos - (time - self.config.prefire);
                if late <= self.config.max_late {
                    self.fire(cue, pos, time, false, out);
                } else if matches!(cue.spec.body, CueBody::Trigger { chase: Some(_), .. })
                    && pos < cue.end
                {
                    // Too late to fire at its time, but the clip is still running: join it.
                    self.chase_trigger(cue, pos, out);
                } else {
                    out.late_drops.push(LateDrop {
                        cue: id,
                        nominal: time,
                        late_by: late,
                    });
                }
            }
            EventKind::PianoOn => {
                if let CueBody::Piano { on, off } = &cue.spec.body {
                    self.held.insert(
                        id,
                        Held {
                            address: cue.spec.address.clone(),
                            target: cue.spec.target.clone(),
                            off: off.clone(),
                        },
                    );
                    emit(
                        out,
                        &self.config,
                        pos,
                        cue_msg(cue, ActionKind::PianoOn, on.clone()),
                        time,
                        false,
                    );
                }
            }
            EventKind::PianoOff => {
                if let Some(held) = self.held.remove(&id) {
                    let msg = Msg {
                        cue: id,
                        kind: ActionKind::PianoOff,
                        target: held.target.clone(),
                        address: held.address.clone(),
                        args: held.off.clone(),
                    };
                    emit(out, &self.config, pos, msg, time, false);
                    // Remember it until the engine has certainly sent it: a transport event
                    // before then discards the packet and the Piano is still on.
                    self.ending.insert(id, (held, time));
                }
            }
            EventKind::FloatStart => {
                self.runs.insert(
                    id,
                    FloatRun {
                        next_k: 0,
                        last: None,
                    },
                );
            }
            EventKind::FloatEnd => {
                if let (Some(run), CueBody::Float { keys, interp }) =
                    (self.runs.remove(&id), &cue.spec.body)
                {
                    let value = evaluate(keys, *interp, cue.spec.dur);
                    // The closing value ignores epsilon: a fade to 0 must end at 0.
                    if run.last != Some(value) {
                        let msg = cue_msg(cue, ActionKind::Float, vec![Arg::Float(value)]);
                        emit(out, &self.config, pos, msg, time, false);
                    }
                }
            }
        }
    }

    /// Emit Float samples with time `<= until` (and before the cue ends).
    fn advance_samples(
        &mut self,
        show: &CompiledShow,
        until: ShowTime,
        pos: ShowTime,
        out: &mut Out,
    ) {
        let hz = self.config.float_hz;
        let epsilon = self.config.float_epsilon;
        let mut gone = Vec::new();
        for (id, run) in &mut self.runs {
            let Some(index) = show.index_of(*id) else {
                gone.push(*id);
                continue;
            };
            let cue = &show.cues[index];
            let CueBody::Float { keys, interp } = &cue.spec.body else {
                gone.push(*id);
                continue;
            };
            let start = cue.spec.start;
            if until < start {
                continue;
            }
            // After a long stall only the latest values matter.
            let newest = last_k_at(start, until, hz);
            if newest - run.next_k > MAX_FLOAT_BACKLOG {
                run.next_k = newest - MAX_FLOAT_BACKLOG;
            }
            loop {
                let t = sample_time(start, run.next_k, hz);
                if t > until || t >= cue.end {
                    break;
                }
                let value = evaluate(keys, *interp, t - start);
                if send_float(run.last, value, epsilon) {
                    run.last = Some(value);
                    let msg = cue_msg(cue, ActionKind::Float, vec![Arg::Float(value)]);
                    emit(out, &self.config, pos, msg, t, false);
                }
                run.next_k += 1;
            }
        }
        for id in gone {
            self.runs.remove(&id);
        }
    }
}

fn cue_msg(cue: &CompiledCue, kind: ActionKind, args: Vec<Arg>) -> Msg {
    Msg {
        cue: cue.spec.id,
        kind,
        target: cue.spec.target.clone(),
        address: cue.spec.address.clone(),
        args,
    }
}

fn send_float(last: Option<f32>, value: f32, epsilon: f32) -> bool {
    last.is_none_or(|l| (value - l).abs() > epsilon)
}

fn max_lead(config: &SchedConfig) -> ShowTime {
    config
        .outputs
        .iter()
        .map(|o| o.lead)
        .max()
        .unwrap_or(ShowTime::ZERO)
}
