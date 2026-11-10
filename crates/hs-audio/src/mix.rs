//! Mixing clips into the device buffer.
//!
//! Everything here is integer frame arithmetic on one timeline: the show's frame domain at
//! the device's sample rate. Files are resampled to that rate when they are loaded, so a
//! clip is a 1:1 copy and a cue lands on the very same sample on every run.
//!
//! Show nanoseconds map to frames with a single rounding at the boundary, `frame_of`, so a
//! seek is exact to half a frame (about 10 us at 48 kHz) rather than accumulating error.
//! This module does no I/O and is tested by rendering into buffers.

use std::sync::Arc;

use hs_timecode::ShowTime;

use crate::decode::DecodedAudio;

pub const NANOS_PER_SEC: i128 = 1_000_000_000;

/// Frame index of a show time at `rate`. Rounds to nearest; saturates at the i64 limits.
pub fn frame_of(time: ShowTime, rate: u32) -> i64 {
    if rate == 0 {
        return 0;
    }
    let nanos = i128::from(time.as_nanos());
    let scale = i128::from(rate);
    // Round half away from zero, then divide.
    let num = nanos * scale;
    let half = NANOS_PER_SEC / 2;
    let rounded = if num >= 0 {
        (num + half) / NANOS_PER_SEC
    } else {
        (num - half) / NANOS_PER_SEC
    };
    i64::try_from(rounded).unwrap_or(if rounded < 0 { i64::MIN } else { i64::MAX })
}

/// Show time of a frame index. Exact for the inverse of [`frame_of`] except for the
/// rounding that `frame_of` already applied.
pub fn time_of(frame: i64, rate: u32) -> ShowTime {
    if rate == 0 {
        return ShowTime::ZERO;
    }
    let nanos = i128::from(frame) * NANOS_PER_SEC / i128::from(rate);
    ShowTime::from_nanos(i64::try_from(nanos).unwrap_or(if nanos < 0 {
        i64::MIN
    } else {
        i64::MAX
    }))
}

/// Linear gain of a level in dB. Below -120 dB is silence, and a non-finite level
/// (from a damaged project file) is silence rather than a NaN in the mix.
pub fn gain_of(db: f32) -> f32 {
    if !db.is_finite() || db <= -120.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// One clip, ready to mix: positions in show frames, source in its own frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Kept alive for the length of the plan.
    pub audio: Arc<DecodedAudio>,
    /// First frame of the clip on the show timeline.
    pub start: i64,
    /// First source frame played.
    pub src_start: usize,
    /// How many frames play.
    pub len: usize,
    pub gain: f32,
    pub fade_in: usize,
    pub fade_out: usize,
    pub muted: bool,
}

/// How a clip should be built. A struct because eight positional arguments is a
/// standing invitation to swap two of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipSpec {
    pub start: ShowTime,
    /// Where in the file playback begins.
    pub trim_in: ShowTime,
    /// Where it stops. `None` plays to the end of the file.
    pub trim_out: Option<ShowTime>,
    pub gain_db: f32,
    pub fade_in: ShowTime,
    pub fade_out: ShowTime,
    pub muted: bool,
}

impl Default for ClipSpec {
    fn default() -> Self {
        Self {
            start: ShowTime::ZERO,
            trim_in: ShowTime::ZERO,
            trim_out: None,
            gain_db: 0.0,
            fade_in: ShowTime::ZERO,
            fade_out: ShowTime::ZERO,
            muted: false,
        }
    }
}

impl Clip {
    /// Build from a spec. Returns `None` when the clip would play nothing (empty trim,
    /// outside the file, wrong rate, or no channels).
    pub fn build(audio: Arc<DecodedAudio>, rate: u32, spec: &ClipSpec) -> Option<Self> {
        if audio.channels == 0 || audio.rate != rate {
            return None;
        }
        let available = audio.frames();
        let src_start = usize::try_from(frame_of(spec.trim_in, rate).max(0))
            .ok()?
            .min(available);
        let end = spec.trim_out.map_or(available, |t| {
            usize::try_from(frame_of(t, rate).max(0))
                .unwrap_or(usize::MAX)
                .min(available)
        });
        let len = end.saturating_sub(src_start);
        if len == 0 {
            return None;
        }
        let to_frames =
            |t: ShowTime| usize::try_from(frame_of(t, rate).max(0)).unwrap_or(usize::MAX);
        Some(Self {
            audio,
            start: frame_of(spec.start, rate),
            src_start,
            len,
            gain: gain_of(spec.gain_db),
            fade_in: to_frames(spec.fade_in).min(len),
            fade_out: to_frames(spec.fade_out).min(len),
            muted: spec.muted,
        })
    }

    /// Last frame (exclusive) on the show timeline.
    pub fn end(&self) -> i64 {
        self.start
            .saturating_add(i64::try_from(self.len).unwrap_or(i64::MAX))
    }

    /// Gain at `offset` frames into the clip, fades included.
    fn gain_at(&self, offset: usize) -> f32 {
        let mut g = self.gain;
        if self.fade_in > 0 && offset < self.fade_in {
            #[allow(clippy::cast_precision_loss)]
            {
                g *= (offset + 1) as f32 / (self.fade_in + 1) as f32;
            }
        }
        let from_end = self.len.saturating_sub(offset + 1);
        if self.fade_out > 0 && from_end < self.fade_out {
            #[allow(clippy::cast_precision_loss)]
            {
                g *= (from_end + 1) as f32 / (self.fade_out + 1) as f32;
            }
        }
        g
    }
}

/// What the audio thread plays. Replaced as a whole when the show seeks or changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub rate: u32,
    pub channels: usize,
    /// Sorted by `start`.
    pub clips: Vec<Clip>,
}

impl Plan {
    pub fn new(rate: u32, channels: usize, mut clips: Vec<Clip>) -> Self {
        clips.sort_by_key(|c| c.start);
        Self {
            rate,
            channels,
            clips,
        }
    }

    pub fn silent(rate: u32, channels: usize) -> Self {
        Self {
            rate,
            channels,
            clips: Vec::new(),
        }
    }

    /// Last frame that can produce sound, or 0.
    pub fn end_frame(&self) -> i64 {
        self.clips.iter().map(Clip::end).max().unwrap_or(0)
    }

    /// Silence the whole plan, e.g. on stop, keeping the buffers alive.
    pub fn muted(mut self) -> Self {
        for c in &mut self.clips {
            c.muted = true;
        }
        self
    }
}

/// Fill `out` (interleaved, `plan.channels` per frame) with the mix starting at show
/// frame `first`. Additive over every clip that overlaps; then clamped to [-1, 1].
///
/// Returns how many samples were clipped, so the UI can warn about a hot mix.
pub fn mix(plan: &Plan, first: i64, out: &mut [f32]) -> usize {
    for slot in out.iter_mut() {
        *slot = 0.0;
    }
    let channels = plan.channels;
    if channels == 0 || out.is_empty() {
        return 0;
    }
    let frames = out.len() / channels;
    let block_end = first.saturating_add(i64::try_from(frames).unwrap_or(i64::MAX));

    for clip in &plan.clips {
        if clip.muted || clip.start >= block_end || clip.end() <= first {
            continue;
        }
        // Frames of this block that fall inside the clip.
        let lo = (clip.start - first).max(0);
        let hi = (clip.end() - first).min(i64::try_from(frames).unwrap_or(i64::MAX));
        if lo >= hi {
            continue;
        }
        let lo = usize::try_from(lo).unwrap_or(0);
        let hi = usize::try_from(hi).unwrap_or(frames);
        let into_clip =
            usize::try_from((first + i64::try_from(lo).unwrap_or(0)) - clip.start).unwrap_or(0);
        let src = &clip.audio.samples;
        let src_channels = clip.audio.channels;
        for out_frame in lo..hi {
            let offset = into_clip + (out_frame - lo);
            let src_frame = clip.src_start + offset;
            let src_base = src_frame * src_channels;
            if src_base + src_channels > src.len() {
                break;
            }
            let g = clip.gain_at(offset);
            let dst_base = out_frame * channels;
            if src_channels == channels {
                for ch in 0..channels {
                    out[dst_base + ch] += src[src_base + ch] * g;
                }
            } else if src_channels == 1 {
                // Mono file on a multi-channel device: the same sample to every channel.
                let v = src[src_base] * g;
                for ch in 0..channels {
                    out[dst_base + ch] += v;
                }
            } else {
                // More source channels than the device: fold the extras into the last
                // device channel rather than dropping them silently.
                for ch in 0..channels {
                    let take = if ch + 1 == channels {
                        src_channels - ch
                    } else {
                        1
                    };
                    let mut v = 0.0;
                    for k in 0..take {
                        v += src[src_base + ch + k];
                    }
                    out[dst_base + ch] += v * g;
                }
            }
        }
    }

    let mut clipped = 0;
    for slot in out.iter_mut() {
        // Infinity must not become full-scale DC: check for it before clamping.
        if !slot.is_finite() {
            *slot = 0.0;
        } else if *slot > 1.0 {
            *slot = 1.0;
            clipped += 1;
        } else if *slot < -1.0 {
            *slot = -1.0;
            clipped += 1;
        }
    }
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(rate: u32, channels: usize, frames: usize, value: f32) -> Arc<DecodedAudio> {
        Arc::new(DecodedAudio {
            rate,
            channels,
            samples: vec![value; frames * channels],
        })
    }

    fn ms(v: i64) -> ShowTime {
        ShowTime::from_millis(v)
    }

    /// A clip that starts at `start_ms` and plays `len_ms` of the file from its beginning.
    /// `trim_out` is a position in the file, so the length has to become an end.
    fn clip(audio: Arc<DecodedAudio>, start_ms: i64, len_ms: i64) -> Clip {
        let rate = audio.rate;
        let spec = ClipSpec {
            start: ms(start_ms),
            trim_out: Some(ms(len_ms)),
            ..ClipSpec::default()
        };
        Clip::build(audio, rate, &spec).unwrap()
    }

    #[test]
    fn frame_and_time_round_trip_within_half_a_frame() {
        for rate in [44_100u32, 48_000, 96_000] {
            for frame in [0i64, 1, 1000, 48_000, -5, 1_000_000] {
                let t = time_of(frame, rate);
                let back = frame_of(t, rate);
                assert_eq!(back, frame, "{rate} {frame}");
            }
            // Just under half a frame rounds down to frame 0.
            let period = 1_000_000_000 / i64::from(rate);
            let under = ShowTime::from_nanos(period / 2 - 1);
            assert_eq!(frame_of(under, rate), 0, "{rate}: {under:?}");
        }
        // i64::MAX nanoseconds is about 292 years: 4.4e14 frames at 48 kHz, which fits.
        assert_eq!(frame_of(ShowTime::MAX, 48_000), 442_721_857_769_029);
        assert_eq!(frame_of(ShowTime::MIN, 48_000), -442_721_857_769_029);
        assert_eq!(frame_of(ms(1000), 0), 0);
        assert_eq!(time_of(1, 0), ShowTime::ZERO);
    }

    #[test]
    fn gain_from_db() {
        assert!((gain_of(0.0) - 1.0).abs() < 1e-6);
        assert!((gain_of(-6.0206) - 0.5).abs() < 1e-3);
        assert!((gain_of(6.0206) - 2.0).abs() < 1e-3);
        assert_eq!(gain_of(-200.0), 0.0);
        assert_eq!(gain_of(f32::INFINITY), 0.0);
        assert_eq!(gain_of(f32::NAN), 0.0);
    }

    #[test]
    fn one_clip_plays_exactly_where_it_belongs() {
        let a = audio(48_000, 1, 4800, 0.5);
        let plan = Plan::new(48_000, 1, vec![clip(a, 100, 100)]); // 100..200 ms
        let mut out = vec![0.0; 48_000]; // one second
        let clipped = mix(&plan, 0, &mut out);
        assert_eq!(clipped, 0);
        // 100 ms = frame 4800, 200 ms = frame 9600.
        assert!(out[..4800].iter().all(|v| *v == 0.0));
        assert!(out[4800..9600].iter().all(|v| (*v - 0.5).abs() < 1e-6));
        assert!(out[9600..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_block_that_starts_mid_clip_is_phase_correct() {
        // Values stay inside [-1, 1] and are identifiable per frame.
        let samples: Vec<f32> = (0..48_000).map(|i| (i % 1000) as f32 / 1000.0).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples,
        });
        let plan = Plan::new(48_000, 1, vec![clip(a, 0, 1000)]);
        // The block starts 50 ms in: the first output sample is source frame 2400.
        let mut out = vec![0.0; 100];
        mix(&plan, 2400, &mut out);
        assert!((out[0] - 0.4).abs() < 1e-6, "{}", out[0]);
        assert!((out[99] - 0.499).abs() < 1e-6, "{}", out[99]);
    }

    #[test]
    fn two_clips_add_up_and_clipping_is_counted() {
        let a = audio(48_000, 1, 1000, 0.6);
        let b = audio(48_000, 1, 1000, 0.6);
        let plan = Plan::new(48_000, 1, vec![clip(a, 0, 10), clip(b, 0, 10)]);
        let mut out = vec![0.0; 480];
        let clipped = mix(&plan, 0, &mut out);
        assert!(out.iter().all(|v| *v == 1.0));
        assert_eq!(clipped, 480);
        // Each alone would not clip.
        let plan = Plan::new(48_000, 1, vec![clip(audio(48_000, 1, 1000, 0.6), 0, 10)]);
        assert_eq!(mix(&plan, 0, &mut vec![0.0; 480]), 0);
    }

    #[test]
    fn stereo_channels_stay_separate() {
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 2,
            samples: (0..960)
                .map(|i| if i % 2 == 0 { 0.25 } else { -0.25 })
                .collect(),
        });
        let plan = Plan::new(48_000, 2, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 96];
        mix(&plan, 0, &mut out);
        for frame in out.chunks(2) {
            assert!((frame[0] - 0.25).abs() < 1e-6);
            assert!((frame[1] + 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn a_mono_file_reaches_every_device_channel() {
        // A genuinely mono source on a stereo device: both channels, the same sample.
        let samples: Vec<f32> = (0..1000).map(|i| (i % 100) as f32 / 1000.0).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples: samples.clone(),
        });
        let plan = Plan::new(48_000, 2, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 96];
        mix(&plan, 0, &mut out);
        for (frame, pair) in out.chunks(2).enumerate() {
            assert!(
                (pair[0] - samples[frame]).abs() < 1e-7,
                "left frame {frame}"
            );
            assert!(
                (pair[1] - samples[frame]).abs() < 1e-7,
                "right frame {frame}"
            );
        }
    }

    #[test]
    fn a_stereo_file_keeps_its_channels() {
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 2,
            samples: (0..960)
                .map(|i| if i % 2 == 0 { 0.25 } else { -0.25 })
                .collect(),
        });
        let plan = Plan::new(48_000, 2, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 96];
        mix(&plan, 0, &mut out);
        for frame in out.chunks(2) {
            assert!((frame[0] - 0.25).abs() < 1e-6);
            assert!((frame[1] + 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn more_source_channels_than_the_device_are_folded_not_lost() {
        // Three-channel source on a stereo device: channels 1 and 2 both land on the right.
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 3,
            samples: (0..300).map(|i| [0.1f32, 0.2, 0.3][i % 3]).collect(),
        });
        let plan = Plan::new(48_000, 2, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 20];
        mix(&plan, 0, &mut out);
        assert!((out[0] - 0.1).abs() < 1e-6, "left {}", out[0]);
        assert!((out[1] - 0.5).abs() < 1e-6, "right {}", out[1]);
    }

    #[test]
    fn a_mono_file_on_a_mono_device_is_unchanged() {
        let samples: Vec<f32> = (0..500).map(|i| (i % 100) as f32 / 1000.0).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples: samples.clone(),
        });
        let plan = Plan::new(48_000, 1, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 100];
        mix(&plan, 0, &mut out);
        assert_eq!(out, samples[..100]);
    }

    #[test]
    fn fades_ramp_from_and_to_silence() {
        let a = audio(48_000, 1, 4800, 1.0);
        let c = Clip::build(
            a,
            48_000,
            &ClipSpec {
                trim_out: Some(ms(100)),
                fade_in: ms(10),
                fade_out: ms(10),
                ..ClipSpec::default()
            },
        )
        .unwrap();
        let plan = Plan::new(48_000, 1, vec![c]);
        let mut out = vec![0.0; 4800];
        mix(&plan, 0, &mut out);
        assert!(out[0] < out[240], "fade in rises");
        assert!(out[240] < 1.0 && out[240] > 0.4);
        assert!((out[2400] - 1.0).abs() < 1e-6, "middle is unity");
        assert!(out[4799] < 0.01, "fade out ends near silence");
        assert!(
            out.windows(2).take(480).all(|w| w[1] >= w[0] - 1e-7),
            "fade in is monotonic"
        );
        assert!(
            out.windows(2).skip(4320).all(|w| w[1] <= w[0] + 1e-7),
            "fade out is monotonic"
        );
    }

    #[test]
    fn fades_longer_than_the_clip_are_clamped() {
        let a = audio(48_000, 1, 4800, 1.0);
        let c = Clip::build(
            a,
            48_000,
            &ClipSpec {
                trim_out: Some(ms(10)),
                fade_in: ms(500),
                fade_out: ms(500),
                ..ClipSpec::default()
            },
        )
        .unwrap();
        assert_eq!(c.fade_in, c.len);
        assert_eq!(c.fade_out, c.len);
        let mut out = vec![0.0; 480];
        mix(&Plan::new(48_000, 1, vec![c]), 0, &mut out);
        assert!(out.iter().all(|v| *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn trim_plays_only_the_trimmed_span() {
        // Identifiable values inside [-1, 1].
        let samples: Vec<f32> = (0..4800).map(|i| (i % 900) as f32 / 1000.0).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples,
        });
        // Trim in 20 ms, trim out 40 ms: source frames 960..1920.
        let spec = ClipSpec {
            trim_in: ms(20),
            trim_out: Some(ms(40)),
            ..ClipSpec::default()
        };
        let c = Clip::build(a, 48_000, &spec).unwrap();
        assert_eq!((c.src_start, c.len), (960, 960));
        let mut out = vec![0.0; 1920];
        mix(&Plan::new(48_000, 1, vec![c]), 0, &mut out);
        assert!(
            (out[0] - 0.06).abs() < 1e-6,
            "first frame is source 960: {}",
            out[0]
        );
        assert!(
            (out[959] - 0.119).abs() < 1e-6,
            "last frame is source 1919: {}",
            out[959]
        );
        assert!(out[960..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn trim_out_past_the_end_is_clamped() {
        let a = audio(48_000, 1, 480, 0.5);
        let spec = ClipSpec {
            trim_out: Some(ms(10_000)),
            ..ClipSpec::default()
        };
        assert_eq!(Clip::build(a, 48_000, &spec).unwrap().len, 480);
    }

    #[test]
    fn a_clip_that_plays_nothing_is_not_built() {
        let a = audio(48_000, 1, 480, 0.5);
        let at = |trim_in: i64, trim_out: Option<i64>| ClipSpec {
            trim_in: ms(trim_in),
            trim_out: trim_out.map(ms),
            ..ClipSpec::default()
        };
        // Trim in and out at the same point, or out before in.
        assert!(Clip::build(a.clone(), 48_000, &at(10, Some(10))).is_none());
        assert!(Clip::build(a.clone(), 48_000, &at(20, Some(10))).is_none());
        // Trimming in past the end of the file.
        assert!(Clip::build(a.clone(), 48_000, &at(500, None)).is_none());
        // A file at another rate is never mixed: it would play at the wrong speed.
        assert!(
            Clip::build(a, 44_100, &ClipSpec::default()).is_none(),
            "wrong rate"
        );
        let empty = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 0,
            samples: vec![],
        });
        assert!(Clip::build(empty, 48_000, &ClipSpec::default()).is_none());
    }

    #[test]
    fn muted_clips_and_muted_plans_are_silent() {
        let a = audio(48_000, 1, 1000, 0.5);
        let mut c = clip(a.clone(), 0, 10);
        c.muted = true;
        let plan = Plan::new(48_000, 1, vec![c]);
        let mut out = vec![0.0; 100];
        mix(&plan, 0, &mut out);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(Plan::new(48_000, 1, vec![clip(a, 0, 10)]).muted().clips[0].muted);
    }

    #[test]
    fn plan_reports_its_end_and_sorts_clips() {
        // 48 000 frames is one second of source, more than the 100 ms clips need.
        let later = clip(audio(48_000, 1, 48_000, 1.0), 500, 100);
        let earlier = clip(audio(48_000, 1, 48_000, 1.0), 100, 100);
        let plan = Plan::new(48_000, 1, vec![later, earlier]);
        assert_eq!(plan.clips[0].start, 4800, "sorted by start");
        assert_eq!(plan.end_frame(), frame_of(ms(600), 48_000));
        assert_eq!(Plan::silent(48_000, 2).end_frame(), 0);
    }

    #[test]
    fn out_of_range_blocks_produce_silence_without_panicking() {
        let plan = Plan::new(48_000, 2, vec![clip(audio(48_000, 2, 100, 1.0), 0, 10)]);
        let mut out = vec![9.0; 200];
        mix(&plan, 1_000_000, &mut out);
        assert!(out.iter().all(|v| *v == 0.0));
        let mut empty: Vec<f32> = vec![];
        assert_eq!(mix(&plan, 0, &mut empty), 0);
        let zero_channels = Plan::new(0, 0, vec![]);
        let mut out = vec![1.0; 4];
        assert_eq!(mix(&zero_channels, 0, &mut out), 0);
    }

    #[test]
    fn non_finite_samples_are_zeroed() {
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples: vec![f32::NAN, f32::INFINITY, -f32::INFINITY, 0.5],
        });
        let plan = Plan::new(48_000, 1, vec![clip(a, 0, 10)]);
        let mut out = vec![0.0; 4];
        mix(&plan, 0, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn a_clip_starting_mid_block_is_mixed_from_its_first_frame() {
        let a = audio(48_000, 1, 4800, 1.0);
        let plan = Plan::new(48_000, 1, vec![clip(a, 5, 10)]); // starts at frame 240
        let mut out = vec![0.0; 480];
        mix(&plan, 0, &mut out);
        assert!(out[..240].iter().all(|v| *v == 0.0));
        assert!(out[240..].iter().all(|v| *v == 1.0));
    }
}
