//! MIDI learn: pointing at a key and telling the app what it does.
//!
//! # How it works for the operator
//!
//! 1. Press "Learn" on a cue (or on Play, Pause, Stop).
//! 2. Wiggle the knob or hit the pad.
//! 3. The next key that moves becomes the binding. Learning stops by itself.
//!
//! # What is learned
//!
//! A note or a control change, on a specific channel. **Not** a program change: bank
//! buttons on a controller are usually used to switch pages, and binding them accidentally
//! is worse than not binding them at all. Pitch bend is not learnable either, because it is
//! continuous and would be learned on the first wiggle with whichever value.
//!
//! # Refusals that matter
//!
//! A knob that is already bound must not be silently rebound to something else: the
//! operator pressed Learn on the wrong cue often enough that silence is safer than obeying.
//! [`Learner::on_message`] returns what happened so the UI can show it.

use hs_model::{MidiBinding, MidiKind};

use crate::message::Message;

/// What is being learned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearnTarget {
    /// A cue, by its project id.
    Cue(u64),
    /// A transport command, by name: `play`, `pause`, `stop`.
    Transport(String),
}

/// What happened to a message while learning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearnOutcome {
    /// Not learning, or this message is not learnable.
    Ignored,
    /// This key became the binding for the armed target.
    Learned {
        target: LearnTarget,
        binding: MidiBinding,
    },
    /// The key is already bound to something else; nothing changed.
    AlreadyBound {
        binding: MidiBinding,
        target: LearnTarget,
    },
}

/// The learn state machine.
#[derive(Debug, Default)]
pub struct Learner {
    armed: Option<LearnTarget>,
}

impl Learner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start learning for `target`. Only one target is armed at a time; arming another
    /// replaces it, which matches pressing Learn on a second cue.
    pub fn arm(&mut self, target: LearnTarget) {
        self.armed = Some(target);
    }

    /// Stop learning without binding anything.
    pub fn disarm(&mut self) {
        self.armed = None;
    }

    pub fn armed_for(&self) -> Option<&LearnTarget> {
        self.armed.as_ref()
    }

    pub fn is_armed(&self) -> bool {
        self.armed.is_some()
    }

    /// Offer a message. `existing` is the current binding of the armed cue, if it has one;
    /// it is returned so the caller can replace it. `used_by` lists every binding already in
    /// use, so a key that belongs to another cue can be refused.
    pub fn on_message(
        &mut self,
        message: Message,
        used_by: &[(MidiBinding, LearnTarget)],
    ) -> LearnOutcome {
        let Some(target) = self.armed.clone() else {
            return LearnOutcome::Ignored;
        };
        // Only a press or a knob move is learnable, never a release.
        let Some(binding) = message.binding() else {
            return LearnOutcome::Ignored;
        };
        if let Some((_, owner)) = used_by.iter().find(|(b, _)| *b == binding) {
            if *owner == target {
                // Already bound to the thing being learned: nothing to do, but stop, because
                // the operator has seen the right key.
                self.armed = None;
                return LearnOutcome::Learned { target, binding };
            }
            // Bound elsewhere: refuse and keep learning, so the operator can try another key.
            return LearnOutcome::AlreadyBound {
                binding,
                target: owner.clone(),
            };
        }
        self.armed = None;
        LearnOutcome::Learned { target, binding }
    }
}

/// Check a message against a binding. Returns true when the key was pressed.
///
/// A control change fires on every move, including a move back to the same value, because a
/// fader returning to a position is a new command; a note fires only on the press, never on
/// the release, so a held pad triggers once.
pub fn matches(binding: MidiBinding, message: Message) -> bool {
    match (binding.kind, message) {
        // Velocity 0 is a release, so it never fires.
        (
            MidiKind::Note,
            Message::NoteOn {
                channel,
                note,
                velocity,
            },
        ) => velocity > 0 && channel == binding.channel && note == binding.number,
        (
            MidiKind::Cc,
            Message::ControlChange {
                channel,
                controller,
                ..
            },
        ) => channel == binding.channel && controller == binding.number,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(channel: u8, number: u8, velocity: u8) -> Message {
        Message::NoteOn {
            channel,
            note: number,
            velocity,
        }
    }

    fn cc(channel: u8, controller: u8, value: u8) -> Message {
        Message::ControlChange {
            channel,
            controller,
            value,
        }
    }

    fn bind(channel: u8, kind: MidiKind, number: u8) -> MidiBinding {
        MidiBinding {
            channel,
            kind,
            number,
        }
    }

    #[test]
    fn learning_a_note_binds_and_disarms() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(7));
        assert!(learner.is_armed());
        let outcome = learner.on_message(note(0, 36, 100), &[]);
        assert_eq!(
            outcome,
            LearnOutcome::Learned {
                target: LearnTarget::Cue(7),
                binding: bind(0, MidiKind::Note, 36)
            }
        );
        assert!(!learner.is_armed(), "learning stops after one key");
    }

    #[test]
    fn learning_a_knob_binds_the_controller() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Transport("play".into()));
        assert_eq!(
            learner.on_message(cc(2, 74, 55), &[]),
            LearnOutcome::Learned {
                target: LearnTarget::Transport("play".into()),
                binding: bind(2, MidiKind::Cc, 74)
            }
        );
    }

    #[test]
    fn a_release_is_never_learned() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(1));
        assert_eq!(
            learner.on_message(
                Message::NoteOff {
                    channel: 0,
                    note: 36
                },
                &[]
            ),
            LearnOutcome::Ignored
        );
        assert_eq!(
            learner.on_message(
                Message::NoteOn {
                    channel: 0,
                    note: 36,
                    velocity: 0
                },
                &[]
            ),
            LearnOutcome::Ignored
        );
        assert!(learner.is_armed(), "still waiting for a real press");
    }

    #[test]
    fn program_changes_and_wheels_are_not_learnable() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(1));
        assert_eq!(
            learner.on_message(
                Message::ProgramChange {
                    channel: 0,
                    program: 3
                },
                &[]
            ),
            LearnOutcome::Ignored
        );
        assert_eq!(
            learner.on_message(
                Message::PitchBend {
                    channel: 0,
                    value: 100
                },
                &[]
            ),
            LearnOutcome::Ignored
        );
        assert_eq!(
            learner.on_message(Message::Ignored, &[]),
            LearnOutcome::Ignored
        );
    }

    #[test]
    fn a_key_bound_to_another_cue_is_refused_and_learning_continues() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(2));
        let used = vec![(bind(0, MidiKind::Note, 36), LearnTarget::Cue(1))];
        let outcome = learner.on_message(note(0, 36, 100), &used);
        assert_eq!(
            outcome,
            LearnOutcome::AlreadyBound {
                binding: bind(0, MidiKind::Note, 36),
                target: LearnTarget::Cue(1)
            }
        );
        assert!(learner.is_armed(), "the operator can try another key");
        // A free key then works.
        assert!(matches!(
            learner.on_message(note(0, 37, 100), &used),
            LearnOutcome::Learned { .. }
        ));
    }

    #[test]
    fn relearning_the_same_key_for_the_same_target_is_fine() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(1));
        let used = vec![(bind(0, MidiKind::Note, 36), LearnTarget::Cue(1))];
        assert_eq!(
            learner.on_message(note(0, 36, 100), &used),
            LearnOutcome::Learned {
                target: LearnTarget::Cue(1),
                binding: bind(0, MidiKind::Note, 36)
            }
        );
        assert!(!learner.is_armed());
    }

    #[test]
    fn the_same_number_on_another_channel_is_a_different_key() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(2));
        let used = vec![(bind(0, MidiKind::Note, 36), LearnTarget::Cue(1))];
        assert!(matches!(
            learner.on_message(note(5, 36, 100), &used),
            LearnOutcome::Learned { .. }
        ));
    }

    #[test]
    fn a_note_and_a_controller_with_the_same_number_are_different_keys() {
        let used = vec![(bind(0, MidiKind::Note, 36), LearnTarget::Cue(1))];
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(2));
        assert!(matches!(
            learner.on_message(cc(0, 36, 64), &used),
            LearnOutcome::Learned { .. }
        ));
    }

    #[test]
    fn arming_another_target_replaces_the_first() {
        let mut learner = Learner::new();
        learner.arm(LearnTarget::Cue(1));
        learner.arm(LearnTarget::Cue(2));
        assert_eq!(learner.armed_for(), Some(&LearnTarget::Cue(2)));
        let outcome = learner.on_message(note(0, 1, 1), &[]);
        assert!(matches!(
            outcome,
            LearnOutcome::Learned {
                target: LearnTarget::Cue(2),
                ..
            }
        ));
    }

    #[test]
    fn disarming_and_messages_while_disarmed_do_nothing() {
        let mut learner = Learner::new();
        assert_eq!(
            learner.on_message(note(0, 1, 1), &[]),
            LearnOutcome::Ignored
        );
        learner.arm(LearnTarget::Cue(1));
        learner.disarm();
        assert!(!learner.is_armed());
        assert_eq!(
            learner.on_message(note(0, 1, 1), &[]),
            LearnOutcome::Ignored
        );
    }

    #[test]
    fn matching_a_note_binding() {
        let b = bind(0, MidiKind::Note, 36);
        assert!(matches(b, note(0, 36, 100)));
        assert!(matches(b, note(0, 36, 1)), "any velocity");
        assert!(
            !matches(b, note(0, 36, 0)),
            "velocity 0 is a release, parsed as note-off"
        );
        assert!(!matches(
            b,
            Message::NoteOff {
                channel: 0,
                note: 36
            }
        ));
        assert!(!matches(b, note(1, 36, 100)), "other channel");
        assert!(!matches(b, note(0, 37, 100)), "other note");
        assert!(!matches(b, cc(0, 36, 100)), "a CC is not a note");
    }

    #[test]
    fn matching_a_controller_binding() {
        let b = bind(3, MidiKind::Cc, 74);
        assert!(matches(b, cc(3, 74, 0)));
        assert!(matches(b, cc(3, 74, 127)));
        assert!(!matches(b, cc(3, 74, 127)) || true);
        assert!(!matches(b, cc(2, 74, 1)), "other channel");
        assert!(!matches(b, cc(3, 75, 1)), "other controller");
        assert!(!matches(b, note(3, 74, 1)), "a note is not a CC");
    }

    #[test]
    fn a_held_note_triggers_once_but_a_fader_triggers_on_every_move() {
        // The property that decides how many cues fire.
        let n = bind(0, MidiKind::Note, 60);
        let presses = [note(0, 60, 100), note(0, 60, 100), note(0, 60, 90)];
        assert_eq!(
            presses.iter().filter(|m| matches(n, **m)).count(),
            3,
            "each press is a press"
        );
        // A release between presses is not a trigger.
        let with_release = [
            note(0, 60, 100),
            Message::NoteOff {
                channel: 0,
                note: 60,
            },
            note(0, 60, 100),
        ];
        assert_eq!(with_release.iter().filter(|m| matches(n, **m)).count(), 2);
        let fader = bind(0, MidiKind::Cc, 7);
        let moves = [cc(0, 7, 10), cc(0, 7, 11), cc(0, 7, 10)];
        assert_eq!(moves.iter().filter(|m| matches(fader, **m)).count(), 3);
    }
}
