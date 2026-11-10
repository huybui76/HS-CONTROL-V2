//! MIDI REC: building cues from what the operator does on the controller.
//!
//! The idea: with the transport running, every pad press and knob move becomes a cue at
//! that moment in the show. The hard part is knowing *what* the cue should send, because a
//! MIDI key says nothing about Resolume addresses.
//!
//! # Where the address comes from
//!
//! Resolume can echo every OSC message it receives. With that on, pressing a pad produces
//! an OSC message within a few milliseconds, and the address in that message is the real
//! one a cue must send. The recorder therefore listens for both:
//!
//! ```text
//! MIDI note-on ──► (within 150 ms) ──► OSC feedback ──► cue(address, mode, start)
//! ```
//!
//! If no feedback arrives, the cue is still created, but marked as having no address yet,
//! with the reason: the operator forgot to enable OSC output in Resolume. A cue with no
//! address is visible and fixable; silently dropping the event would lose the take.
//!
//! # Mode
//!
//! A note press becomes a **Trigger**; a control change becomes a **Float** whose first
//! keyframe is the value that was sent. A note *release* within the window (a pad that does
//! both) becomes a **Piano**, because that is what the pad was doing.
//!
//! # Duplicates
//!
//! Controllers repeat messages (a knob sends a stream; a pad bounces). [`dedupe`] merges
//! cues that share an address within a tolerance, which is what makes a recording usable
//! instead of a wall of identical cues.

use std::collections::BTreeMap;
use std::time::Duration;

use hs_osc::{Arg, Message as OscMessage};
use hs_timecode::ShowTime;

use crate::learn::matches;
use crate::message::Message as MidiMessage;

/// How long to wait for Resolume's OSC feedback after a MIDI event.
pub const FEEDBACK_WINDOW: Duration = Duration::from_millis(150);

/// Tolerance for merging duplicate cues.
pub const DEFAULT_DEDUPE: ShowTime = ShowTime::from_millis(120);

/// What a recorded event turned into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedMode {
    Trigger,
    Piano,
    Float,
}

impl RecordedMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordedMode::Trigger => "trigger",
            RecordedMode::Piano => "piano",
            RecordedMode::Float => "float",
        }
    }
}

/// Why a recorded cue has no address yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingAddress {
    /// No OSC feedback arrived: Resolume's "OSC Output" is off, or points elsewhere.
    NoFeedback,
    /// Feedback arrived but it was something the recorder does not turn into a cue
    /// (a composition position update, say).
    UnusableFeedback,
}

impl MissingAddress {
    /// The advice the UI shows.
    pub fn advice(self) -> &'static str {
        match self {
            MissingAddress::NoFeedback => {
                "Turn on OSC Output in Resolume > Preferences > OSC, pointing at this machine, \
                 and enable \"Output all OSC messages\"."
            }
            MissingAddress::UnusableFeedback => {
                "Resolume replied, but not with an address a cue can use. Bind the key by hand."
            }
        }
    }
}

/// A cue the recorder produced. It is not a model `Cue` yet: it carries what the recorder
/// knows and the caller turns it into one (assigning ids, a lane, a colour).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedCue {
    /// Show time of the MIDI event.
    pub start: ShowTime,
    /// The key that produced it.
    pub key: MidiBindingKey,
    pub mode: RecordedMode,
    /// OSC address, when Resolume told us.
    pub address: Option<String>,
    /// Why there is no address, when there is none.
    pub missing: Option<MissingAddress>,
    /// Value sent with the event: a CC value as 0..1, or 1 for a trigger.
    pub value: f32,
    /// For a Piano: the show time of the release.
    pub release: Option<ShowTime>,
}

impl RecordedCue {
    /// True when this cue needs the operator to supply an address.
    pub fn needs_address(&self) -> bool {
        self.address.is_none()
    }
}

/// The key that produced a cue, kept for the report and for re-binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MidiBindingKey {
    pub channel: u8,
    /// True for a note, false for a controller.
    pub note: bool,
    pub number: u8,
}

impl MidiBindingKey {
    fn from_message(message: MidiMessage) -> Option<Self> {
        match message {
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
            } if velocity > 0 => Some(Self {
                channel,
                note: true,
                number: note,
            }),
            MidiMessage::ControlChange {
                channel,
                controller,
                ..
            } => Some(Self {
                channel,
                note: false,
                number: controller,
            }),
            _ => None,
        }
    }
}

/// A pending MIDI event waiting to see whether feedback arrives.
#[derive(Debug, Clone)]
struct Pending {
    cue: RecordedCue,
    /// Show time at which waiting started, so the window can be closed in show time.
    opened_at: ShowTime,
    /// True once a release has been seen (a Piano rather than a Trigger).
    released: bool,
}

/// The recorder.
#[derive(Debug, Default)]
pub struct Recorder {
    pending: Vec<Pending>,
    window: ShowTime,
    /// Distinguishes "receiving MIDI" from "waiting for feedback".
    recording: bool,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            window: ShowTime::from_millis(150),
            recording: false,
        }
    }

    /// Set the feedback window in show time (the constant is a starting point).
    pub fn with_window(mut self, window: ShowTime) -> Self {
        self.window = window.max(ShowTime::from_millis(20));
        self
    }

    pub fn start(&mut self) {
        self.recording = true;
    }

    pub fn stop(&mut self) {
        self.recording = false;
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// How many events are waiting for feedback.
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }

    /// A MIDI message at `at`. Returns a cue immediately for a control change (a knob's
    /// address rarely comes back as a single message), otherwise opens a pending window.
    ///
    /// The returned cues may still lack an address; feedback fills it in later.
    pub fn on_midi(&mut self, message: MidiMessage, at: ShowTime) -> Vec<RecordedCue> {
        if !self.recording {
            return Vec::new();
        }
        let Some(key) = MidiBindingKey::from_message(message) else {
            // A release closes the pending Piano for that key.
            if let MidiMessage::NoteOff { channel, note } = message {
                for pending in &mut self.pending {
                    if pending.cue.key.channel == channel
                        && pending.cue.key.note
                        && pending.cue.key.number == note
                    {
                        pending.cue.release = Some(at);
                        pending.cue.mode = RecordedMode::Piano;
                        pending.released = true;
                    }
                }
            }
            return Vec::new();
        };
        let value = match message {
            MidiMessage::ControlChange { value, .. } => f32::from(value) / 127.0,
            _ => 1.0,
        };
        let mode = if key.note {
            RecordedMode::Trigger
        } else {
            RecordedMode::Float
        };
        let cue = RecordedCue {
            start: at,
            key,
            mode,
            address: None,
            missing: None,
            value,
            release: None,
        };
        // A knob move is a stream: each event waits for feedback too, so the first one that
        // receives it teaches the address and the rest inherit it.
        self.pending.push(Pending {
            cue: cue.clone(),
            opened_at: at,
            released: false,
        });
        Vec::new()
    }

    /// An OSC message from Resolume at `at`. It is matched to the oldest pending MIDI event
    /// of the same kind: a Trigger for a note, a Float for a knob.
    ///
    /// Returns nothing: the cue is completed when its window closes, so that a Piano's
    /// release is included.
    pub fn on_osc(&mut self, message: &OscMessage, at: ShowTime) {
        if !self.recording {
            return;
        }
        if !usable_feedback(message) {
            return;
        }
        // Find a pending event that started at or before this feedback and is still inside
        // its window.
        let Some(index) = self.pending.iter().position(|p| {
            p.cue.address.is_none() && at >= p.opened_at && at <= p.opened_at + self.window
        }) else {
            return;
        };
        let pending = &mut self.pending[index];
        pending.cue.address = Some(message.address.clone());
        pending.cue.missing = None;
        // A CC's feedback value is more accurate than the 7-bit MIDI value.
        if pending.cue.mode == RecordedMode::Float {
            if let Some(Arg::Float(v)) = message.args.first() {
                pending.cue.value = *v;
            }
        }
        // Any other pending event of the same key and no address inherits it: a knob's
        // stream would otherwise produce dozens of unaddressed cues.
        let key = pending.cue.key;
        let address = pending.cue.address.clone();
        for other in &mut self.pending {
            if other.cue.key == key
                && other.cue.address.is_none()
                && other.opened_at + self.window >= at
            {
                other.cue.address = address.clone();
            }
        }
    }

    /// Close every window that has passed and return the finished cues, oldest first.
    pub fn tick(&mut self, now: ShowTime) -> Vec<RecordedCue> {
        let mut done = Vec::new();
        let window = self.window;
        self.pending.retain(|pending| {
            // A cue is finished when its feedback window has passed.
            //
            // A note with a release became a Piano the moment the release arrived; a note
            // without one is a tap, and a Trigger. In both cases the window decides, so a
            // pad held past it stops looking like a Piano and is recorded as the tap it
            // demonstrably was. A genuinely held note that never releases is closed by
            // `finish` when REC stops.
            if now > pending.opened_at + window {
                let mut cue = pending.cue.clone();
                if cue.address.is_none() {
                    cue.missing = Some(MissingAddress::NoFeedback);
                }
                done.push(cue);
                false
            } else {
                true
            }
        });
        done.sort_by_key(|c| c.start);
        done
    }

    /// Finish everything now, whether or not its window has passed (stopping REC).
    pub fn finish(&mut self, now: ShowTime) -> Vec<RecordedCue> {
        let _ = now;
        let mut done: Vec<RecordedCue> = self
            .pending
            .drain(..)
            .map(|mut p| {
                if p.cue.address.is_none() {
                    p.cue.missing = Some(MissingAddress::NoFeedback);
                }
                p.cue
            })
            .collect();
        done.sort_by_key(|c| c.start);
        done
    }
}

/// Whether an OSC message is the kind Resolume sends when a cue is triggered.
///
/// Position and tempo chatter is excluded: those arrive all the time and would be learned
/// as cue addresses. What is left is the "something happened" category: a connect, an
/// opacity, a fader.
fn usable_feedback(message: &OscMessage) -> bool {
    let address = message.address.as_str();
    // Continuous composition state, never a cue.
    for noise in [
        "/composition/position",
        "/composition/tempocontroller",
        "/composition/master",
        "/composition/average",
        "/tempo",
    ] {
        if address.starts_with(noise) {
            return false;
        }
    }
    // A connect is always a cue action.
    if address.ends_with("/connect") {
        return true;
    }
    // Otherwise it must carry a value a cue can send.
    message.args.iter().any(|a| a.as_f32().is_some())
}

/// Merge cues that share an address within `tolerance`.
///
/// The rules, in order:
///
/// * Two **Triggers** on one address within the tolerance are one cue (a bouncing pad or a
///   double-tap). The earlier one wins.
/// * A **Trigger** followed within the tolerance by another Trigger *later* than the
///   tolerance is kept: that is the operator playing the clip twice.
/// * **Floats** on one address merge into a single cue whose value is the latest, because a
///   knob's stream is one gesture.
/// * A **Piano** absorbs a Trigger on the same address inside its own span.
/// * Cues without an address are never merged with each other: they may be different clips.
pub fn dedupe(mut cues: Vec<RecordedCue>, tolerance: ShowTime) -> Vec<RecordedCue> {
    cues.sort_by(|a, b| a.start.cmp(&b.start).then(a.key.cmp(&b.key)));
    let mut out: Vec<RecordedCue> = Vec::with_capacity(cues.len());
    for cue in cues {
        let Some(address) = &cue.address else {
            // No address: keep it, but never merge.
            out.push(cue);
            continue;
        };
        let existing = out.iter_mut().rev().find(|c| {
            c.address.as_ref() == Some(address)
                && (cue.start - c.start) <= tolerance
                && !(c.mode == RecordedMode::Piano
                    && cue.start > c.start + c.release.unwrap_or(ShowTime::ZERO) - c.start)
        });
        match existing {
            Some(prev) if prev.mode == RecordedMode::Float && cue.mode == RecordedMode::Float => {
                // A knob's stream is one gesture: keep the start, take the latest value.
                prev.value = cue.value;
            }
            Some(prev) if prev.mode == RecordedMode::Piano && cue.mode == RecordedMode::Trigger => {
                // The pad's release already described this action.
            }
            Some(_) => {
                // Two triggers on one address within the tolerance: one action.
            }
            None => out.push(cue),
        }
    }
    out
}

/// A summary for the UI: how many cues got addresses, how many need help.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordReport {
    pub total: usize,
    pub with_address: usize,
    pub missing: BTreeMap<&'static str, usize>,
}

impl RecordReport {
    pub fn of(cues: &[RecordedCue]) -> Self {
        let mut report = Self {
            total: cues.len(),
            ..Self::default()
        };
        for cue in cues {
            if cue.address.is_some() {
                report.with_address += 1;
            } else if let Some(missing) = cue.missing {
                *report
                    .missing
                    .entry(match missing {
                        MissingAddress::NoFeedback => "no feedback",
                        MissingAddress::UnusableFeedback => "unusable feedback",
                    })
                    .or_insert(0) += 1;
            }
        }
        report
    }
}

/// A human-readable line for the operator.
pub fn describe(cue: &RecordedCue) -> String {
    let key = if cue.key.note {
        format!("note {} ch {}", cue.key.number, cue.key.channel + 1)
    } else {
        format!("CC {} ch {}", cue.key.number, cue.key.channel + 1)
    };
    match &cue.address {
        Some(a) => format!("{key} -> {} ({})", a, cue.mode.as_str()),
        None => format!(
            "{key} -> no address yet: {}",
            cue.missing
                .map_or("waiting for feedback", MissingAddress::advice)
        ),
    }
}

/// Match a message against a binding: re-exported so callers do not need both crates.
pub fn key_matches(binding: hs_model::MidiBinding, message: MidiMessage) -> bool {
    matches(binding, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hs_timecode::ShowTime;

    fn ms(v: i64) -> ShowTime {
        ShowTime::from_millis(v)
    }

    fn note(number: u8, velocity: u8) -> MidiMessage {
        MidiMessage::NoteOn {
            channel: 0,
            note: number,
            velocity,
        }
    }

    fn cc(controller: u8, value: u8) -> MidiMessage {
        MidiMessage::ControlChange {
            channel: 0,
            controller,
            value,
        }
    }

    fn osc(address: &str, value: Option<f32>) -> OscMessage {
        let args = value.map(|v| vec![Arg::Float(v)]).unwrap_or_default();
        OscMessage::new(address, args)
    }

    fn recording() -> Recorder {
        let mut r = Recorder::new();
        r.start();
        r
    }

    #[test]
    fn a_note_with_feedback_becomes_a_trigger_with_its_address() {
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        r.on_osc(
            &osc("/composition/layers/1/clips/4/connect", Some(1.0)),
            ms(30),
        );
        let cues = r.tick(ms(200));
        assert_eq!(cues.len(), 1);
        assert_eq!(
            cues[0].address.as_deref(),
            Some("/composition/layers/1/clips/4/connect")
        );
        assert_eq!(cues[0].mode, RecordedMode::Trigger);
        assert_eq!(cues[0].start, ms(0));
        assert!(!cues[0].needs_address());
    }

    #[test]
    fn a_note_without_feedback_is_kept_with_advice() {
        let mut r = recording();
        r.on_midi(note(40, 100), ms(500));
        let cues = r.tick(ms(800));
        assert_eq!(cues.len(), 1);
        assert!(cues[0].needs_address());
        assert_eq!(cues[0].missing, Some(MissingAddress::NoFeedback));
        assert!(describe(&cues[0]).contains("OSC Output"));
        assert!(MissingAddress::NoFeedback
            .advice()
            .contains("Output all OSC messages"));
    }

    #[test]
    fn feedback_outside_the_window_does_not_count() {
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        // 300 ms later: too late.
        r.on_osc(
            &osc("/composition/layers/1/clips/4/connect", Some(1.0)),
            ms(300),
        );
        let cues = r.tick(ms(400));
        assert!(cues[0].needs_address(), "the window is 150 ms");
    }

    #[test]
    fn a_knob_becomes_a_float_with_the_feedback_value() {
        let mut r = recording();
        r.on_midi(cc(7, 64), ms(0));
        r.on_osc(
            &osc("/composition/layers/2/video/opacity", Some(0.42)),
            ms(20),
        );
        let cues = r.tick(ms(300));
        assert_eq!(cues[0].mode, RecordedMode::Float);
        assert!(
            (cues[0].value - 0.42).abs() < 1e-6,
            "the feedback value is more accurate than 64/127"
        );
    }

    #[test]
    fn a_knob_stream_inherits_one_address() {
        let mut r = recording();
        for (i, v) in [10u8, 20, 30, 40].iter().enumerate() {
            r.on_midi(cc(7, *v), ms(i as i64 * 10));
        }
        r.on_osc(
            &osc("/composition/layers/2/video/opacity", Some(0.3)),
            ms(35),
        );
        let cues = r.tick(ms(500));
        assert!(cues.len() >= 3);
        assert!(
            cues.iter()
                .all(|c| c.address.as_deref() == Some("/composition/layers/2/video/opacity")),
            "every event of the stream must inherit the address: {cues:?}"
        );
    }

    #[test]
    fn a_pad_with_release_becomes_a_piano() {
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        r.on_osc(
            &osc("/composition/layers/1/clips/2/connect", Some(1.0)),
            ms(10),
        );
        r.on_midi(
            MidiMessage::NoteOff {
                channel: 0,
                note: 36,
            },
            ms(400),
        );
        let cues = r.tick(ms(700));
        assert_eq!(cues[0].mode, RecordedMode::Piano);
        assert_eq!(cues[0].release, Some(ms(400)));
    }

    #[test]
    fn a_note_still_held_at_the_window_is_recorded_as_a_trigger() {
        // Holding past the feedback window stops looking like a Piano and becomes the tap
        // it demonstrably was. A release afterwards does not retro-fit it.
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        let cues = r.tick(ms(500));
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].mode, RecordedMode::Trigger);
        r.on_midi(
            MidiMessage::NoteOff {
                channel: 0,
                note: 36,
            },
            ms(600),
        );
        assert!(r.tick(ms(700)).is_empty(), "the cue was already recorded");
    }

    #[test]
    fn stopping_rec_finishes_everything() {
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        r.on_midi(cc(7, 20), ms(5));
        r.stop();
        assert!(!r.is_recording());
        // Nothing new is recorded once stopped.
        assert!(r.on_midi(note(37, 100), ms(10)).is_empty());
        let cues = r.finish(ms(20));
        assert_eq!(cues.len(), 2);
        assert!(cues
            .iter()
            .all(|c| c.missing == Some(MissingAddress::NoFeedback)));
    }

    #[test]
    fn when_not_recording_nothing_happens() {
        let mut r = Recorder::new();
        assert!(r.on_midi(note(36, 100), ms(0)).is_empty());
        r.on_osc(&osc("/a", Some(1.0)), ms(1));
        assert!(r.tick(ms(1000)).is_empty());
        assert_eq!(r.waiting(), 0);
    }

    #[test]
    fn composition_chatter_is_not_feedback() {
        let mut r = recording();
        r.on_midi(note(36, 100), ms(0));
        for noise in [
            "/composition/position",
            "/composition/tempocontroller/tempo",
            "/composition/master",
        ] {
            r.on_osc(&osc(noise, Some(0.5)), ms(10));
        }
        let cues = r.tick(ms(300));
        assert!(
            cues[0].needs_address(),
            "chatter must not be learned as an address"
        );
    }

    #[test]
    fn dedupe_merges_repeats_on_one_address() {
        let base = RecordedCue {
            start: ms(0),
            key: MidiBindingKey {
                channel: 0,
                note: true,
                number: 36,
            },
            mode: RecordedMode::Trigger,
            address: Some("/a/connect".into()),
            missing: None,
            value: 1.0,
            release: None,
        };
        let a = base.clone();
        let b = RecordedCue {
            start: ms(40),
            ..base.clone()
        };
        let c = RecordedCue {
            start: ms(400),
            ..base.clone()
        };
        let out = dedupe(vec![a.clone(), b, c.clone()], DEFAULT_DEDUPE);
        assert_eq!(out.len(), 2, "the bounce merges, the later hit stays");
        assert_eq!(out[0].start, ms(0));
        assert_eq!(out[1].start, ms(400));
    }

    #[test]
    fn dedupe_merges_a_knob_stream_into_one_float() {
        let mk = |t: i64, v: f32| RecordedCue {
            start: ms(t),
            key: MidiBindingKey {
                channel: 0,
                note: false,
                number: 7,
            },
            mode: RecordedMode::Float,
            address: Some("/b/opacity".into()),
            missing: None,
            value: v,
            release: None,
        };
        let out = dedupe(vec![mk(0, 0.1), mk(30, 0.2), mk(60, 0.9)], DEFAULT_DEDUPE);
        assert_eq!(out.len(), 1);
        assert!((out[0].value - 0.9).abs() < 1e-6, "the latest value wins");
        assert_eq!(out[0].start, ms(0), "the gesture starts where it started");
    }

    #[test]
    fn dedupe_keeps_different_addresses_and_unaddressed_cues() {
        let mk = |addr: Option<&str>, t: i64| RecordedCue {
            start: ms(t),
            key: MidiBindingKey {
                channel: 0,
                note: true,
                number: 1,
            },
            mode: RecordedMode::Trigger,
            address: addr.map(str::to_owned),
            missing: None,
            value: 1.0,
            release: None,
        };
        let out = dedupe(
            vec![
                mk(Some("/a"), 0),
                mk(Some("/b"), 10),
                mk(None, 20),
                mk(None, 25),
            ],
            DEFAULT_DEDUPE,
        );
        assert_eq!(
            out.len(),
            4,
            "different addresses and unaddressed cues all stay"
        );
    }

    #[test]
    fn dedupe_is_stable_and_sorted() {
        let mk = |addr: &str, t: i64| RecordedCue {
            start: ms(t),
            key: MidiBindingKey {
                channel: 0,
                note: true,
                number: 1,
            },
            mode: RecordedMode::Trigger,
            address: Some(addr.into()),
            missing: None,
            value: 1.0,
            release: None,
        };
        let out = dedupe(
            vec![mk("/b", 500), mk("/a", 100), mk("/a", 900)],
            DEFAULT_DEDUPE,
        );
        let starts: Vec<_> = out.iter().map(|c| c.start).collect();
        assert_eq!(starts, [ms(100), ms(500), ms(900)]);
        // Running it again changes nothing.
        assert_eq!(dedupe(out.clone(), DEFAULT_DEDUPE), out);
    }

    #[test]
    fn the_report_says_what_the_operator_has_to_fix() {
        let with = RecordedCue {
            start: ms(0),
            key: MidiBindingKey {
                channel: 0,
                note: true,
                number: 1,
            },
            mode: RecordedMode::Trigger,
            address: Some("/a".into()),
            missing: None,
            value: 1.0,
            release: None,
        };
        let without = RecordedCue {
            address: None,
            missing: Some(MissingAddress::NoFeedback),
            ..with.clone()
        };
        let report = RecordReport::of(&[with, without]);
        assert_eq!((report.total, report.with_address), (2, 1));
        assert_eq!(report.missing.get("no feedback"), Some(&1));
    }

    #[test]
    fn keys_are_described_for_a_human() {
        let cue = RecordedCue {
            start: ms(0),
            key: MidiBindingKey {
                channel: 2,
                note: false,
                number: 74,
            },
            mode: RecordedMode::Float,
            address: Some("/x".into()),
            missing: None,
            value: 0.5,
            release: None,
        };
        assert!(describe(&cue).contains("CC 74 ch 3"), "{}", describe(&cue));
    }

    #[test]
    fn key_matches_is_the_learn_matcher() {
        let binding = hs_model::MidiBinding {
            channel: 0,
            kind: hs_model::MidiKind::Note,
            number: 36,
        };
        assert!(key_matches(binding, note(36, 100)));
        assert!(
            !key_matches(binding, note(36, 0)),
            "a release is not a press"
        );
    }
}
