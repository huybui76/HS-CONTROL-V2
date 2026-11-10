//! A streaming LTC decoder.
//!
//! # How a frame is found
//!
//! The bit stream is a continuous run of 80-bit words. The decoder slides a window of 80
//! bits along the stream and looks for the sync word in the last 16 positions. When it
//! finds one, it has a candidate frame.
//!
//! # Why a single good-looking frame is not enough
//!
//! A noisy or damaged signal can produce a window with a valid sync word and plausible BCD
//! fields that is nonetheless wrong: a dropped bit shifts everything, and BCD leaves enough
//! room for a shifted word to look valid. Emitting that frame would make the show jump.
//! So a candidate is only reported once **two consecutive frames agree**: the same time,
//! one frame later. A real stream always satisfies that; a misread almost never does. The
//! cost is one frame of latency (40 ms at 25 fps), which is far below any operator's
//! perception and far below the cost of a wrong jump.
//!
//! # Direction
//!
//! Playing a tape or a file backwards produces a bit-reversed frame, which the decoder
//! recognises from the reversed sync word. Such frames are reported with `reverse = true`
//! and their time still decreases, so the caller can decide what to do (the show clock
//! simply ignores them by default).

use std::collections::VecDeque;

use hs_timecode::{Fps, ShowTime};

use crate::biphase::{self, BitOptions};
use crate::frame::{Frame, FRAME_BITS};

/// A frame the decoder is confident about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decoded {
    pub frame: Frame,
    /// Sample index of the frame's first bit.
    pub start: usize,
    /// Sample index of the frame's end.
    pub end: usize,
    /// True when the stream was playing backwards.
    pub reverse: bool,
    /// Bit period when this frame was decoded, in samples.
    pub period: f32,
}

impl Decoded {
    /// Show time of this frame at `fps`, with the LTC offset applied.
    pub fn show_time(&self, fps: Fps, offset: ShowTime) -> Option<ShowTime> {
        self.frame.to_show_time(fps, offset)
    }
}

/// The decoder.
///
/// Feed it samples as they arrive. It keeps the pending half-bit, the bit period estimate
/// and the last confirmed frame, so a stream decodes identically however it is cut into
/// buffers. Audio is not retained beyond the sample needed to close the current frame.
#[derive(Debug)]
pub struct Decoder {
    extractor: biphase::BitExtractor,
    /// Raw samples not yet turned into edges, plus the absolute index of their first sample.
    window: Vec<f32>,
    window_base: usize,
    /// Absolute sample index of the last sample examined for an edge.
    scanned_to: usize,
    /// Frame rate expected in the stream, used to check that consecutive frames advance by
    /// one. Defaults to 25, changed with `with_fps`.
    fps: Fps,
    /// The high/low state of the last edge, so the edge detector can continue across pushes.
    state: i8,
    /// Range of the audio, used for the thresholds. Fixed once enough has been heard.
    min: f32,
    max: f32,
    hysteresis: f32,
    bits: VecDeque<biphase::TimedBit>,
    previous: Option<Decoded>,
    /// Set when `previous` is a candidate that has not yet been confirmed.
    anchor_pending: bool,
    rejected: u64,
    dropped_bits: u64,
    /// Samples consumed since the last edge, for the next edge measurement.
    since_edge: f32,
}

impl Decoder {
    /// `samples_per_bit` seeds the period estimate (sample rate divided by bit rate).
    pub fn new(samples_per_bit: f32) -> Self {
        Self {
            extractor: biphase::BitExtractor::new(samples_per_bit, BitOptions::default()),
            window: Vec::new(),
            window_base: 0,
            scanned_to: 0,
            fps: Fps::F25,
            state: 0,
            min: f32::INFINITY,
            max: f32::NEG_INFINITY,
            hysteresis: 0.2,
            bits: VecDeque::new(),
            previous: None,
            anchor_pending: false,
            rejected: 0,
            dropped_bits: 0,
            since_edge: 0.0,
        }
    }

    /// Seed from a frame rate and sample rate, when both are known.
    pub fn for_rate(rate: u32, fps: Fps) -> Self {
        let nominal = fps.numerator() as f32 / fps.denominator() as f32;
        Self::new(rate as f32 / (nominal * 80.0)).with_fps(fps)
    }

    /// Tell the decoder which frame rate the stream carries, so that consecutive frames can
    /// be checked against the right number of frames per second.
    pub fn with_fps(mut self, fps: Fps) -> Self {
        self.fps = fps;
        self
    }

    /// Hysteresis for edge detection: 0.1 for a clean signal, 0.35 for a noisy one.
    pub fn with_hysteresis(mut self, hysteresis: f32) -> Self {
        self.hysteresis = hysteresis.clamp(0.0, 0.49);
        self
    }

    pub fn with_options(mut self, options: BitOptions) -> Self {
        self.extractor = biphase::BitExtractor::new(self.extractor.period(), options);
        self
    }

    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    pub fn dropped_bits(&self) -> u64 {
        self.dropped_bits
    }

    pub fn period(&self) -> f32 {
        self.extractor.period()
    }

    /// Forget the stream, e.g. after a deliberate seek into the file.
    pub fn reset(&mut self) {
        self.extractor.reset();
        self.window.clear();
        self.window_base += self.window.len();
        self.scanned_to = self.window_base;
        self.state = 0;
        self.min = f32::INFINITY;
        self.max = f32::NEG_INFINITY;
        self.bits.clear();
        self.previous = None;
        self.anchor_pending = false;
        self.since_edge = 0.0;
    }

    /// Feed samples. Returns the frames that became trustworthy during this call.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Decoded> {
        if samples.is_empty() {
            return Vec::new();
        }
        self.window.extend_from_slice(samples);
        let mut out = Vec::new();
        self.scan(&mut out);
        self.frame(&mut out);
        self.trim_window();
        out
    }

    /// Turn the unscanned part of the window into edges and bits.
    fn scan(&mut self, out: &mut Vec<Decoded>) {
        let start = self.scanned_to - self.window_base;
        if start >= self.window.len() {
            return;
        }
        // Track the range over what has been seen so far. It converges in a few tens of
        // milliseconds and then stays put, so the thresholds do not wander.
        for s in &self.window[start..] {
            if s.is_finite() {
                self.min = self.min.min(*s);
                self.max = self.max.max(*s);
            }
        }
        let (lo, hi) = if self.min.is_finite() && self.max - self.min > 1e-6 {
            let centre = (self.min + self.max) * 0.5;
            let band = (self.max - self.min) * self.hysteresis;
            (centre - band, centre + band)
        } else {
            (f32::NEG_INFINITY, f32::INFINITY)
        };

        let mut bits = Vec::new();
        for i in start..self.window.len() {
            let s = self.window[i];
            if !s.is_finite() {
                continue;
            }
            let crossed = match self.state {
                1 => s < lo,
                -1 => s > hi,
                _ => s > hi || s < lo,
            };
            if crossed {
                self.state = if s > hi { 1 } else { -1 };
                self.extractor.edge(self.window_base + i, &mut bits);
            }
        }
        self.scanned_to = self.window_base + self.window.len();
        self.bits.extend(bits);
        let _ = out;
    }

    /// Look for frames in the accumulated bits.
    ///
    /// The frame boundary is found by the sync word, not by counting 80 bits from wherever
    /// the stream happened to start. A candidate window is 80 bits *ending* at a sync word,
    /// so the search walks the stream one bit at a time and checks whether the 80 bits that
    /// end here parse. This is what makes the decoder align after lock-in, after a dropout
    /// and at the very first sample, and it does not depend on any starting offset.
    fn frame(&mut self, out: &mut Vec<Decoded>) {
        // Need one candidate window plus the bits still to be examined.
        while self.bits.len() >= FRAME_BITS {
            let mut window = [false; FRAME_BITS];
            for (i, b) in self.bits.iter().take(FRAME_BITS).enumerate() {
                window[i] = b.bit;
            }
            let candidate = Frame::from_bits(&window)
                .map(|frame| (frame, false))
                .or_else(|| Frame::from_bits_reversed(&window).map(|frame| (frame, true)));

            match candidate {
                Some((frame, reverse)) => {
                    let first = self.bits.front().copied().unwrap_or(biphase::TimedBit {
                        at: 0,
                        bit: false,
                        period: self.period(),
                    });
                    let last = self.bits.get(FRAME_BITS - 1).copied().unwrap_or(first);
                    let decoded = Decoded {
                        frame,
                        start: first.at,
                        end: last.at + (self.period() * 1.5).max(1.0) as usize,
                        reverse,
                        period: first.period,
                    };
                    let fps = self.fps;
                    let confirmed = self
                        .previous
                        .is_some_and(|prev| agrees_at(prev, decoded, fps));
                    if confirmed {
                        out.push(decoded);
                        self.previous = Some(decoded);
                        self.drop_bits(FRAME_BITS);
                        self.anchor_pending = false;
                        continue;
                    }
                    if self.previous.is_none() {
                        // No reference yet: hold this frame and let the next confirm it.
                        // Consume nothing, so if this window is a shifted view of a real
                        // frame the search can still find the aligned one.
                        self.previous = Some(decoded);
                        self.anchor_pending = true;
                        self.drop_bits(1);
                        continue;
                    }
                    // A valid frame that does not follow the previous one. Either the
                    // stream jumped (an edit) or the previous frame was the misaligned one.
                    // Slide one bit and keep looking; never report on a guess.
                    self.rejected += 1;
                    self.previous = None;
                    self.anchor_pending = false;
                    self.drop_bits(1);
                    continue;
                }
                None => {
                    self.dropped_bits += 1;
                    self.drop_bits(1);
                }
            }
        }
    }

    fn drop_bits(&mut self, count: usize) {
        for _ in 0..count {
            self.bits.pop_front();
        }
    }

    /// Keep only the audio still needed.
    ///
    /// A frame needs the audio of the 80 bits it is made from, plus the edges that close
    /// its last bit and the half-bit that may be pending. The margin is deliberately
    /// generous: a frame with a long run of zero bits produces a long stretch of audio with
    /// only slow transitions, and trimming into that stretch loses the frame. Audio is cheap
    /// (a few hundred kilobytes) and correctness is not.
    fn trim_window(&mut self) {
        let keep_from = self.bits.front().map_or(self.scanned_to, |b| b.at);
        // Two frames of audio before the oldest buffered bit.
        let margin = (self.period() * FRAME_BITS as f32 * 2.0) as usize;
        let keep_from = keep_from.saturating_sub(margin);
        if keep_from <= self.window_base {
            return;
        }
        let drop = keep_from - self.window_base;
        if drop < self.window.len() {
            self.window.drain(..drop);
            self.window_base = keep_from;
        }
        // Bound memory when the input never yields a frame at all.
        if self.window.len() > 8_000_000 {
            let keep = 2_000_000;
            let drop = self.window.len() - keep;
            self.window.drain(..drop);
            self.window_base += drop;
        }
    }
}

/// Whether `next` follows `prev` the way a real stream does.
///
/// A forward stream advances by exactly one frame, or by two when a frame was missed. A
/// backwards stream goes down by one. Anything else is a jump or a misread, and a misread
/// is far more likely than a genuine jump, so it is not trusted.
///
/// The comparison has to use the *rate's* frames per second. Using a fixed 40 (a common
/// mistake) makes the step from `:24` to `:00` look like 16 frames at 25 fps, and every
/// second boundary would be rejected: exactly the pattern this decoder originally had.
fn agrees_at(prev: Decoded, next: Decoded, fps: Fps) -> bool {
    if prev.reverse != next.reverse {
        return false;
    }
    let rate = u64::from(fps.nominal());
    let day = 24u64 * 3600 * rate;
    let a = frame_ordinal(&prev.frame, rate);
    let b = frame_ordinal(&next.frame, rate);
    let forward = (b + day - a) % day;
    let backward = (a + day - b) % day;
    if next.reverse {
        backward == 1 || backward == 2
    } else {
        forward == 1 || forward == 2
    }
}

/// A monotone ordinal for a frame's time fields at `rate` frames per second.
fn frame_ordinal(f: &Frame, rate: u64) -> u64 {
    (u64::from(f.hours) * 3600 + u64::from(f.minutes) * 60 + u64::from(f.seconds)) * rate
        + u64::from(f.frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biphase::{encode_frame, EncodeOptions};
    use hs_timecode::Timecode;

    /// Render `count` consecutive frames into audio.
    fn stream(start: Timecode, fps: Fps, count: usize, rate: u32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut tc = start;
        for _ in 0..count {
            let bits = Frame::from_timecode(tc, 0).to_bits(fps);
            let fps_f = fps.numerator() as f64 / fps.denominator() as f64;
            encode_frame(&bits, rate, fps_f, EncodeOptions::default(), &mut out);
            tc = tc.checked_add_frames(1, fps).unwrap();
        }
        out
    }

    fn decode_all(samples: &[f32], rate: u32, fps: Fps, chunk: usize) -> Vec<Decoded> {
        // Seed with the exact bit period for this rate, which is what a real caller knows.
        let bit_rate = fps.numerator() as f64 / fps.denominator() as f64 * 80.0;
        let mut d = Decoder::new(rate as f32 / bit_rate as f32);
        let mut out = Vec::new();
        for chunk in samples.chunks(chunk) {
            out.extend(d.push(chunk));
        }
        out
    }

    #[test]
    fn a_forward_stream_decodes_every_frame_after_lock() {
        let fps = Fps::F25;
        let start = Timecode::new(0, 0, 1, 0, fps).unwrap();
        let samples = stream(start, fps, 20, 48_000);
        let decoded = decode_all(&samples, 48_000, fps, 1024);
        // The first frame is only the reference for the second, so 19 of 20 are reported
        // (18 once the very first frame is also lost to lock-in).
        assert!(decoded.len() >= 17, "only {} frames", decoded.len());
        let mut expected = start.checked_add_frames(1, fps).unwrap();
        for d in &decoded {
            assert!(!d.reverse);
            assert_eq!(
                d.frame.to_timecode(fps).unwrap(),
                expected,
                "frame sequence"
            );
            expected = expected.checked_add_frames(1, fps).unwrap();
        }
    }

    #[test]
    fn chunking_does_not_change_the_result() {
        let fps = Fps::F25;
        let samples = stream(Timecode::new(1, 2, 3, 0, fps).unwrap(), fps, 12, 48_000);
        let whole = decode_all(&samples, 48_000, fps, usize::MAX);
        for chunk in [37usize, 64, 128, 1000, 4000] {
            let chunked = decode_all(&samples, 48_000, fps, chunk);
            assert_eq!(chunked.len(), whole.len(), "chunk {chunk}");
            for (a, b) in whole.iter().zip(chunked.iter()) {
                assert_eq!(a.frame, b.frame, "chunk {chunk}");
            }
        }
    }

    #[test]
    fn a_single_frame_is_not_reported() {
        // One frame alone has no neighbour to confirm it: this is the rule that prevents a
        // misread from moving the show.
        let fps = Fps::F25;
        let samples = stream(Timecode::new(0, 0, 0, 10, fps).unwrap(), fps, 1, 48_000);
        let decoded = decode_all(&samples, 48_000, fps, 512);
        assert!(decoded.is_empty(), "a lone frame must not be trusted");
    }

    #[test]
    fn a_tape_played_backwards_is_reported_as_reverse() {
        // A backwards tape produces the forward stream's samples in reverse order, which is
        // a different signal from a forward stream of decreasing timecodes.
        let fps = Fps::F25;
        let mut forward = stream(Timecode::new(0, 0, 5, 0, fps).unwrap(), fps, 10, 48_000);
        forward.reverse();
        let decoded = decode_all(&forward, 48_000, fps, 1024);
        assert!(!decoded.is_empty(), "a reversed stream must still decode");
        assert!(
            decoded.iter().all(|d| d.reverse),
            "backwards frames must be flagged"
        );
        // And the time decreases from frame to frame.
        for pair in decoded.windows(2) {
            let a = frame_ordinal(&pair[0].frame, 25);
            let b = frame_ordinal(&pair[1].frame, 25);
            assert!(b < a, "time must run backwards");
        }
    }

    #[test]
    fn a_gap_in_the_stream_does_not_produce_a_wrong_frame() {
        let fps = Fps::F25;
        let mut samples = stream(Timecode::new(0, 0, 2, 0, fps).unwrap(), fps, 5, 48_000);
        // Jump the timecode forward by 5 s, as an edited file would.
        let jump = stream(Timecode::new(0, 0, 7, 0, fps).unwrap(), fps, 5, 48_000);
        samples.extend(jump);
        let decoded = decode_all(&samples, 48_000, fps, 1024);
        for d in &decoded {
            let tc = d.frame.to_timecode(fps).unwrap();
            let secs = tc.seconds();
            assert!(
                secs == 2 || secs == 3 || secs == 7 || secs == 8,
                "invented {tc}"
            );
        }
    }

    #[test]
    fn silence_after_signal_reports_nothing_more() {
        let fps = Fps::F25;
        let mut samples = stream(Timecode::new(0, 0, 0, 0, fps).unwrap(), fps, 6, 48_000);
        let before = decode_all(&samples, 48_000, fps, 1024).len();
        samples.extend(std::iter::repeat_n(0.0, 48_000));
        let after = decode_all(&samples, 48_000, fps, 1024).len();
        assert_eq!(before, after, "silence must not add frames");
    }

    #[test]
    fn a_tiny_period_is_refused_instead_of_looping() {
        let mut d = Decoder::new(0.0);
        let out = d.push(&[0.5; 100]);
        assert!(out.is_empty());
        let mut d = Decoder::new(f32::NAN);
        assert!(d.push(&[0.0, 1.0, 0.0, 1.0]).is_empty());
    }

    #[test]
    fn reset_forgets_the_stream() {
        let fps = Fps::F25;
        let samples = stream(Timecode::new(0, 0, 0, 0, fps).unwrap(), fps, 6, 48_000);
        let mut d = Decoder::for_rate(48_000, Fps::F25);
        let first: Vec<_> = samples.chunks(1024).flat_map(|c| d.push(c)).collect();
        assert!(!first.is_empty());
        d.reset();
        // After a reset the same audio linds lock again from scratch.
        let again: Vec<_> = samples.chunks(1024).flat_map(|c| d.push(c)).collect();
        assert_eq!(again.len(), first.len());
    }

    #[test]
    fn counters_are_reported() {
        let fps = Fps::F25;
        let mut d = Decoder::for_rate(48_000, Fps::F25);
        let samples = stream(Timecode::new(0, 0, 0, 0, fps).unwrap(), fps, 4, 48_000);
        let _ = d.push(&samples);
        assert!(d.period() > 10.0);
        let _ = d.rejected();
        let _ = d.dropped_bits();
    }

    #[test]
    fn show_time_uses_the_offset() {
        let fps = Fps::F25;
        let d = Decoded {
            frame: Frame::from_timecode(Timecode::new(0, 0, 1, 0, fps).unwrap(), 0),
            start: 0,
            end: 1000,
            reverse: false,
            period: 24.0,
        };
        assert_eq!(
            d.show_time(fps, ShowTime::ZERO),
            Some(ShowTime::from_secs(1))
        );
        assert_eq!(
            d.show_time(fps, ShowTime::from_secs(10)),
            Some(ShowTime::from_secs(11))
        );
    }
}
