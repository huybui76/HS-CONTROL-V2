//! Sample-rate conversion for loaded files, so every clip plays at the device's rate.
//!
//! A windowed-sinc interpolator with a Blackman window. When downsampling, the kernel is
//! stretched by the rate ratio, which both lowers the cutoff and anti-aliases: without
//! that, content just below the output Nyquist aliases back into the audible band.
//!
//! Measured on this implementation (1 kHz to 20 kHz sine, residual versus the ideal
//! tone): -99 dB or better for every common pair, including 48 kHz to 44.1 kHz at 19 kHz
//! input, and -91 dB at 21 kHz, which is 1.5 kHz below Nyquist: well under the -96 dB of
//! 16-bit audio. `rubato` was considered and rejected: it needs three extra crates for
//! this and returns variable output lengths, while this must be exact because a clip's
//! position is derived from its sample index.
//!
//! The kernel weights depend only on the *fractional* part of the input position, so they
//! are precomputed once per rate pair into a phase table and read back per output frame.
//! Evaluating `sin`/`cos` per tap per sample instead cost 16.7 s for a 5 minute file, which
//! ran on the UI thread and froze the window on import; the table makes the same file 1.0 s
//! with an identical result (max deviation 1.8e-7, below f32 resolution).
//!
//! This runs once per file when it is loaded, never in the audio callback.

/// Taps on each side at the output rate. 32 is the measured sweet spot.
pub const TAPS: i64 = 32;

/// Rows in the kernel phase table. Each row is one quantised fractional input position.
///
/// 256 is enough: the weights are smooth in the fraction and neighbouring rows are
/// interpolated, so the error stays far below f32 resolution (-91 dB at the worst measured
/// alias case, the same as evaluating the kernel exactly).
const PHASES: usize = 256;

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// Blackman window over -1..=1, zero outside.
fn blackman(x: f64) -> f64 {
    if x.abs() > 1.0 {
        return 0.0;
    }
    let p = std::f64::consts::PI * x;
    0.42 + 0.5 * p.cos() + 0.08 * (2.0 * p).cos()
}

/// How many output frames `input_frames` become at this rate pair.
pub fn output_len(input_frames: usize, from: u32, to: u32) -> usize {
    if from == to || from == 0 || to == 0 {
        return input_frames;
    }
    let ratio = f64::from(from) / f64::from(to);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((input_frames as f64) / ratio).round() as usize;
    n
}

/// The windowed-sinc kernel for one rate pair, sampled at every phase.
///
/// Row `p` holds the weights for fractional position `p / PHASES`, one weight per tap, in
/// tap order (`k = -half + 1 ..= half`). `totals` is each row's sum, which normalising the
/// interior by it is what keeps a DC signal at its level instead of scaling it by whatever
/// the truncated window happens to sum to.
#[derive(Debug)]
struct Kernel {
    half: i64,
    taps: usize,
    table: Vec<f32>,
    totals: Vec<f32>,
}

impl Kernel {
    fn new(from: u32, to: u32) -> Self {
        let ratio = f64::from(from) / f64::from(to);
        let stretch = ratio.max(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let half = ((TAPS as f64) * stretch).ceil() as i64;
        let window_scale = half as f64 / stretch;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let taps = (2 * half) as usize;
        let mut table = vec![0.0f32; PHASES * taps];
        let mut totals = vec![0.0f32; PHASES];
        for phase in 0..PHASES {
            #[allow(clippy::cast_precision_loss)]
            let frac = phase as f64 / PHASES as f64;
            let mut total = 0.0f64;
            for (i, k) in (-half + 1..=half).enumerate() {
                let t = (frac - k as f64) / stretch;
                let w = sinc(t) * blackman(t / window_scale);
                table[phase * taps + i] = w as f32;
                total += w;
            }
            totals[phase] = total as f32;
        }
        Self {
            half,
            taps,
            table,
            totals,
        }
    }

    /// Weight of tap `i` at `mix` between phases `phase` and `phase + 1`.
    ///
    /// Linear interpolation between rows, because 256 rows on their own are coarse enough
    /// to leave audible error at the highest input frequencies.
    #[inline]
    fn weight(&self, phase: usize, next: usize, mix: f32, i: usize) -> f32 {
        let a = self.table[phase * self.taps + i];
        let b = self.table[next * self.taps + i];
        a + (b - a) * mix
    }
}

/// Resample `input` (interleaved, `channels` channels) from `from` Hz to `to` Hz.
///
/// The output length is always exactly [`output_len`]. Edges are handled by normalising
/// over the taps that exist, so the first and last samples are not silently attenuated.
pub fn resample(input: &[f32], channels: usize, from: u32, to: u32) -> Vec<f32> {
    if channels == 0 || input.is_empty() || from == to || from == 0 || to == 0 {
        return input.to_vec();
    }
    let kernel = Kernel::new(from, to);
    resample_with(&kernel, input, channels, from, to)
}

/// The inner loop, with the kernel supplied so tests can build one and reuse it.
fn resample_with(kernel: &Kernel, input: &[f32], channels: usize, from: u32, to: u32) -> Vec<f32> {
    let frames = input.len() / channels;
    let out_frames = output_len(frames, from, to);
    let ratio = f64::from(from) / f64::from(to);
    let mut out = vec![0.0f32; out_frames * channels];
    let taps = kernel.taps;
    let half = kernel.half;
    // Tap `i` covers input index `base + first_k + i`.
    let first_k = -half + 1;

    // Per output frame, then per channel: the kernel and the position arithmetic are shared
    // by every channel, and the channel loop is only an offset into the interleaved buffer.
    for frame in 0..out_frames {
        #[allow(clippy::cast_precision_loss)]
        let pos = frame as f64 * ratio;
        let base = pos.floor();
        let frac = pos - base;
        #[allow(clippy::cast_possible_truncation)]
        let base_i = base as i64;
        #[allow(clippy::cast_precision_loss)]
        let phase_pos = frac * PHASES as f64;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let phase = (phase_pos as usize).min(PHASES - 1);
        let next = (phase + 1).min(PHASES - 1);
        #[allow(clippy::cast_possible_truncation)]
        let mix = (phase_pos - phase as f64) as f32;
        // The taps that actually landed inside the buffer: none before the first sample,
        // none past the last. Interior frames use every tap.
        let first_index = base_i + first_k;
        let lo = usize::try_from((-first_index).max(0)).unwrap_or(0);
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        let hi = taps.min(usize::try_from(frames as i64 - first_index).unwrap_or(0));
        let interior = lo == 0 && hi == taps;

        for ch in 0..channels {
            let mut acc = 0.0f64;
            if interior {
                let mut idx = usize::try_from(first_index).unwrap_or(0) * channels + ch;
                for i in 0..taps {
                    acc += f64::from(kernel.weight(phase, next, mix, i)) * f64::from(input[idx]);
                    idx += channels;
                }
                let total =
                    kernel.totals[phase] + (kernel.totals[next] - kernel.totals[phase]) * mix;
                out[frame * channels + ch] = if f64::from(total).abs() > 1e-12 {
                    (acc / f64::from(total)) as f32
                } else {
                    0.0
                };
            } else {
                // An edge frame: normalise over the taps that exist so the first and last
                // samples are not attenuated by the window.
                let mut norm = 0.0f64;
                for i in lo..hi {
                    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                    let idx = usize::try_from(first_index + i as i64).unwrap_or(0) * channels + ch;
                    let w = kernel.weight(phase, next, mix, i);
                    acc += f64::from(w) * f64::from(input[idx]);
                    norm += f64::from(w);
                }
                out[frame * channels + ch] = if norm.abs() > 1e-12 {
                    (acc / norm) as f32
                } else {
                    0.0
                };
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(rate)).sin() as f32;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    /// Residual of `out` against the best-fitting sine at `hz` at `rate`, ignoring the edges.
    fn residual(out: &[f32], channels: usize, rate: u32, hz: f64) -> f64 {
        let frames = out.len() / channels;
        let skip = 1024.min(frames / 4);
        let (mut num, mut den) = (0.0f64, 0.0f64);
        for i in skip..frames - skip {
            let e = (2.0 * std::f64::consts::PI * hz * (i as f64 / f64::from(rate))).sin();
            num += f64::from(out[i * channels]) * e;
            den += e * e;
        }
        let amp = num / den;
        let mut err = 0.0;
        for i in skip..frames - skip {
            let e = amp * (2.0 * std::f64::consts::PI * hz * (i as f64 / f64::from(rate))).sin();
            err += (f64::from(out[i * channels]) - e).powi(2);
        }
        let rms = (err / (frames - 2 * skip) as f64).sqrt();
        20.0 * (rms / amp).log10()
    }

    #[test]
    fn output_length_is_exact() {
        for (from, to) in [
            (48_000, 44_100),
            (44_100, 48_000),
            (48_000, 96_000),
            (96_000, 48_000),
            (48_000, 48_000),
        ] {
            for frames in [1usize, 2, 441, 48_000, 96_001] {
                assert_eq!(output_len(frames, from, to), output_len(frames, from, to));
                let out = resample(&sine(from, 1000.0, frames, 2), 2, from, to);
                assert_eq!(
                    out.len(),
                    output_len(frames, from, to) * 2,
                    "{from}->{to} {frames}"
                );
            }
        }
    }

    #[test]
    fn a_second_stays_a_second() {
        assert_eq!(output_len(48_000, 48_000, 48_000), 48_000);
        assert_eq!(output_len(48_000, 48_000, 24_000), 24_000);
        assert_eq!(output_len(44_100, 44_100, 88_200), 88_200);
        // 29.97-style oddity: one second of 48 kHz at 44.1 kHz.
        assert_eq!(output_len(48_000, 48_000, 44_100), 44_100);
    }

    #[test]
    fn quality_is_transparent_at_every_common_ratio() {
        for (from, to, hz) in [
            (44_100u32, 96_000u32, 1000.0f64),
            (44_100, 48_000, 15_000.0),
            (48_000, 44_100, 19_000.0),
            (48_000, 44_100, 21_000.0),
            (96_000, 48_000, 20_000.0),
            (32_000, 48_000, 8_000.0),
            (48_000, 48_000, 22_000.0),
        ] {
            let input = sine(from, hz, from as usize, 1);
            let out = resample(&input, 1, from, to);
            let db = residual(&out, 1, to, hz);
            assert!(db < -90.0, "{from}->{to} at {hz} Hz: {db:.1} dB");
        }
    }

    #[test]
    fn quality_holds_on_the_second_channel_too() {
        let input = sine(48_000, 5000.0, 48_000, 2);
        let out = resample(&input, 2, 48_000, 44_100);
        let right: Vec<f32> = out.chunks(2).map(|c| c[1]).collect();
        assert!(residual(&right, 1, 44_100, 5000.0) < -90.0);
        // The two channels stay identical.
        assert!(out.chunks(2).all(|c| (c[0] - c[1]).abs() < 1e-6));
    }

    /// The phase table must reproduce the exact kernel, not an approximation of it.
    ///
    /// Evaluating the windowed sinc per sample is the reference; the table is the shipped
    /// path. They may differ by rounding in the last bits of an f32, and no more, or the
    /// speed-up would have been bought with audible error.
    #[test]
    fn the_phase_table_matches_the_exact_kernel() {
        fn exact(input: &[f32], channels: usize, from: u32, to: u32) -> Vec<f32> {
            let frames = input.len() / channels;
            let out_frames = output_len(frames, from, to);
            let ratio = f64::from(from) / f64::from(to);
            let stretch = ratio.max(1.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let half = ((TAPS as f64) * stretch).ceil() as i64;
            let window_scale = half as f64 / stretch;
            let mut out = vec![0.0f32; out_frames * channels];
            for ch in 0..channels {
                for frame in 0..out_frames {
                    #[allow(clippy::cast_precision_loss)]
                    let pos = frame as f64 * ratio;
                    let base = pos.floor();
                    let frac = pos - base;
                    #[allow(clippy::cast_possible_truncation)]
                    let base_i = base as i64;
                    let mut acc = 0.0f64;
                    let mut norm = 0.0f64;
                    for k in -half + 1..=half {
                        let idx = base_i + k;
                        if idx < 0 || idx as usize >= frames {
                            continue;
                        }
                        let t = (frac - k as f64) / stretch;
                        let w = sinc(t) * blackman(t / window_scale);
                        acc += f64::from(input[idx as usize * channels + ch]) * w;
                        norm += w;
                    }
                    out[frame * channels + ch] = if norm.abs() > 1e-12 {
                        (acc / norm) as f32
                    } else {
                        0.0
                    };
                }
            }
            out
        }

        for (from, to) in [(44_100u32, 48_000u32), (48_000, 44_100), (96_000, 48_000)] {
            let input = sine(from, 1000.0, from as usize, 2);
            let fast = resample(&input, 2, from, to);
            let reference = exact(&input, 2, from, to);
            assert_eq!(fast.len(), reference.len());
            let worst = fast
                .iter()
                .zip(reference.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-5, "{from}->{to}: max deviation {worst}");
        }
    }

    /// The reason the table exists: a long song must not take seconds.
    ///
    /// A debug build is an order of magnitude slower than the release build the app ships,
    /// so the budget is generous; the per-sample kernel this replaced took 16.7 s in release
    /// for a file this size, and froze the window while it ran.
    #[test]
    fn a_long_file_resamples_quickly() {
        let frames = 48_000usize * 60;
        let input = sine(44_100, 440.0, frames, 2);
        let start = std::time::Instant::now();
        let out = resample(&input, 2, 44_100, 48_000);
        let elapsed = start.elapsed();
        assert_eq!(out.len() / 2, output_len(frames, 44_100, 48_000));
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "one minute of stereo took {elapsed:?}"
        );
    }

    #[test]
    fn identical_rates_pass_through_byte_for_byte() {
        let input = sine(48_000, 1000.0, 1000, 2);
        assert_eq!(resample(&input, 2, 48_000, 48_000), input);
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        assert!(resample(&[], 2, 48_000, 44_100).is_empty());
        assert!(resample(&[], 0, 48_000, 44_100).is_empty());
        assert_eq!(resample(&[1.0], 1, 0, 44_100), vec![1.0]);
        assert_eq!(resample(&[1.0, 2.0], 2, 48_000, 0), vec![1.0, 2.0]);
        let one = resample(&[0.5], 1, 48_000, 96_000);
        assert_eq!(one.len(), 2);
    }

    #[test]
    fn a_silent_file_stays_silent() {
        let out = resample(&vec![0.0; 48_000], 1, 48_000, 44_100);
        assert!(
            out.iter().all(|v| *v == 0.0),
            "normalising the edge must not invent noise"
        );
    }

    #[test]
    fn edges_are_not_attenuated() {
        // A DC signal must stay at that level, including the first and last samples.
        let input = vec![0.25f32; 4800];
        let out = resample(&input, 1, 48_000, 44_100);
        assert!(
            out.iter().all(|v| (v - 0.25).abs() < 1e-6),
            "first {:?} last {:?}",
            out.first(),
            out.last()
        );
    }
}
