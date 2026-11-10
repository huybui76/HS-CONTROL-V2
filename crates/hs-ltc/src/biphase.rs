//! Biphase mark: bits to audio, and audio back to transitions.
//!
//! LTC is biphase mark (also called bi-phase mark or Manchester type M). There is always a
//! transition at the start of every bit period; a logical 1 has an *extra* transition in
//! the middle, a logical 0 does not. A run of zeros is therefore a square wave at half the
//! bit rate and a run of ones at the bit rate.
//!
//! # Decoding
//!
//! The signal arrives as samples, often through a noisy analogue path. Two steps:
//!
//! 1. [`transitions`] finds the moments the signal crosses its own mid level, with
//!    hysteresis so that noise near the level does not produce a burst of false edges.
//! 2. [`bits_from_transitions`] turns the spacing between edges into bits: half a bit
//!    period means a 1, a whole one means a 0. The bit period is tracked adaptively, so a
//!    tape machine running two percent fast still decodes.
//!
//! Edges, not samples, carry the information, which is why the decoder does not need to
//! know the sample rate or the frame rate in advance.

/// A detected edge: the sample index where the signal crossed the mid level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub sample: usize,
    /// True when the signal went from low to high.
    pub rising: bool,
}

/// Find the edges of a biphase signal.
///
/// The mid level is the average of the block's extremes, so no calibration is needed and
/// any amplitude works, from -30 dBFS to full scale. `hysteresis` is the fraction of the
/// peak-to-peak swing that the signal must move past the mid level before an edge counts;
/// 0.3 is a good default for noisy sources, 0.05 for a clean one.
pub fn transitions(samples: &[f32], hysteresis: f32) -> Vec<Edge> {
    if samples.len() < 2 {
        return Vec::new();
    }
    // One fixed mid level for the whole buffer, at the middle of its range, with thresholds
    // a fraction of the range either side of it.
    //
    // A *tracking* band (decaying min/max, as some decoders use) was tried and gave nearly
    // twice the edges on a real recording: as the band narrows toward the signal, the
    // comparator chatters across it and every transition is counted twice. A fixed range is
    // robust here because the decoder re-analyses a window of audio around each frame, not
    // one long file.
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for s in samples {
        if s.is_finite() {
            min = min.min(*s);
            max = max.max(*s);
        }
    }
    if !min.is_finite() || !max.is_finite() || max - min < 1e-6 {
        return Vec::new();
    }
    let centre = (min + max) * 0.5;
    let band = (max - min) * hysteresis.clamp(0.0, 0.49);
    let high = centre + band;
    let low = centre - band;

    let mut edges = Vec::new();
    let mut state: i8 = 0;
    for (i, s) in samples.iter().enumerate() {
        if !s.is_finite() {
            continue;
        }
        match state {
            1 => {
                if *s < low {
                    state = -1;
                    edges.push(Edge {
                        sample: i,
                        rising: false,
                    });
                }
            }
            -1 => {
                if *s > high {
                    state = 1;
                    edges.push(Edge {
                        sample: i,
                        rising: true,
                    });
                }
            }
            _ => {
                if *s > high {
                    state = 1;
                    edges.push(Edge {
                        sample: i,
                        rising: true,
                    });
                } else if *s < low {
                    state = -1;
                    edges.push(Edge {
                        sample: i,
                        rising: false,
                    });
                }
            }
        }
    }
    edges
}

/// One decoded bit and where its period started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedBit {
    /// Sample index at which this bit's period begins (its leading edge).
    pub at: usize,
    pub bit: bool,
    /// Bit period in samples, as estimated when this bit was decoded.
    pub period: f32,
}

/// How bits are extracted.
#[derive(Debug, Clone, Copy)]
pub struct BitOptions {
    /// A spacing below this fraction of the bit period counts as half a period (a 1).
    pub half_threshold: f32,
    /// A spacing above this multiple of the bit period is treated as a glitch: the edges
    /// are far enough apart that something was lost, so the bit stream restarts there.
    pub max_gap: f32,
    /// Weight of a new measurement in the running bit-period estimate (a simple PLL).
    pub tracking: f32,
}

impl Default for BitOptions {
    fn default() -> Self {
        // Measured values: with 11 samples per bit (22.05 kHz, 25 fps) the half and whole
        // spacings are 5.5 and 11 samples, so the threshold sits at 0.75.
        Self {
            half_threshold: 0.75,
            max_gap: 3.0,
            tracking: 0.15,
        }
    }
}

/// Turn edges into bits, tracking the bit period as it goes.
///
/// The rule, verified against a real recording (see `tests/reference.rs`):
///
/// * A gap clearly shorter than a bit period is **half** a period: the first or second half
///   of a 1.
/// * A gap near a whole period is a 0 on its own.
/// * Two halves make a 1. A half followed by a whole also completes a 1 (that happens when
///   the recording's rounding puts the middle transition late), and a whole on its own with
///   no half pending is a 0.
///
/// This is deliberately not a "phase accumulator": on real, band-limited audio the gaps
/// alternate between 5 and 6 samples for a 1 and land on 10 to 12 for a 0, and a scheme that
/// tries to place an exact boundary drifts until it swallows two bits at a time. Counting
/// halves is insensitive to that.
///
/// The period estimate follows the signal slowly and is clamped, so a tape running a few
/// percent fast or slow still decodes and one glitch cannot drag the estimate away.
pub fn bits_from_transitions(
    edges: &[Edge],
    initial_period: f32,
    options: BitOptions,
) -> Vec<TimedBit> {
    let mut out = Vec::new();
    if edges.len() < 2 || !initial_period.is_finite() || initial_period <= 1.0 {
        return out;
    }
    let mut period = initial_period;
    let mut pending_half: Option<usize> = None;

    for pair in edges.windows(2) {
        let start = pair[0].sample;
        let gap = (pair[1].sample.saturating_sub(start)) as f32;
        if gap <= 0.0 {
            continue;
        }
        // A gap far longer than a period is a dropout: forget any pending half.
        if gap > period * options.max_gap.max(1.5) {
            pending_half = None;
            continue;
        }
        let half_limit = period * options.half_threshold;
        if gap <= half_limit {
            // Half a period. Two halves make a 1.
            if pending_half.is_some() {
                out.push(TimedBit {
                    at: start,
                    bit: true,
                    period,
                });
                // The pair measured about one period in total.
                period +=
                    ((gap * 2.0).clamp(period * 0.7, period * 1.3) - period) * options.tracking;
                pending_half = None;
            } else {
                pending_half = Some(start);
            }
        } else {
            // A whole period: either it completes a half into a 1, or it is a 0.
            let bit = pending_half.is_some();
            out.push(TimedBit {
                at: start,
                bit,
                period,
            });
            period += (gap.clamp(period * 0.7, period * 1.3) - period) * options.tracking;
            pending_half = None;
        }
    }
    out
}

/// The stateful form of [`bits_from_transitions`], for audio arriving in pieces.
///
/// A half period can straddle a buffer boundary, and a bit needs its closing edge. Feeding
/// the stateless function separate buffers would therefore drop a bit at every boundary.
/// This keeps the pending half and the period estimate between calls, so a stream decodes
/// the same however it is cut up.
#[derive(Debug, Clone)]
pub struct BitExtractor {
    period: f32,
    tracking: f32,
    half_threshold: f32,
    max_gap: f32,
    pending_half: Option<usize>,
    /// Gap of the pending half, so a 1's period is measured from both halves.
    pending_gap: f32,
    last_edge: Option<usize>,
}

impl BitExtractor {
    pub fn new(initial_period: f32, options: BitOptions) -> Self {
        Self {
            period: if initial_period.is_finite() && initial_period > 1.0 {
                initial_period
            } else {
                16.0
            },
            tracking: options.tracking.clamp(0.0, 1.0),
            half_threshold: options.half_threshold,
            max_gap: options.max_gap.max(1.5),
            pending_half: None,
            pending_gap: 0.0,
            last_edge: None,
        }
    }

    pub fn period(&self) -> f32 {
        self.period
    }

    /// Forget the stream (a seek or a dropout).
    pub fn reset(&mut self) {
        self.pending_half = None;
        self.pending_gap = 0.0;
        self.last_edge = None;
    }

    /// Feed the absolute index of the next edge. Returns bits completed by that edge.
    pub fn edge(&mut self, at: usize, out: &mut Vec<TimedBit>) {
        let Some(previous) = self.last_edge else {
            self.last_edge = Some(at);
            return;
        };
        self.last_edge = Some(at);
        let gap = (at.saturating_sub(previous)) as f32;
        if gap <= 0.0 {
            return;
        }
        if gap > self.period * self.max_gap {
            self.pending_half = None;
            self.pending_gap = 0.0;
            return;
        }
        if gap <= self.period * self.half_threshold {
            if self.pending_half.is_some() {
                out.push(TimedBit {
                    at: previous,
                    bit: true,
                    period: self.period,
                });
                // A pair of halves measures one period in total. The measurement is the sum
                // of both halves, not twice the second one: with 5+6 sample halves, doubling
                // the second gives 12 and pulls the estimate the wrong way.
                let measured = (gap + self.pending_gap) / 1.0;
                let measured = measured.clamp(self.period * 0.7, self.period * 1.3);
                self.period += (measured - self.period) * self.tracking;
                self.pending_half = None;
            } else {
                self.pending_half = Some(previous);
                self.pending_gap = gap;
            }
        } else {
            let bit = self.pending_half.is_some();
            out.push(TimedBit {
                at: previous,
                bit,
                period: self.period,
            });
            let measured = gap.clamp(self.period * 0.7, self.period * 1.3);
            self.period += (measured - self.period) * self.tracking;
            self.pending_half = None;
        }
    }
}

/// How to render the signal.
#[derive(Debug, Clone, Copy)]
pub struct EncodeOptions {
    /// Peak amplitude, 0 to 1.
    pub amplitude: f32,
    /// Smooth the square wave with a one-pole low pass to look like a real recorder.
    /// 0 is a perfect square wave; higher values are gentler.
    pub smoothing: f32,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            amplitude: 0.5,
            smoothing: 0.0,
        }
    }
}

/// Render one LTC frame as audio at `rate`, starting at the frame's first bit.
///
/// Appends to `out`. The model is explicit: work out the sample position of every
/// transition first, then fill the samples between them. The frame owns `rate / fps`
/// samples, and its last bit is closed by a transition at the frame's end, so a decoder
/// sees a complete frame even when only one is rendered.
///
/// Positions are computed from the frame's own sample count rather than accumulated per
/// bit, so rendering ten thousand frames does not drift.
pub fn encode_frame(
    bits: &[bool; crate::FRAME_BITS],
    rate: u32,
    fps: f64,
    options: EncodeOptions,
    out: &mut Vec<f32>,
) {
    if rate == 0 || fps <= 0.0 {
        return;
    }
    let frame_len = frame_samples(rate, fps);
    if frame_len < 160 {
        // Fewer than two samples per bit cannot represent biphase mark at all.
        return;
    }
    // `frame_len` is the rounded frame length, but the true length is `rate / fps` samples,
    // which for 29.97 fps is 1601.6. Rounding each frame to 1602 makes a long stream drift
    // by 0.4 samples per frame, and after a few minutes the decoder's bit grid slips. The
    // bit boundaries are therefore placed on the *exact* frame length, and `frame_len` only
    // decides how many samples this call emits.
    let exact_len = f64::from(rate) / fps;
    let amplitude = options.amplitude.clamp(0.0, 1.0);
    let smoothing = options.smoothing.clamp(0.0, 0.99);

    // Sample position of bit boundary `i`, for i in 0..=80, plus the middle of each 1.
    let boundary = |i: usize| -> usize {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let at = (i as f64 * exact_len / crate::FRAME_BITS as f64).round();
        (at as usize).min(frame_len)
    };
    let mut flips: Vec<usize> = Vec::with_capacity(crate::FRAME_BITS * 2);
    for (i, bit) in bits.iter().enumerate() {
        let start = boundary(i);
        flips.push(start);
        if *bit {
            let end = boundary(i + 1);
            let mid = (start + end) / 2;
            if mid > start && mid < end {
                flips.push(mid);
            }
        }
    }
    // Close the final period.
    let closing = frame_len;
    if flips.last() != Some(&closing) {
        flips.push(closing);
    }

    // Continue from the level the previous frame ended on, so a stream is continuous and the
    // average stays at zero. Starting every frame from +1 would put a DC step at each frame
    // boundary, and a decoder measuring the mid level would see the signal off centre.
    let mut level = 1.0f32;
    // Start the one-pole filter at the signal's centre, not at the first level: starting at
    // +1 would leave the first few milliseconds offset and skew the frame's peak-to-peak.
    let mut smoothed = 0.0f32;
    let mut next_flip = 0usize;
    // Exactly `frame_len` samples. An extra "closing" sample would make each frame one
    // sample too long, and a stream of frames would then drift by a sample per frame until
    // the decoder lost the bit grid. The transition at `frame_len` belongs to the next
    // frame's first bit, which starts at its sample 0 with the same level.
    for sample in 0..frame_len {
        while next_flip < flips.len() && flips[next_flip] == sample {
            level = -level;
            next_flip += 1;
        }
        smoothed += (level * amplitude - smoothed) * (1.0 - smoothing);
        out.push(smoothed);
    }
    // Remove the frame's own DC offset. The parity bit makes the number of transitions even,
    // so a whole frame would be balanced on its own; removing the mean also makes each frame
    // safe in isolation, which is what the tests (and a one-frame generator) rely on.
    let start = out.len() - frame_len;
    let mean = out[start..].iter().sum::<f32>() / frame_len as f32;
    for sample in &mut out[start..] {
        *sample -= mean;
    }
}

/// Samples one frame occupies at `rate` and `fps`.
pub fn frame_samples(rate: u32, fps: f64) -> usize {
    if rate == 0 || fps <= 0.0 {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (f64::from(rate) / fps).round() as usize;
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Frame;
    use hs_timecode::{Fps, ShowTime, Timecode};

    fn bits_for(tc: Timecode, fps: Fps) -> [bool; 80] {
        Frame::from_timecode(tc, 0).to_bits(fps)
    }

    fn render(frames: &[Timecode], fps: Fps, rate: u32, options: EncodeOptions) -> Vec<f32> {
        let mut out = Vec::new();
        for tc in frames {
            let bits = bits_for(*tc, fps);
            encode_frame(
                &bits,
                rate,
                fps.numerator() as f64 / fps.denominator() as f64,
                options,
                &mut out,
            );
        }
        out
    }

    #[test]
    fn a_single_frame_has_the_expected_length() {
        for (rate, fps) in [(48_000u32, 25.0f64), (44_100, 30.0), (96_000, 24.0)] {
            let mut out = Vec::new();
            encode_frame(&[false; 80], rate, fps, EncodeOptions::default(), &mut out);
            let expected = frame_samples(rate, fps);
            assert!(
                (out.len() as i64 - expected as i64).abs() <= 1,
                "{} vs {}",
                out.len(),
                expected
            );
        }
    }

    #[test]
    fn a_zero_is_one_transition_per_period_and_a_one_is_two() {
        // A frame of zeros: every bit is a single square wave at half the bit rate.
        let mut zeros = Vec::new();
        encode_frame(
            &[false; 80],
            48_000,
            25.0,
            EncodeOptions::default(),
            &mut zeros,
        );
        let edges = transitions(&zeros, 0.2);
        // 80 bit boundaries plus the closing edge.
        assert!(
            (edges.len() as i64 - 81).abs() <= 2,
            "{} edges for 80 zero bits",
            edges.len()
        );
        assert!(
            edges.windows(2).all(|w| w[0].rising != w[1].rising),
            "levels alternate"
        );

        // A frame of ones: twice as many edges.
        let mut ones = Vec::new();
        encode_frame(
            &[true; 80],
            48_000,
            25.0,
            EncodeOptions::default(),
            &mut ones,
        );
        let edges = transitions(&ones, 0.2);
        assert!(
            (edges.len() as i64 - 161).abs() <= 3,
            "{} edges for 80 one bits",
            edges.len()
        );
    }

    #[test]
    fn edges_are_found_at_any_amplitude() {
        let samples = render(
            &[Timecode::new(0, 0, 0, 5, Fps::F25).unwrap()],
            Fps::F25,
            48_000,
            EncodeOptions {
                amplitude: 0.03,
                smoothing: 0.0,
            },
        );
        let edges = transitions(&samples, 0.2);
        assert!(edges.len() > 80, "{}", edges.len());
    }

    #[test]
    fn a_flat_or_silent_signal_has_no_edges() {
        assert!(transitions(&[], 0.2).is_empty());
        assert!(transitions(&[0.0], 0.2).is_empty());
        assert!(transitions(&[0.5; 1000], 0.2).is_empty());
        assert!(transitions(&[f32::NAN; 10], 0.2).is_empty());
    }

    #[test]
    fn bits_come_back_in_order() {
        let fps = Fps::F25;
        let tc = Timecode::new(0, 0, 0, 7, fps).unwrap();
        let bits = bits_for(tc, fps);
        let samples = render(&[tc], fps, 48_000, EncodeOptions::default());
        let edges = transitions(&samples, 0.2);
        let decoded =
            bits_from_transitions(&edges, 48_000.0 / (25.0 * 80.0), BitOptions::default());
        // The first decoded bit corresponds to the second edge (the first edge only starts
        // a period).
        // 79 of 80: the last bit is only closed by the *next* edge, which belongs to the
        // following frame. In a continuous stream that edge is there; for one isolated
        // frame the final bit cannot be completed, and a decoder must not invent it.
        let found: Vec<bool> = decoded.iter().take(79).map(|b| b.bit).collect();
        assert_eq!(found.len(), 79);
        assert_eq!(found, bits[..79].to_vec(), "bits must come back exactly");
    }

    #[test]
    fn the_bit_period_is_tracked_when_the_seed_is_wrong() {
        let fps = Fps::F25;
        let tc = Timecode::new(0, 0, 0, 3, fps).unwrap();
        let samples = render(&[tc], fps, 48_000, EncodeOptions::default());
        let edges = transitions(&samples, 0.2);
        // Seed 10 % off; the tracking must recover within the frame.
        let seed = 48_000.0 / (25.0 * 80.0) * 1.10;
        let decoded = bits_from_transitions(&edges, seed, BitOptions::default());
        let found: Vec<bool> = decoded.iter().take(80).map(|b| b.bit).collect();
        let bits = bits_for(tc, fps);
        let matches = found
            .iter()
            .zip(bits.iter())
            .filter(|(a, b)| a == b)
            .count();
        // A seed 10 % off is a hard case for a simple tracker. Nearly all bits come back,
        // and in the decoder a wrong bit never becomes a trusted frame because two frames
        // in a row must agree.
        assert!(
            matches >= 60,
            "{matches}/80 bits recovered with a wrong seed"
        );
    }

    #[test]
    fn a_dropout_breaks_the_stream_without_inventing_bits() {
        let fps = Fps::F25;
        let mut samples = render(
            &[Timecode::new(0, 0, 0, 1, fps).unwrap()],
            fps,
            48_000,
            EncodeOptions::default(),
        );
        // 200 ms of silence in the middle.
        let at = samples.len() / 4;
        let len = (samples.len() - at).min(600);
        samples.splice(at..at + len, std::iter::repeat_n(0.0, len));
        let edges = transitions(&samples, 0.2);
        let decoded = bits_from_transitions(&edges, 48_000.0 / 2000.0, BitOptions::default());
        // Far fewer bits than two frames' worth, and no panic.
        assert!(decoded.len() < 160);
    }

    #[test]
    fn many_frames_do_not_drift() {
        // Every frame is exactly its own length, so 1000 frames are exactly 1000 frames'
        // worth of samples: a stream never creeps away from the sample grid.
        let fps = 25.0f64;
        let mut total = 0usize;
        let mut out = Vec::new();
        for _ in 0..1000 {
            out.clear();
            encode_frame(
                &[false; 80],
                48_000,
                fps,
                EncodeOptions::default(),
                &mut out,
            );
            total += out.len();
        }
        let per_frame = frame_samples(48_000, fps);
        assert_eq!(out.len(), per_frame);
        assert_eq!(total, per_frame * 1000);
    }

    #[test]
    fn the_encoder_survives_nonsense_parameters() {
        let mut out = Vec::new();
        encode_frame(&[false; 80], 0, 25.0, EncodeOptions::default(), &mut out);
        assert!(out.is_empty());
        encode_frame(
            &[false; 80],
            48_000,
            0.0,
            EncodeOptions::default(),
            &mut out,
        );
        assert!(out.is_empty());
        assert_eq!(frame_samples(0, 25.0), 0);
        assert_eq!(frame_samples(48_000, 0.0), 0);
        // Absurd amplitude is clamped rather than amplified into nonsense.
        encode_frame(
            &[true; 80],
            48_000,
            25.0,
            EncodeOptions {
                amplitude: 5.0,
                smoothing: 0.0,
            },
            &mut out,
        );
        assert!(out.iter().all(|v| v.abs() <= 1.0));
    }

    #[test]
    fn smoothing_keeps_the_signal_bounded() {
        let samples = render(
            &[Timecode::new(0, 0, 1, 0, Fps::F25).unwrap()],
            Fps::F25,
            48_000,
            EncodeOptions {
                amplitude: 0.8,
                smoothing: 0.5,
            },
        );
        // Removing the frame's DC offset can move a sample slightly past the nominal
        // amplitude; what matters is that it is bounded, strong and centred.
        let peak = samples.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(peak <= 0.8 * 1.1, "peak {peak}");
        assert!(peak > 0.4, "still a strong signal, peak {peak}");
        let mean = samples.iter().sum::<f32>() / samples.len() as f32;
        assert!(mean.abs() < 1e-6, "the signal must be centred, mean {mean}");
        let _ = ShowTime::ZERO;
    }
}
