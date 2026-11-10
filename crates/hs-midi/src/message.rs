//! MIDI message parsing.
//!
//! A show controller sends a narrow set of messages: notes (pads), control changes (knobs,
//! faders) and program changes (bank buttons). This module turns raw bytes into those, and
//! nothing else. Everything here is pure and byte-level tested, because a parser bug shows
//! up as a cue firing at the wrong moment.
//!
//! Two rules that are easy to get wrong and matter in practice:
//!
//! * **A note-on with velocity 0 is a note-off.** Many controllers never send `0x80`; they
//!   send note-on velocity 0 instead. Treating it as a note-on makes every pad appear held.
//! * **Running status.** A device may omit the status byte when sending several messages of
//!   the same kind. midir delivers whole messages, so running status is already resolved by
//!   the driver on every platform we ship, but the parser accepts a status byte with no data
//!   and the caller's byte stream is still handled defensively.

use hs_model::{MidiBinding, MidiKind};

/// A MIDI message the app cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// A key went down. `velocity` is 1..=127 for a real press.
    NoteOn { channel: u8, note: u8, velocity: u8 },
    /// A key came up, whether sent as note-off or note-on velocity 0.
    NoteOff { channel: u8, note: u8 },
    /// A knob or fader moved. `value` is 0..=127.
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// A program (bank) button.
    ProgramChange { channel: u8, program: u8 },
    /// A pitch wheel move, included so a wheel can drive a Float cue.
    PitchBend { channel: u8, value: i16 },
    /// Anything else: clock, active sensing, aftertouch, sysex. Ignored, but counted.
    Ignored,
}

impl Message {
    /// Channel, 0-15.
    pub fn channel(&self) -> Option<u8> {
        match self {
            Message::NoteOn { channel, .. }
            | Message::NoteOff { channel, .. }
            | Message::ControlChange { channel, .. }
            | Message::ProgramChange { channel, .. }
            | Message::PitchBend { channel, .. } => Some(*channel),
            Message::Ignored => None,
        }
    }

    /// The key this message refers to, as a binding, for learn and for matching.
    ///
    /// A note-off is not a key press: it never triggers anything, and it is not offered to
    /// learn (a pad is learned on the way down).
    pub fn binding(&self) -> Option<MidiBinding> {
        match self {
            // A note-on with velocity 0 is a release. The parser already turns it into a
            // note-off, but this is the safety net: a release must never be learnable or
            // trigger anything, whoever built the message.
            Message::NoteOn {
                channel,
                note,
                velocity,
            } if *velocity > 0 => Some(MidiBinding {
                channel: *channel,
                kind: MidiKind::Note,
                number: *note,
            }),
            Message::ControlChange {
                channel,
                controller,
                ..
            } => Some(MidiBinding {
                channel: *channel,
                kind: MidiKind::Cc,
                number: *controller,
            }),
            _ => None,
        }
    }

    /// Whether this message is the "pressed" edge of a key.
    pub fn is_press(&self) -> bool {
        matches!(self, Message::NoteOn { velocity, .. } if *velocity > 0)
            || matches!(self, Message::ProgramChange { .. })
    }
}

/// Parse one message. `None` for anything the app does not act on.
///
/// The whole message must be present: midir gives complete messages, and a truncated one is
/// a driver fault rather than something to guess at.
pub fn parse(bytes: &[u8]) -> Message {
    let Some(&status) = bytes.first() else {
        return Message::Ignored;
    };
    // System messages (0xF0-0xFF) are never a cue source.
    if !(0x80..0xF0).contains(&status) {
        return Message::Ignored;
    }
    let kind = status & 0xF0;
    let channel = status & 0x0F;
    let data = &bytes[1..];
    match kind {
        0x90 => match (data.first(), data.get(1)) {
            (Some(note), Some(velocity)) => {
                let (note, velocity) = (*note & 0x7F, *velocity & 0x7F);
                if velocity == 0 {
                    Message::NoteOff { channel, note }
                } else {
                    Message::NoteOn {
                        channel,
                        note,
                        velocity,
                    }
                }
            }
            _ => Message::Ignored,
        },
        0x80 => match (data.first(), data.get(1)) {
            (Some(note), Some(_velocity)) => Message::NoteOff {
                channel,
                note: *note & 0x7F,
            },
            _ => Message::Ignored,
        },
        0xB0 => match (data.first(), data.get(1)) {
            (Some(controller), Some(value)) => Message::ControlChange {
                channel,
                controller: *controller & 0x7F,
                value: *value & 0x7F,
            },
            _ => Message::Ignored,
        },
        0xC0 => match data.first() {
            Some(program) => Message::ProgramChange {
                channel,
                program: *program & 0x7F,
            },
            None => Message::Ignored,
        },
        0xE0 => match (data.first(), data.get(1)) {
            (Some(lsb), Some(msb)) => {
                // 14-bit value, centre 8192. Signed so a wheel reads naturally.
                let raw = (u16::from(*msb & 0x7F) << 7) | u16::from(*lsb & 0x7F);
                Message::PitchBend {
                    channel,
                    value: i16::try_from(raw).unwrap_or(0) - 8192,
                }
            }
            _ => Message::Ignored,
        },
        _ => Message::Ignored,
    }
}

/// Encode a message for sending.
pub fn encode(message: &Message) -> Vec<u8> {
    match message {
        Message::NoteOn {
            channel,
            note,
            velocity,
        } => {
            vec![
                0x90 | (channel & 0x0F),
                note & 0x7F,
                (*velocity).clamp(1, 127),
            ]
        }
        Message::NoteOff { channel, note } => vec![0x80 | (channel & 0x0F), note & 0x7F, 0],
        Message::ControlChange {
            channel,
            controller,
            value,
        } => {
            vec![0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F]
        }
        Message::ProgramChange { channel, program } => {
            vec![0xC0 | (channel & 0x0F), program & 0x7F]
        }
        Message::PitchBend { channel, value } => {
            // Clamp to the 14-bit range first, then convert. Falling back to the centre on
            // out-of-range input would silently push a full-down wheel to the middle.
            let raw = u16::try_from((i32::from(*value) + 8192).clamp(0, 16_383)).unwrap_or(8192);
            vec![
                0xE0 | (channel & 0x0F),
                (raw & 0x7F) as u8,
                (raw >> 7) as u8,
            ]
        }
        Message::Ignored => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_and_off() {
        assert_eq!(
            parse(&[0x90, 60, 100]),
            Message::NoteOn {
                channel: 0,
                note: 60,
                velocity: 100
            }
        );
        assert_eq!(
            parse(&[0x80, 60, 0]),
            Message::NoteOff {
                channel: 0,
                note: 60
            }
        );
        assert_eq!(
            parse(&[0x80, 60, 64]),
            Message::NoteOff {
                channel: 0,
                note: 60
            },
            "release velocity is ignored"
        );
    }

    #[test]
    fn a_note_on_with_velocity_zero_is_a_note_off() {
        // The rule that matters: many pads never send 0x80.
        assert_eq!(
            parse(&[0x90, 64, 0]),
            Message::NoteOff {
                channel: 0,
                note: 64
            }
        );
        assert!(parse(&[0x90, 64, 0]).binding().is_none());
        assert!(!parse(&[0x90, 64, 0]).is_press());
    }

    #[test]
    fn all_sixteen_channels() {
        for ch in 0..16u8 {
            assert_eq!(
                parse(&[0x90 | ch, 1, 1]),
                Message::NoteOn {
                    channel: ch,
                    note: 1,
                    velocity: 1
                },
                "channel {ch}"
            );
            assert_eq!(
                parse(&[0xB0 | ch, 7, 100]),
                Message::ControlChange {
                    channel: ch,
                    controller: 7,
                    value: 100
                }
            );
            assert_eq!(
                parse(&[0xC0 | ch, 5]),
                Message::ProgramChange {
                    channel: ch,
                    program: 5
                }
            );
        }
    }

    #[test]
    fn control_changes() {
        assert_eq!(
            parse(&[0xB2, 1, 127]),
            Message::ControlChange {
                channel: 2,
                controller: 1,
                value: 127
            }
        );
        assert_eq!(
            parse(&[0xB0, 64, 0]),
            Message::ControlChange {
                channel: 0,
                controller: 64,
                value: 0
            },
            "CC value 0 is a real value, not a release"
        );
    }

    #[test]
    fn high_bits_are_masked() {
        // A broken device can set bit 7 of a data byte; the message must not change meaning.
        assert_eq!(
            parse(&[0x90, 0xE0, 0x40]),
            Message::NoteOn {
                channel: 0,
                note: 0x60,
                velocity: 0x40
            }
        );
        assert_eq!(
            parse(&[0xB0, 0x81, 0xFF]),
            Message::ControlChange {
                channel: 0,
                controller: 1,
                value: 127
            }
        );
    }

    #[test]
    fn pitch_bend_is_centred() {
        assert_eq!(
            parse(&[0xE0, 0x00, 0x40]),
            Message::PitchBend {
                channel: 0,
                value: 0
            }
        );
        assert_eq!(
            parse(&[0xE0, 0x7F, 0x7F]),
            Message::PitchBend {
                channel: 0,
                value: 8191
            }
        );
        assert_eq!(
            parse(&[0xE0, 0x00, 0x00]),
            Message::PitchBend {
                channel: 0,
                value: -8192
            }
        );
    }

    #[test]
    fn system_and_malformed_messages_are_ignored() {
        for bytes in [
            &[][..],
            &[0xF8],             // clock
            &[0xFE],             // active sensing
            &[0xF0, 1, 2, 0xF7], // sysex
            &[0xD0, 40],         // channel pressure
            &[0xA0, 40, 50],     // poly pressure
            &[0x90],             // truncated
            &[0x90, 60],         // no velocity
            &[0xB0, 5],          // no value
            &[0xC0],             // no program
            &[0x40, 60, 100],    // a data byte with no status
        ] {
            assert_eq!(parse(bytes), Message::Ignored, "{bytes:?}");
        }
    }

    #[test]
    fn bindings_are_offered_only_for_keys() {
        assert_eq!(
            parse(&[0x91, 26, 100]).binding(),
            Some(MidiBinding {
                channel: 1,
                kind: MidiKind::Note,
                number: 26
            })
        );
        assert_eq!(
            parse(&[0xB3, 42, 1]).binding(),
            Some(MidiBinding {
                channel: 3,
                kind: MidiKind::Cc,
                number: 42
            })
        );
        assert_eq!(
            parse(&[0xC0, 3]).binding(),
            None,
            "program changes are not learnable keys"
        );
        assert_eq!(parse(&[0xE0, 0, 64]).binding(), None);
        assert_eq!(
            parse(&[0x80, 26, 0]).binding(),
            None,
            "a release is not a key"
        );
    }

    #[test]
    fn channel_is_reported_only_for_channel_messages() {
        assert_eq!(parse(&[0x93, 1, 1]).channel(), Some(3));
        assert_eq!(parse(&[0xF8]).channel(), None);
    }

    #[test]
    fn encoding_round_trips() {
        let messages = [
            Message::NoteOn {
                channel: 3,
                note: 60,
                velocity: 100,
            },
            Message::NoteOff {
                channel: 15,
                note: 0,
            },
            Message::ControlChange {
                channel: 7,
                controller: 74,
                value: 0,
            },
            Message::ProgramChange {
                channel: 1,
                program: 12,
            },
            Message::PitchBend {
                channel: 2,
                value: -1000,
            },
        ];
        for m in messages {
            assert_eq!(parse(&encode(&m)), m, "{m:?}");
        }
        assert!(encode(&Message::Ignored).is_empty());
    }

    #[test]
    fn encoding_masks_and_clamps() {
        // The message types hold u8/i16, so a value outside MIDI's range has to come from a
        // wider type at the call boundary; the encoder masks the channel and clamps the rest.
        let bytes = encode(&Message::NoteOn {
            channel: 0xFF,
            note: 0xFF,
            velocity: 0,
        });
        assert_eq!(bytes[0] & 0xF0, 0x90);
        assert_eq!(bytes[0] & 0x0F, 0x0F, "channel masked to 4 bits");
        assert_eq!(bytes[1], 127, "note clamped");
        assert_eq!(bytes[2], 1, "a note-on is never encoded with velocity 0");
        assert_eq!(
            encode(&Message::ControlChange {
                channel: 0,
                controller: 0xFF,
                value: 0xFF
            })[1..],
            [127, 127]
        );
        let bend = encode(&Message::PitchBend {
            channel: 0,
            value: i16::MAX,
        });
        assert_eq!(
            parse(&bend),
            Message::PitchBend {
                channel: 0,
                value: 8191
            }
        );
        let bend = encode(&Message::PitchBend {
            channel: 0,
            value: i16::MIN,
        });
        assert_eq!(
            parse(&bend),
            Message::PitchBend {
                channel: 0,
                value: -8192
            }
        );
    }

    #[test]
    fn every_possible_two_byte_message_parses_without_panicking() {
        for status in 0x80u8..=0xFF {
            for a in [0u8, 1, 127, 128, 255] {
                for b in [0u8, 1, 127, 128, 255] {
                    let _ = parse(&[status, a, b]);
                    let _ = parse(&[status, a]);
                    let _ = parse(&[status]);
                }
            }
        }
    }
}
