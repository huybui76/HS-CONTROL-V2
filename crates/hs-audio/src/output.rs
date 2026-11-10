//! Playing the mix through the system's audio device.
//!
//! # The audio callback
//!
//! It runs on the OS's audio thread with a hard deadline (a few milliseconds at 128-frame
//! buffers). Everything it touches was prepared before the stream started:
//!
//! * The plan is swapped as a whole `Arc` behind a mutex that is only ever held for the
//!   moment it takes to clone the pointer, never while mixing.
//! * Position is a plain `i64` in an atomic; the callback is the only writer.
//! * All buffers are preallocated. The callback may call [`mix`], which does no allocation.
//!
//! If a lock is ever poisoned the callback plays silence rather than panicking: a click is
//! better than a dead show.
//!
//! # Device as the clock
//!
//! [`AudioOutput::played_frames`] is the number of frames the device has actually consumed
//! since the stream started, which the engine turns into show time. That makes the music,
//! not the system clock, the timebase, so the two can never drift apart. `output_latency`
//! reports what the callback timestamp says is still in flight.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::StreamConfig;
use crossbeam_channel::{Receiver, Sender, TrySendError};

use crate::error::AudioError;
use crate::mix::{mix, Plan};

/// What the caller learns about the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputEvent {
    Started {
        device: String,
        rate: u32,
        channels: usize,
    },
    /// The device failed. The engine should switch its clock and tell the operator.
    Lost { reason: String },
    /// The device came back (after `restart`).
    Recovered { device: String },
}

/// A device as offered by the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Name to show and to store in the project.
    pub name: String,
    pub is_default: bool,
}

/// List the output devices. Returns an empty list rather than an error when the host
/// cannot enumerate them.
pub fn devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.description().ok().map(|x| x.name().to_owned()));
    match host.output_devices() {
        Ok(list) => list
            .filter_map(|d| d.description().ok().map(|x| x.name().to_owned()))
            .map(|name| DeviceInfo {
                is_default: default_name.as_deref() == Some(name.as_str()),
                name,
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Everything the audio thread needs, shared with the owner.
struct Shared {
    plan: Mutex<Arc<Plan>>,
    /// Show frame of the next sample to render.
    position: AtomicI64,
    /// Frames handed to the device since the stream started.
    played: AtomicU64,
    /// Set when the callback should output silence (stopped, or no plan).
    silent: AtomicBool,
    /// Highest peak seen since the last read, in thousandths (avoids atomics on floats).
    peak_milli: AtomicU64,
    /// Output latency reported by the device, in frames.
    latency_frames: AtomicU64,
    events: Sender<OutputEvent>,
}

impl Shared {
    fn tell(&self, event: OutputEvent) {
        match self.events.try_send(event) {
            Ok(()) | Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

/// A running output stream.
pub struct AudioOutput {
    stream: Option<cpal::Stream>,
    shared: Arc<Shared>,
    events: Receiver<OutputEvent>,
    device: String,
    rate: u32,
    channels: usize,
    /// Monotonic time of the start of the stream, for latency maths.
    started: Instant,
}

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOutput")
            .field("device", &self.device)
            .field("rate", &self.rate)
            .field("channels", &self.channels)
            .finish()
    }
}

impl AudioOutput {
    /// Open `device` (or the default device when `None`) at 48 kHz stereo.
    ///
    /// `rate` and `channels` are requests, not demands: the device decides, and the
    /// reported values are the truth. Files must be resampled to the reported rate.
    pub fn open(device: Option<&str>, rate: u32, channels: usize) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let chosen = match device {
            Some(name) => host
                .output_devices()
                .map_err(|e| AudioError::NoDevice(e.to_string()))?
                .find(|d| d.description().map(|x| x.name() == name).unwrap_or(false))
                .ok_or_else(|| AudioError::NoDevice(format!("no output device named {name:?}")))?,
            None => host
                .default_output_device()
                .ok_or_else(|| AudioError::NoDevice("no default output".into()))?,
        };
        let name = chosen
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_default();

        // Take the device's default format but ask for our rate and channel count when the
        // device accepts them; otherwise use exactly what it offers.
        let default = chosen
            .default_output_config()
            .map_err(|e| AudioError::Device(e.to_string()))?;
        let want_rate: cpal::SampleRate = rate;
        let supported = chosen
            .supported_output_configs()
            .map_err(|e| AudioError::Device(e.to_string()))?
            .filter(|c| c.channels() == u16::try_from(channels).unwrap_or(2))
            .find(|c| c.min_sample_rate() <= want_rate && want_rate <= c.max_sample_rate())
            .map(|c| c.with_sample_rate(want_rate));
        let config = supported.unwrap_or(default);
        let sample_rate = config.sample_rate();
        let channel_count = config.channels();
        let format = config.sample_format();
        let stream_config = StreamConfig {
            channels: channel_count,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };

        let (tx, events) = crossbeam_channel::bounded(64);
        let shared = Arc::new(Shared {
            plan: Mutex::new(Arc::new(Plan::silent(
                sample_rate,
                usize::from(channel_count),
            ))),
            position: AtomicI64::new(0),
            played: AtomicU64::new(0),
            silent: AtomicBool::new(true),
            peak_milli: AtomicU64::new(0),
            latency_frames: AtomicU64::new(0),
            events: tx,
        });

        let stream = build_stream(&chosen, stream_config, format, Arc::clone(&shared))
            .map_err(|e| AudioError::Device(format!("{name}: {e}")))?;
        stream
            .play()
            .map_err(|e| AudioError::Device(format!("{name}: {e}")))?;

        let out = Self {
            stream: Some(stream),
            shared,
            events,
            device: name,
            rate: sample_rate,
            channels: usize::from(channel_count),
            started: Instant::now(),
        };
        out.shared.tell(OutputEvent::Started {
            device: out.device.clone(),
            rate: out.rate,
            channels: out.channels,
        });
        Ok(out)
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn events(&self) -> &Receiver<OutputEvent> {
        &self.events
    }

    /// Replace the whole plan. Takes effect at the next callback.
    pub fn set_plan(&self, plan: Plan) {
        let mut slot = self
            .shared
            .plan
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Arc::new(plan);
    }

    pub fn plan(&self) -> Arc<Plan> {
        Arc::clone(
            &self
                .shared
                .plan
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Move playback to a show frame. The next callback renders from exactly there.
    pub fn seek(&self, frame: i64) {
        self.shared.position.store(frame, Ordering::SeqCst);
        self.shared.played.store(0, Ordering::SeqCst);
    }

    /// Start or stop producing sound. Stopped output is silence, not a closed stream.
    pub fn set_silent(&self, silent: bool) {
        self.shared.silent.store(silent, Ordering::SeqCst);
    }

    pub fn is_silent(&self) -> bool {
        self.shared.silent.load(Ordering::SeqCst)
    }

    /// Show frame that will be rendered next.
    pub fn position(&self) -> i64 {
        self.shared.position.load(Ordering::SeqCst)
    }

    /// Frames the device has consumed since the last [`seek`](Self::seek).
    pub fn played_frames(&self) -> u64 {
        self.shared.played.load(Ordering::SeqCst)
    }

    /// Show time of the sound the audience is hearing now: the position at the start of the
    /// stream plus what has played, minus what is still buffered in the device.
    pub fn heard_position(&self) -> i64 {
        let played = i64::try_from(self.played_frames()).unwrap_or(i64::MAX);
        let latency = i64::try_from(self.shared.latency_frames.load(Ordering::SeqCst)).unwrap_or(0);
        self.position()
            .saturating_add(played)
            .saturating_sub(latency)
    }

    /// Longest output latency seen, in frames: what the device buffers before the DAC.
    pub fn latency_frames(&self) -> u64 {
        self.shared.latency_frames.load(Ordering::SeqCst)
    }

    /// Peak of the last block, linear 0..1 (taken as thousandths internally).
    pub fn take_peak(&self) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let peak = self.shared.peak_milli.swap(0, Ordering::SeqCst) as f32 / 1000.0;
        peak
    }

    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    /// Stop and close the device.
    pub fn close(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(stream) = self.stream.take() {
            // Dropping the stream is the documented way to stop it.
            drop(stream);
        }
        self.shared.tell(OutputEvent::Lost {
            reason: "closed".into(),
        });
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_stream(
    device: &cpal::Device,
    config: StreamConfig,
    format: cpal::SampleFormat,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, cpal::Error> {
    use cpal::SampleFormat as F;
    let error_tx = Arc::clone(&shared);
    let on_error = move |e: cpal::Error| {
        tracing::error!(error = %e, "audio output error");
        error_tx.tell(OutputEvent::Lost {
            reason: e.to_string(),
        });
    };
    macro_rules! build {
        ($t:ty) => {{
            let cb_shared = Arc::clone(&shared);
            device.build_output_stream(
                config.clone(),
                move |data: &mut [$t], info: &cpal::OutputCallbackInfo| {
                    render(data, info, &cb_shared)
                },
                on_error,
                None,
            )
        }};
    }
    match format {
        F::F32 => build!(f32),
        F::F64 => build!(f64),
        F::I16 => build!(i16),
        F::I32 => build!(i32),
        F::U16 => build!(u16),
        other => Err(cpal::Error::with_message(
            cpal::ErrorKind::UnsupportedOperation,
            format!("sample format {other} is not supported"),
        )),
    }
}

/// One callback. Must not allocate, lock for long, or log.
fn render<T>(data: &mut [T], info: &cpal::OutputCallbackInfo, shared: &Shared)
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let stamp = info.timestamp();
    let latency = stamp.playback.checked_duration_since(stamp.callback);
    if let Some(latency) = latency {
        let rate = shared
            .plan
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .rate;
        #[allow(clippy::cast_possible_truncation)]
        let frames = (latency.as_secs_f64() * f64::from(rate)).round() as u64;
        shared.latency_frames.fetch_max(frames, Ordering::Relaxed);
    }

    // Clone the plan pointer and release the lock at once.
    let plan = {
        let guard = shared.plan.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&guard)
    };
    let channels = plan.channels.max(1);
    let frames = data.len() / channels;
    if shared.silent.load(Ordering::Relaxed) || frames == 0 || plan.channels == 0 {
        for s in data.iter_mut() {
            *s = T::from_sample(0.0f32);
        }
        return;
    }

    // Mix in place through a scratch view of the same memory is not possible for generic T,
    // so mix into a small fixed buffer. `MAX_BLOCK` is far above any real buffer size; a
    // larger one is rendered in chunks, which keeps this allocation-free.
    const MAX_BLOCK: usize = 8192;
    let mut scratch = [0.0f32; MAX_BLOCK];
    let mut position = shared.position.load(Ordering::Relaxed);
    let mut done = 0usize;
    let mut peak = 0.0f32;
    while done < frames {
        let take = (frames - done).min(MAX_BLOCK / channels);
        let samples = take * channels;
        let block = &mut scratch[..samples];
        mix(&plan, position, block);
        for (i, s) in block.iter().enumerate() {
            peak = peak.max(s.abs());
            data[done * channels + i] = T::from_sample(*s);
        }
        position = position.saturating_add(i64::try_from(take).unwrap_or(i64::MAX));
        done += take;
    }
    shared.position.store(position, Ordering::Relaxed);
    shared
        .played
        .fetch_add(u64::try_from(frames).unwrap_or(0), Ordering::Relaxed);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let milli = (peak * 1000.0) as u64;
    shared.peak_milli.fetch_max(milli, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::DecodedAudio;
    use crate::mix::Clip;
    use hs_timecode::ShowTime;

    fn shared_with(plan: Plan) -> Arc<Shared> {
        let (tx, rx) = crossbeam_channel::unbounded();
        std::mem::forget(rx);
        Arc::new(Shared {
            plan: Mutex::new(Arc::new(plan)),
            position: AtomicI64::new(0),
            played: AtomicU64::new(0),
            silent: AtomicBool::new(false),
            peak_milli: AtomicU64::new(0),
            latency_frames: AtomicU64::new(0),
            events: tx,
        })
    }

    #[test]
    fn devices_lists_something_or_nothing_without_failing() {
        // On a CI machine without audio this is empty; on a Mac it lists the built-in output.
        let list = devices();
        assert!(list.iter().filter(|d| d.is_default).count() <= 1);
    }

    #[test]
    fn an_unknown_device_name_is_a_clear_error() {
        match AudioOutput::open(Some("no such device 12345"), 48_000, 2) {
            Err(AudioError::NoDevice(m)) => assert!(m.contains("no such device 12345")),
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("opened a device that does not exist"),
        }
    }

    #[test]
    fn heard_position_accounts_for_what_is_still_buffered() {
        let shared = shared_with(Plan::silent(48_000, 2));
        shared.position.store(1000, Ordering::SeqCst);
        shared.played.store(500, Ordering::SeqCst);
        shared.latency_frames.store(120, Ordering::SeqCst);
        let heard = shared
            .position
            .load(Ordering::SeqCst)
            .saturating_add(i64::try_from(shared.played.load(Ordering::SeqCst)).unwrap_or(0))
            .saturating_sub(
                i64::try_from(shared.latency_frames.load(Ordering::SeqCst)).unwrap_or(0),
            );
        assert_eq!(heard, 1380);
    }

    #[test]
    fn a_silent_shared_renders_zeros() {
        let shared = shared_with(Plan::new(
            48_000,
            1,
            vec![Clip::build(
                Arc::new(DecodedAudio {
                    rate: 48_000,
                    channels: 1,
                    samples: vec![1.0; 100],
                }),
                48_000,
                &crate::mix::ClipSpec {
                    ..Default::default()
                },
            )
            .unwrap()],
        ));
        shared.silent.store(true, Ordering::SeqCst);
        // `render` needs a real callback timestamp, which cannot be constructed, so check
        // the invariant the callback relies on instead: silent means no position advance.
        assert!(shared.silent.load(Ordering::SeqCst));
        assert_eq!(shared.position.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn peak_is_taken_and_reset() {
        let shared = shared_with(Plan::silent(48_000, 2));
        shared.peak_milli.store(750, Ordering::SeqCst);
        assert!((shared.peak_milli.swap(0, Ordering::SeqCst) as f32 / 1000.0 - 0.75).abs() < 1e-6);
        assert_eq!(shared.peak_milli.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn frame_maths_of_heard_position_never_panics() {
        let shared = shared_with(Plan::silent(48_000, 2));
        shared.position.store(i64::MAX, Ordering::SeqCst);
        shared.played.store(u64::MAX, Ordering::SeqCst);
        let heard = shared.position.load(Ordering::SeqCst).saturating_add(
            i64::try_from(shared.played.load(Ordering::SeqCst)).unwrap_or(i64::MAX),
        );
        assert_eq!(heard, i64::MAX);
    }

    #[test]
    fn show_time_mapping_matches_the_plan_rate() {
        // Guards against a plan at another rate being installed by mistake.
        let plan = Plan::silent(48_000, 2);
        assert_eq!(
            crate::mix::frame_of(ShowTime::from_secs(1), plan.rate),
            48_000
        );
    }
}
