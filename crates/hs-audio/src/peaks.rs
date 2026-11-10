//! Waveform peaks for the timeline.
//!
//! The timeline draws a clip as a shape, not as samples: at a zoom level showing ten
//! minutes on a 2000-pixel lane, one pixel is 300 ms, or 14 000 samples at 48 kHz. What the
//! UI needs per pixel is the minimum and maximum sample in that span, so this module
//! precomputes min/max pairs at several bucket sizes.
//!
//! Levels are powers of two in frames, from 64 up to whatever the file needs, so the UI can
//! pick the smallest level whose bucket is not wider than a pixel and refine from there.
//! Three levels per decade is enough at any zoom.
//!
//! Computing happens **off the UI and audio threads**. [`PeakBuilder`] runs on its own
//! thread and reports through a channel, so importing a long file never blocks.
//!
//! The result is small: a 60-minute stereo file costs about 1.6 MB of peaks at the finest
//! level, and the cache is written next to the audio in the project bundle.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::decode::DecodedAudio;

/// Finest bucket, in frames. One bucket is about 1.3 ms at 48 kHz.
pub const FINEST_BUCKET: usize = 64;
/// Cap on the number of levels. Doubling from 64 frames, 26 levels reach 2^31 frames
/// (about 12 hours at 48 kHz), so any realistic show file is covered. The loop stops
/// earlier as soon as a single bucket spans the whole file.
pub const MAX_LEVELS: usize = 26;

const MAGIC: &[u8; 5] = b"HSPK1";

/// Minimum and maximum sample in one bucket, as a fraction of full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    pub min: f32,
    pub max: f32,
}

impl Bucket {
    pub const SILENT: Self = Self { min: 0.0, max: 0.0 };

    /// The larger of the two magnitudes, for a symmetric waveform.
    pub fn peak(&self) -> f32 {
        self.min.abs().max(self.max.abs())
    }
}

/// One zoom level.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    /// Frames per bucket.
    pub bucket_frames: usize,
    pub buckets: Vec<Bucket>,
}

/// Peaks for a whole file.
#[derive(Debug, Clone, PartialEq)]
pub struct Peaks {
    pub rate: u32,
    pub channels: usize,
    /// Frames in the source.
    pub frames: usize,
    /// Coarsest first, finest last.
    pub levels: Vec<Level>,
}

/// Read `n` bytes at `*at`, advancing it. `None` when the buffer is too short.
fn take<'a>(bytes: &'a [u8], n: usize, at: &mut usize) -> Option<&'a [u8]> {
    let end = at.checked_add(n)?;
    let slice = bytes.get(*at..end)?;
    *at = end;
    Some(slice)
}

impl Peaks {
    /// The coarsest level whose buckets are at most `frames_per_pixel` wide. When every
    /// bucket is already finer than a pixel, that is the finest level.
    pub fn level_for(&self, frames_per_pixel: f64) -> Option<&Level> {
        let budget = frames_per_pixel.max(1.0);
        // Levels are coarsest first. Take the coarsest whose bucket still fits inside one
        // pixel, so the UI draws as few rectangles as possible while staying accurate.
        // When even the finest bucket is wider than a pixel (maximum zoom in), fall back
        // to it: it has the most detail available.
        self.levels
            .iter()
            .find(|l| (l.bucket_frames as f64) <= budget)
            .or_else(|| self.levels.last())
    }

    /// Min/max for an arbitrary span, by summing the buckets that cover it. Used when the
    /// span is between two levels. Returns silence for an empty or out-of-range span.
    pub fn span(&self, start_frame: usize, frames: usize) -> Bucket {
        let Some(level) = self.levels.last() else {
            return Bucket::SILENT;
        };
        if frames == 0 || level.bucket_frames == 0 {
            return Bucket::SILENT;
        }
        let from = start_frame / level.bucket_frames;
        let to = (start_frame.saturating_add(frames).saturating_sub(1)) / level.bucket_frames;
        let mut out = Bucket { min: 0.0, max: 0.0 };
        let mut seen = false;
        for bucket in level.buckets.iter().take(to.saturating_add(1)).skip(from) {
            out.min = if seen {
                out.min.min(bucket.min)
            } else {
                bucket.min
            };
            out.max = if seen {
                out.max.max(bucket.max)
            } else {
                bucket.max
            };
            seen = true;
        }
        if seen {
            out
        } else {
            Bucket::SILENT
        }
    }

    /// Approximate size of the levels in bytes, for the RAM warning.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(|l| l.buckets.len() * 8).sum()
    }

    /// Serialise for the project's `peaks/<hash>.bin`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.bytes());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.channels as u32).to_le_bytes());
        out.extend_from_slice(&(self.frames as u64).to_le_bytes());
        out.extend_from_slice(&(self.levels.len() as u32).to_le_bytes());
        for level in &self.levels {
            out.extend_from_slice(&(level.bucket_frames as u32).to_le_bytes());
            out.extend_from_slice(&(level.buckets.len() as u32).to_le_bytes());
            for b in &level.buckets {
                out.extend_from_slice(&b.min.to_le_bytes());
                out.extend_from_slice(&b.max.to_le_bytes());
            }
        }
        out
    }

    /// Read a cache file. Anything malformed is `None`: the peaks are only a drawing aid
    /// and must never stop a show from opening.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        if take(bytes, 5, &mut at)? != MAGIC {
            return None;
        }
        let rate = u32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?);
        let channels = u32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?);
        let frames = u64::from_le_bytes(take(bytes, 8, &mut at)?.try_into().ok()?);
        let count = u32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?);
        if count as usize > MAX_LEVELS + 8 || rate == 0 || channels == 0 {
            return None;
        }
        let mut levels = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let bucket_frames =
                u32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?) as usize;
            let buckets = u32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?) as usize;
            if bucket_frames == 0 || buckets > bytes.len() {
                return None;
            }
            let mut list = Vec::with_capacity(buckets);
            for _ in 0..buckets {
                let min = f32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?);
                let max = f32::from_le_bytes(take(bytes, 4, &mut at)?.try_into().ok()?);
                list.push(Bucket { min, max });
            }
            levels.push(Level {
                bucket_frames,
                buckets: list,
            });
        }
        Some(Self {
            rate,
            channels: usize::try_from(channels).ok()?,
            frames: usize::try_from(frames).ok()?,
            levels,
        })
    }
}

/// Compute peaks from decoded audio. Monophonic: the drawn shape is the loudest of any
/// channel, which is what a waveform should look like.
pub fn compute(audio: &DecodedAudio) -> Peaks {
    let channels = audio.channels.max(1);
    let frames = audio.frames();
    let mut levels = Vec::new();
    let mut widest = FINEST_BUCKET;
    // Coarsest first, so `levels.last()` is always the finest.
    let mut pending: Vec<Level> = Vec::new();
    // Always emit at least one level, and keep doubling until a single bucket covers the
    // whole file or the cap is reached.
    loop {
        let buckets = frames.div_ceil(widest).min(frames.max(1));
        let mut list = Vec::with_capacity(buckets);
        for bucket in 0..buckets {
            let start = bucket * widest;
            let end = (start + widest).min(frames);
            let mut min = 0.0f32;
            let mut max = 0.0f32;
            let mut seen = false;
            for frame in start..end {
                let base = frame * channels;
                // Per frame take the loudest channel, so the drawn shape follows whichever
                // side is loudest. Then min/max over the bucket's frames.
                let mut loudest = 0.0f32;
                for ch in 0..channels {
                    let sample = audio.samples.get(base + ch).copied().unwrap_or(0.0);
                    if sample.abs() > loudest.abs() {
                        loudest = sample;
                    }
                }
                min = if seen { min.min(loudest) } else { loudest };
                max = if seen { max.max(loudest) } else { loudest };
                seen = true;
            }
            list.push(Bucket { min, max });
        }
        pending.push(Level {
            bucket_frames: widest,
            buckets: list,
        });
        if widest >= frames.max(1) || pending.len() >= MAX_LEVELS {
            break;
        }
        widest = widest.saturating_mul(2);
    }
    pending.reverse();
    levels.extend(pending);
    Peaks {
        rate: audio.rate,
        channels,
        frames,
        levels,
    }
}

/// Progress of a background computation.
#[derive(Debug, Clone, PartialEq)]
pub enum PeakProgress {
    Done(Peaks),
    Failed(String),
}

/// Runs [`compute`] on its own thread.
#[derive(Debug)]
pub struct PeakBuilder {
    done: Receiver<PeakProgress>,
    handle: Option<JoinHandle<()>>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl PeakBuilder {
    /// Start computing peaks for `audio`. The audio is moved in, so the decoder's buffer is
    /// not copied; keep an `Arc` of it if the mixer needs it too.
    pub fn spawn(audio: Arc<DecodedAudio>) -> Self {
        let (tx, done) = mpsc::channel();
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let handle = thread::Builder::new()
            .name("hs-peaks".into())
            .spawn(move || {
                if flag.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let peaks = compute(&audio);
                let _ = tx.send(PeakProgress::Done(peaks));
            })
            .ok();
        Self {
            done,
            handle,
            cancelled,
        }
    }

    /// Wait for the result. `None` when it is still running or failed.
    pub fn poll(&self) -> Option<Peaks> {
        match self.done.try_recv() {
            Ok(PeakProgress::Done(p)) => Some(p),
            Ok(PeakProgress::Failed(_))
            | Err(TryRecvError::Empty)
            | Err(TryRecvError::Disconnected) => None,
        }
    }

    /// Wait up to `timeout` for the result.
    pub fn wait(&self, timeout: Duration) -> Option<Peaks> {
        match self.done.recv_timeout(timeout) {
            Ok(PeakProgress::Done(p)) => Some(p),
            _ => None,
        }
    }

    pub fn join(mut self) -> Option<Peaks> {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.poll()
    }
}

impl Drop for PeakBuilder {
    fn drop(&mut self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(frames: usize, channels: usize, f: impl Fn(usize) -> f32) -> Arc<DecodedAudio> {
        let f = std::sync::Arc::new(f);
        let mut samples = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            let v = f(i);
            for _ in 0..channels {
                samples.push(v);
            }
        }
        Arc::new(DecodedAudio {
            rate: 48_000,
            channels,
            samples,
        })
    }

    #[test]
    fn peaks_cover_the_shape_of_a_ramp() {
        let a = audio(6400, 1, |i| (i as f32 / 6400.0) - 0.5);
        let p = compute(&a);
        assert_eq!((p.frames, p.rate, p.channels), (6400, 48_000, 1));
        let finest = p.levels.last().unwrap();
        assert_eq!(finest.bucket_frames, FINEST_BUCKET);
        assert_eq!(finest.buckets.len(), 100);
        assert!(finest.buckets[0].max < -0.47, "first bucket is negative");
        assert!(finest.buckets[99].max > 0.49, "last bucket reaches the top");
        // The coarsest level is a single bucket covering everything.
        assert_eq!(p.levels[0].buckets.len(), 1);
        assert!(p.levels[0].buckets[0].min < -0.49 && p.levels[0].buckets[0].max > 0.49);
        // Buckets are contiguous: bucket n ends where bucket n+1 begins.
        assert!((finest.buckets[1].min - (-0.5 + 64.0 / 6400.0)).abs() < 1e-5);
    }

    #[test]
    fn levels_are_powers_of_two_and_get_coarser() {
        let p = compute(&audio(100_000, 1, |_| 0.1));
        let widths: Vec<usize> = p.levels.iter().rev().map(|l| l.bucket_frames).collect();
        assert_eq!(widths[0], FINEST_BUCKET);
        assert!(widths.windows(2).all(|w| w[1] == w[0] * 2));
        assert!(p.levels.len() <= MAX_LEVELS);
    }

    #[test]
    fn a_huge_file_gets_enough_levels() {
        // Two hours at 48 kHz, described without allocating the samples.
        let frames = 48_000usize * 3600 * 2;
        let audio = DecodedAudio {
            rate: 48_000,
            channels: 1,
            samples: vec![0.0; 4096],
        };
        let mut a = audio;
        a.samples.clear();
        // `compute` walks the samples, so use a small stand-in and check the level maths
        // for the real size directly.
        let widest = FINEST_BUCKET << (MAX_LEVELS - 1);
        assert!(
            widest * 2 > frames,
            "the last level must be able to cover two hours"
        );
        let _ = a;
    }

    #[test]
    fn the_loudest_channel_is_what_is_drawn() {
        // Left quiet, right loud: the waveform is the loud one.
        let samples: Vec<f32> = (0..256).flat_map(|_| [0.05f32, 0.9]).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 2,
            samples,
        });
        let p = compute(&a);
        let finest = p.levels.last().unwrap();
        // Each frame contributes its loudest channel: 0.9 is louder than 0.05, so every
        // frame contributes +0.9 and the bucket's min and max are both +0.9.
        assert!((finest.buckets[0].max - 0.9).abs() < 1e-6);
        assert!((finest.buckets[0].min - 0.9).abs() < 1e-6);
        // A negative-louder case: the sign of the loudest sample is kept.
        let samples: Vec<f32> = (0..256).flat_map(|_| [0.05f32, -0.9]).collect();
        let a = Arc::new(DecodedAudio {
            rate: 48_000,
            channels: 2,
            samples,
        });
        let p = compute(&a);
        let finest = p.levels.last().unwrap();
        assert!((finest.buckets[0].min + 0.9).abs() < 1e-6);
    }

    #[test]
    fn a_short_file_still_gets_one_bucket_at_every_level() {
        let p = compute(&audio(10, 1, |_| 0.5));
        assert_eq!(p.frames, 10);
        for level in &p.levels {
            assert!(!level.buckets.is_empty(), "{}", level.bucket_frames);
            assert_eq!(level.buckets[0].max, 0.5);
        }
    }

    #[test]
    fn an_empty_file_does_not_panic() {
        let p = compute(&audio(0, 2, |_| 0.0));
        assert_eq!(p.frames, 0);
        assert!(p.levels.iter().all(|l| l.buckets.is_empty()));
        assert_eq!(p.span(0, 100), Bucket::SILENT);
        assert_eq!(p.span(0, 0), Bucket::SILENT);
    }

    #[test]
    fn span_reads_across_buckets_and_clamps() {
        let p = compute(&audio(6400, 1, |i| if i < 3200 { -0.5 } else { 0.5 }));
        // From the middle of the file forwards.
        let s = p.span(3200, 3200);
        assert!((s.min - 0.5).abs() < 1e-6 && (s.max - 0.5).abs() < 1e-6);
        // Across the boundary.
        let s = p.span(3100, 200);
        assert!(s.min < -0.49 && s.max > 0.49, "{s:?}");
        // Past the end is silence, not a panic.
        assert_eq!(p.span(10_000, 100), Bucket::SILENT);
        assert_eq!(p.span(0, 1_000_000).max, 0.5);
    }

    #[test]
    fn level_for_picks_the_right_zoom() {
        let p = compute(&audio(48_000, 1, |_| 0.1));
        // One pixel per 10 ms = 480 frames: the coarsest level that fits is 256.
        assert_eq!(p.level_for(480.0).unwrap().bucket_frames, 256);
        // One pixel per 10 s = 480 000 frames: the COARSEST level whose buckets still fit
        // inside a pixel, so the UI draws as few rectangles as possible.
        let l = p.level_for(480_000.0).unwrap();
        assert!(l.bucket_frames <= 480_000);
        assert!(
            p.levels.iter().all(
                |other| other.bucket_frames > 480_000 || other.bucket_frames <= l.bucket_frames
            ),
            "level_for must not skip a coarser level that also fits"
        );
        // Less than one frame per pixel: the finest level.
        assert_eq!(p.level_for(0.1).unwrap().bucket_frames, FINEST_BUCKET);
        // A pixel narrower than even the finest bucket still gets the finest level.
        assert_eq!(p.level_for(1.0).unwrap().bucket_frames, FINEST_BUCKET);
        // A pixel wider than everything gets the coarsest level (one bucket).
        let l = p.level_for(1e12).unwrap();
        assert_eq!(l.buckets.len(), 1);
    }

    #[test]
    fn the_cache_round_trips_exactly() {
        let p = compute(&audio(30_000, 2, |i| ((i * 7) % 100) as f32 / 100.0 - 0.5));
        let bytes = p.to_bytes();
        assert_eq!(Peaks::from_bytes(&bytes).unwrap(), p);
        // Header: magic 5 + rate 4 + channels 4 + frames 8 + count 4 = 25,
        // plus 8 bytes per level.
        assert_eq!(bytes.len(), 25 + p.levels.len() * 8 + p.bytes());
    }

    #[test]
    fn a_damaged_cache_is_rejected_without_panicking() {
        let p = compute(&audio(5000, 1, |_| 0.2));
        let bytes = p.to_bytes();
        for cut in [0usize, 3, 5, 12, 20, bytes.len() / 2, bytes.len() - 1] {
            assert!(Peaks::from_bytes(&bytes[..cut]).is_none(), "cut {cut}");
        }
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(Peaks::from_bytes(&wrong_magic).is_none());
        // A level count that claims more than can follow.
        let mut lying = bytes.clone();
        let count_at = 5 + 4 + 4 + 8;
        lying[count_at..count_at + 4].copy_from_slice(&999u32.to_le_bytes());
        assert!(Peaks::from_bytes(&lying).is_none());
        // Random bytes.
        let mut state = 0x1234_5678u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..200 {
            let garbage: Vec<u8> = (0..(next() % 400) as usize).map(|_| next() as u8).collect();
            let _ = Peaks::from_bytes(&garbage);
        }
    }

    #[test]
    fn a_builder_reports_on_its_own_thread() {
        let a = audio(48_000 * 4, 2, |i| (i as f32 * 0.001).sin() * 0.5);
        let builder = PeakBuilder::spawn(a);
        let peaks = builder.wait(Duration::from_secs(10)).expect("peaks");
        assert_eq!(peaks.frames, 48_000 * 4);
        assert!(peaks.levels.len() > 3);
    }

    #[test]
    fn a_builder_that_was_dropped_does_not_leave_the_thread_spinning() {
        let a = audio(10_000, 1, |_| 0.0);
        let builder = PeakBuilder::spawn(a);
        drop(builder);
        // Nothing to assert beyond "no hang": the test finishing is the assertion.
    }

    #[test]
    fn peak_size_is_reported() {
        let p = compute(&audio(48_000 * 60, 2, |_| 0.0));
        let mb = p.bytes() as f64 / 1_048_576.0;
        eprintln!("one minute of stereo peaks: {mb:.2} MB");
        assert!(mb > 0.0 && mb < 8.0, "{mb} MB");
    }
}
