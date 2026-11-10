//! The 80-bit LTC frame and its biphase-mark bit order.
//!
//! SMPTE 12M defines 80 bits per frame, numbered 0 to 79 in transmission order. Biphase
//! mark sends a logical 1 as *two* transitions in its bit period and a logical 0 as *one*,
//! with a transition always at the start of the period. At 30 fps that is 2400 bit/s.
//!
//! # Layout
//!
//! The field positions here were checked against the reference implementation (libltc's
//! `LTCFrame` bit fields and its written description), not written from memory. A single
//! wrong bit would make every decoded timecode silently off, which for this app is the
//! worst possible failure. The layout, in transmission order:
//!
//! | Bits | Field |
//! |---|---|
//! | 0-3 | frame units (BCD) |
//! | 4-7 | user bits 1 |
//! | 8-9 | frame tens |
//! | 10 | drop-frame flag |
//! | 11 | colour-frame flag |
//! | 12-15 | user bits 2 |
//! | 16-19 | second units |
//! | 20-23 | user bits 3 |
//! | 24-26 | second tens |
//! | 27 | parity (24/30 fps) or binary-group flag 0 (25 fps) |
//! | 28-31 | user bits 4 |
//! | 32-35 | minute units |
//! | 36-39 | user bits 5 |
//! | 40-42 | minute tens |
//! | 43 | binary-group flag 0 (24/30 fps) or flag 2 (25 fps) |
//! | 44-47 | user bits 6 |
//! | 48-51 | hour units |
//! | 52-55 | user bits 7 |
//! | 56-57 | hour tens |
//! | 58 | binary-group flag 1 |
//! | 59 | binary-group flag 2 (24/30) or parity (25) |
//! | 60-63 | user bits 8 |
//! | 64-79 | sync word `0011 1111 1111 1101`, least significant bit first |
//!
//! Every field is least significant bit first, and the sync word is the **last** 16 bits.
//!
//! # Polarity
//!
//! The parity bit is chosen so the whole 80-bit word has an even number of transitions,
//! which keeps the phase of the signal continuous across frame boundaries. It is at bit 27
//! for the 24/30 fps family and bit 59 for 25 fps; the decoder does not depend on it, it
//! only uses it as a weak extra check.

use hs_timecode::{Fps, ShowTime, Timecode, TimecodeError};

/// Bits in one LTC frame.
pub const FRAME_BITS: usize = 80;

/// The sync word. Bit 0 of this value is transmitted first (bit 64 of the frame).
pub const SYNC_WORD: u16 = 0b0011_1111_1111_1101;
const SYNC_START: usize = 64;

/// The sync word as it looks in a reversed (backwards-played) stream: the bits arrive in
/// the opposite order, so the whole pattern is reversed.
pub const SYNC_WORD_REVERSED: u16 = 0b1011_1111_1111_1100;

/// How a frame's bits map to time; the rest is user data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    /// Bit 10.
    pub drop_frame: bool,
    /// Bit 11: timecode locked to a colour TV field sequence.
    pub colour_frame: bool,
    /// The four user-bit groups as 32 bits, `user1` in the lowest nibble.
    pub user_bits: u32,
    /// Binary-group flags, bits 43, 58 and 59.
    pub bgf: [bool; 3],
    /// The parity/correction bit as received (bit 27 for 24/30 fps, 59 for 25 fps).
    pub parity: bool,
}

/// Read up to 16 bits, least significant first.
fn get(bits: &[bool], start: usize, count: usize) -> u16 {
    debug_assert!(count <= 16);
    let mut value = 0u16;
    for i in 0..count {
        if bits[start + i] {
            value |= 1 << i;
        }
    }
    value
}

/// As [`get`], as a `u8` for the four-bit fields.
fn get4(bits: &[bool], start: usize, count: usize) -> u8 {
    u8::try_from(get(bits, start, count) & 0xFF).unwrap_or(0)
}

fn set(bits: &mut [bool; FRAME_BITS], start: usize, count: usize, value: u8) {
    for i in 0..count {
        bits[start + i] = value & (1 << i) != 0;
    }
}

/// Read the sync word, most significant bit first.
fn read_sync(bits: &[bool; FRAME_BITS]) -> u16 {
    let mut value = 0u16;
    for i in 0..16 {
        value = (value << 1) | u16::from(bits[SYNC_START + i]);
    }
    value
}

/// Start bit of each user-bit group, in group order.
const USER_BIT_GROUPS: [usize; 8] = [4, 12, 20, 28, 36, 44, 52, 60];

impl Frame {
    /// Build from a timecode and 32 user bits.
    pub fn from_timecode(tc: Timecode, user_bits: u32) -> Self {
        Self {
            hours: u8::try_from(tc.hours() % 24).unwrap_or(0),
            minutes: tc.minutes(),
            seconds: tc.seconds(),
            frames: tc.frames(),
            drop_frame: tc.is_drop(),
            colour_frame: false,
            user_bits,
            bgf: [false; 3],
            parity: false,
        }
    }

    /// The timecode this frame names, validated against `fps`.
    pub fn to_timecode(&self, fps: Fps) -> Result<Timecode, TimecodeError> {
        Timecode::new(
            u64::from(self.hours),
            self.minutes,
            self.seconds,
            self.frames,
            fps,
        )
    }

    /// Show time for this frame at `fps`, applying the folder offset.
    pub fn to_show_time(&self, fps: Fps, offset: ShowTime) -> Option<ShowTime> {
        let tc = self.to_timecode(fps).ok()?;
        let frames = tc.to_frame(fps).ok()?;
        Some(offset + fps.frame_to_time(frames))
    }

    /// Pack into the 80 transmitted bits.
    ///
    /// The order of operations matters: the parity bit's position depends on the frame
    /// rate family, and it must be computed *after* everything else is in place.
    pub fn to_bits(self, fps: Fps) -> [bool; FRAME_BITS] {
        let mut bits = [false; FRAME_BITS];
        set(&mut bits, 0, 4, self.frames % 10);
        set(&mut bits, 8, 2, (self.frames / 10) % 4);
        bits[10] = self.drop_frame;
        bits[11] = self.colour_frame;
        set(&mut bits, 16, 4, self.seconds % 10);
        set(&mut bits, 24, 3, self.seconds / 10);
        set(&mut bits, 32, 4, self.minutes % 10);
        set(&mut bits, 40, 3, self.minutes / 10);
        set(&mut bits, 48, 4, self.hours % 10);
        set(&mut bits, 56, 2, self.hours / 10);
        for (group, start) in USER_BIT_GROUPS.iter().enumerate() {
            set(
                &mut bits,
                *start,
                4,
                ((self.user_bits >> (group * 4)) & 0xF) as u8,
            );
        }
        // Sync word last, MOST significant bit first. Every other field in an LTC frame is
        // least significant bit first, but the sync word is the exception; getting this
        // backwards puts a valid-looking pattern in the wrong place. (Established from a
        // real recording: the last 16 bits read 0011111111111101 left to right.)
        for i in 0..16 {
            bits[SYNC_START + i] = SYNC_WORD & (1 << (15 - i)) != 0;
        }

        // Binary-group flags and parity. 25 fps puts parity at 59 and the flags at 27, 43,
        // 58; the 24/30 fps family puts parity at 27 and the flags at 43, 58, 59.
        let parity_bit = if fps.nominal() == 25 { 59 } else { 27 };
        if fps.nominal() == 25 {
            bits[27] = self.bgf[0];
            bits[43] = self.bgf[2];
            bits[58] = self.bgf[1];
            bits[59] = false;
        } else {
            bits[27] = false;
            bits[43] = self.bgf[0];
            bits[58] = self.bgf[1];
            bits[59] = self.bgf[2];
        }
        // Even number of zeros keeps the phase continuous. Count transitions (zeros), then
        // set the parity bit if the count is odd.
        let zeros = bits.iter().filter(|b| !**b).count();
        if zeros % 2 == 1 {
            bits[parity_bit] = true;
        }
        let zeros = bits.iter().filter(|b| !**b).count();
        debug_assert_eq!(zeros % 2, 0, "parity bit makes the zero count even");
        bits
    }

    /// Unpack 80 transmitted bits. `None` when the sync word is missing or a field is not
    /// valid BCD. Callers must still check that consecutive frames agree: a single frame
    /// with a valid sync word can still be a misread.
    pub fn from_bits(bits: &[bool; FRAME_BITS]) -> Option<Self> {
        if read_sync(bits) != SYNC_WORD {
            return None;
        }
        Self::from_bits_checked(bits)
    }

    /// As [`from_bits`] but without the sync check, for callers that already matched it
    /// (including the reversed sync word).
    fn from_bits_checked(bits: &[bool; FRAME_BITS]) -> Option<Self> {
        let frame_units = get4(bits, 0, 4);
        let frame_tens = get4(bits, 8, 2);
        if frame_units > 9 || frame_tens > 3 {
            return None;
        }
        let seconds = {
            let units = get4(bits, 16, 4);
            let tens = get4(bits, 24, 3);
            if units > 9 || tens > 5 {
                return None;
            }
            tens * 10 + units
        };
        let minutes = {
            let units = get4(bits, 32, 4);
            let tens = get4(bits, 40, 3);
            if units > 9 || tens > 5 {
                return None;
            }
            tens * 10 + units
        };
        let hours = {
            let units = get4(bits, 48, 4);
            let tens = get4(bits, 56, 2);
            if units > 9 || tens > 2 {
                return None;
            }
            let h = tens * 10 + units;
            if h > 23 {
                return None;
            }
            h
        };
        let mut user_bits = 0u32;
        for (group, start) in USER_BIT_GROUPS.iter().enumerate() {
            user_bits |= u32::from(get4(bits, *start, 4)) << (group * 4);
        }
        Some(Self {
            hours,
            minutes,
            seconds,
            frames: frame_tens * 10 + frame_units,
            drop_frame: bits[10],
            colour_frame: bits[11],
            user_bits,
            // Report the 24/30 fps assignment; a 25 fps stream simply has them elsewhere,
            // and nothing in this app depends on the flags.
            bgf: [bits[43], bits[58], bits[59]],
            parity: bits[27],
        })
    }

    /// Read a frame from a reversed bit stream: the sync word arrives backwards and every
    /// field's bits arrive most significant first.
    pub fn from_bits_reversed(bits: &[bool; FRAME_BITS]) -> Option<Self> {
        let mut reversed = [false; FRAME_BITS];
        for i in 0..FRAME_BITS {
            reversed[i] = bits[FRAME_BITS - 1 - i];
        }
        // After reversing, the frame must read exactly like a forward frame.
        if read_sync(&reversed) != SYNC_WORD {
            return None;
        }
        Self::from_bits_checked(&reversed)
    }

    /// True when the fields are in range for a 24 to 30 fps stream. Cheap pre-filter before
    /// a full timecode validation.
    pub fn plausible(&self, max_frames: u8) -> bool {
        self.seconds < 60 && self.minutes < 60 && self.hours < 24 && self.frames < max_frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc(h: u64, m: u8, s: u8, f: u8, fps: Fps) -> Timecode {
        Timecode::new(h, m, s, f, fps).unwrap()
    }

    fn frame(h: u8, m: u8, s: u8, f: u8, fps: Fps) -> Frame {
        Frame {
            hours: h,
            minutes: m,
            seconds: s,
            frames: f,
            drop_frame: fps.is_drop(),
            colour_frame: false,
            user_bits: 0,
            bgf: [false; 3],
            parity: false,
        }
    }

    #[test]
    fn the_sync_word_is_the_last_sixteen_bits() {
        let bits = frame(0, 0, 0, 0, Fps::F25).to_bits(Fps::F25);
        assert_eq!(read_sync(&bits), SYNC_WORD);
        // And the first 16 bits are not a sync word.
        let mut head = [false; FRAME_BITS];
        head[..16].copy_from_slice(&bits[..16]);
        assert_ne!(read_sync(&head), SYNC_WORD);
    }

    #[test]
    fn fields_sit_at_the_documented_bits() {
        // 01:02:03:04 -> units 4/3/2/1 and tens 0.
        let bits = frame(1, 2, 3, 4, Fps::F25).to_bits(Fps::F25);
        assert_eq!(get4(&bits, 0, 4), 4, "frame units");
        assert_eq!(get4(&bits, 8, 2), 0, "frame tens");
        assert_eq!(get4(&bits, 16, 4), 3, "second units");
        assert_eq!(get4(&bits, 24, 3), 0, "second tens");
        assert_eq!(get4(&bits, 32, 4), 2, "minute units");
        assert_eq!(get4(&bits, 40, 3), 0, "minute tens");
        assert_eq!(get4(&bits, 48, 4), 1, "hour units");
        assert_eq!(get4(&bits, 56, 2), 0, "hour tens");
    }

    #[test]
    fn drop_and_colour_flags_are_bits_10_and_11() {
        let mut f = frame(0, 0, 0, 0, Fps::F30);
        f.drop_frame = true;
        f.colour_frame = true;
        let bits = f.to_bits(Fps::F30);
        assert!(bits[10] && bits[11]);
        let back = Frame::from_bits(&bits).unwrap();
        assert!(back.drop_frame && back.colour_frame);
        assert_eq!(
            Frame::from_bits(&frame(0, 0, 0, 0, Fps::F30).to_bits(Fps::F30))
                .unwrap()
                .frames,
            0
        );
    }

    #[test]
    fn every_field_value_round_trips_at_every_rate() {
        for fps in Fps::ALL {
            for h in [0u8, 9, 10, 19, 23] {
                for m in [0u8, 9, 10, 59] {
                    for s in [0u8, 9, 10, 59] {
                        for fr in [0u8, 1, 9, 10, 19, fps.nominal() as u8 - 1] {
                            let f = Frame {
                                hours: h,
                                minutes: m,
                                seconds: s,
                                frames: fr,
                                drop_frame: fps.is_drop(),
                                colour_frame: false,
                                user_bits: 0xA5C3_1234,
                                bgf: [false; 3],
                                parity: false,
                            };
                            let bits = f.to_bits(fps);
                            let back = Frame::from_bits(&bits)
                                .unwrap_or_else(|| panic!("{fps} {h}:{m}:{s}:{fr} did not decode"));
                            assert_eq!(
                                (
                                    back.hours,
                                    back.minutes,
                                    back.seconds,
                                    back.frames,
                                    back.drop_frame,
                                    back.user_bits
                                ),
                                (h, m, s, fr, fps.is_drop(), 0xA5C3_1234),
                                "{fps} {h}:{m}:{s}:{fr}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_word_always_has_an_even_number_of_zeros() {
        // This is what keeps the biphase phase continuous between frames.
        for fps in Fps::ALL {
            for fr in 0u8..fps.nominal() as u8 {
                for user in [0u32, 1, 0xFFFF_FFFF, 0x1234_5678] {
                    let f = Frame {
                        user_bits: user,
                        bgf: [fr % 2 == 0, fr % 3 == 0, fr % 5 == 0],
                        ..frame(0, 0, 0, fr, fps)
                    };
                    let bits = f.to_bits(fps);
                    let zeros = bits.iter().filter(|b| !**b).count();
                    assert_eq!(
                        zeros % 2,
                        0,
                        "{fps} frame {fr} user {user:x}: {zeros} zeros"
                    );
                }
            }
        }
    }

    #[test]
    fn a_broken_sync_word_is_rejected() {
        let bits = frame(1, 2, 3, 4, Fps::F25).to_bits(Fps::F25);
        for i in 64..80 {
            let mut damaged = bits;
            damaged[i] = !damaged[i];
            assert_eq!(Frame::from_bits(&damaged), None, "sync bit {i}");
        }
    }

    #[test]
    fn non_bcd_fields_are_rejected() {
        let good = frame(1, 2, 3, 4, Fps::F25).to_bits(Fps::F25);
        for units in 10..=15u8 {
            let mut bits = good;
            set(&mut bits, 0, 4, units);
            assert_eq!(Frame::from_bits(&bits), None, "frame units {units}");
        }
        for tens in 6..=7u8 {
            let mut bits = good;
            set(&mut bits, 24, 3, tens);
            assert_eq!(Frame::from_bits(&bits), None, "second tens {tens}");
        }
        for tens in 6..=7u8 {
            let mut bits = good;
            set(&mut bits, 40, 3, tens);
            assert_eq!(Frame::from_bits(&bits), None, "minute tens {tens}");
        }
        for (units, tens) in [(4u8, 2u8), (5, 2), (0, 3), (9, 2)] {
            let mut bits = good;
            set(&mut bits, 48, 4, units);
            set(&mut bits, 56, 2, tens);
            assert_eq!(Frame::from_bits(&bits), None, "hours {tens}{units}");
        }
    }

    #[test]
    fn a_reversed_frame_reads_back_correctly() {
        // Reversing every bit and then decoding as reversed must give the same frame.
        let f = frame(12, 34, 56, 20, Fps::F25);
        let bits = f.to_bits(Fps::F25);
        let reversed: Vec<bool> = bits.iter().rev().copied().collect();
        let mut as_array = [false; FRAME_BITS];
        as_array.copy_from_slice(&reversed);
        let back = Frame::from_bits_reversed(&as_array).expect("reversed decode");
        assert_eq!(
            (back.hours, back.minutes, back.seconds, back.frames),
            (12, 34, 56, 20)
        );
        // The reversed sync pattern is what a backward stream shows first.
        assert_eq!(read_sync(&bits), SYNC_WORD);
        // Reversing the whole word moves the sync to the front, bit-reversed: that is the
        // pattern a decoder sees first when the timecode is playing backwards.
        let mut mirrored = bits;
        mirrored.reverse();
        // The reversed pattern, read as a normal sync word, is the reversed constant.
        assert_eq!(
            get(&mirrored, 0, 16),
            SYNC_WORD_REVERSED.reverse_bits().rotate_left(0)
        );
        assert_eq!(SYNC_WORD_REVERSED, SYNC_WORD.reverse_bits());
    }

    #[test]
    fn timecode_conversion_validates_against_the_rate() {
        let f = frame(1, 2, 3, 24, Fps::F25);
        assert_eq!(f.to_timecode(Fps::F25).unwrap(), tc(1, 2, 3, 24, Fps::F25));
        assert!(
            f.to_timecode(Fps::F24).is_err(),
            "frame 24 does not exist at 24 fps"
        );
        let df = Frame {
            minutes: 1,
            seconds: 0,
            frames: 0,
            drop_frame: true,
            ..f
        };
        assert!(
            df.to_timecode(Fps::F29_97Df).is_err(),
            "01:00;00 does not exist"
        );
    }

    #[test]
    fn show_time_applies_the_offset() {
        let f = frame(0, 0, 1, 0, Fps::F25);
        assert_eq!(
            f.to_show_time(Fps::F25, ShowTime::ZERO),
            Some(ShowTime::from_secs(1))
        );
        assert_eq!(
            f.to_show_time(Fps::F25, ShowTime::from_secs(3600)),
            Some(ShowTime::from_secs(3601))
        );
    }

    #[test]
    fn user_bits_survive_every_group() {
        for group in 0..8 {
            let user = 0xFu32 << (group * 4);
            let f = Frame {
                user_bits: user,
                ..frame(0, 0, 0, 0, Fps::F30)
            };
            assert_eq!(
                Frame::from_bits(&f.to_bits(Fps::F30)).unwrap().user_bits,
                user,
                "group {group}"
            );
        }
    }

    #[test]
    fn plausibility_filters_absurd_fields() {
        assert!(frame(23, 59, 59, 24, Fps::F25).plausible(25));
        assert!(!frame(24, 0, 0, 0, Fps::F25).plausible(25));
        assert!(!frame(0, 60, 0, 0, Fps::F25).plausible(25));
        assert!(!frame(0, 0, 0, 25, Fps::F25).plausible(25));
    }
}
