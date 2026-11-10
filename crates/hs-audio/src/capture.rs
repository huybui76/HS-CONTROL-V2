//! Recording from an input device.
//!
//! Used by the loopback test (play a click into a virtual device, record what comes out)
//! and, from P7 on, as the source of LTC. Every sample format is converted to f32 and
//! summed to mono, because both callers only need one channel.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::error::AudioError;

/// Audio captured from a device: mono, at the device's own rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub rate: u32,
    pub samples: Vec<f32>,
}

/// A running recording.
pub struct AudioInput {
    stream: Option<cpal::Stream>,
    shared: Arc<Buffers>,
    rate: u32,
    device: String,
}

impl std::fmt::Debug for AudioInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioInput")
            .field("device", &self.device)
            .field("rate", &self.rate)
            .finish()
    }
}

struct Buffers {
    samples: Mutex<Vec<f32>>,
    running: AtomicBool,
    peak_milli: AtomicU64,
    overflows: AtomicU64,
}

/// Safety valve: a forgotten recording must not eat all memory. 10 minutes at 48 kHz mono.
const MAX_CAPTURE: usize = 48_000 * 60 * 10;

impl Buffers {
    /// Append `data` as mono frames. `channels` is fixed for the life of the stream.
    fn push(&self, data: &[f32], channels: usize) {
        if !self.running.load(Ordering::Relaxed) || channels == 0 || data.is_empty() {
            return;
        }
        let mut buffer = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        if buffer.len() >= MAX_CAPTURE {
            self.overflows.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut peak = 0.0f32;
        let room = MAX_CAPTURE - buffer.len();
        for frame in data.chunks(channels).take(room) {
            let sum: f32 = frame.iter().sum();
            #[allow(clippy::cast_precision_loss)]
            let mono = sum / channels as f32;
            peak = peak.max(mono.abs());
            buffer.push(mono);
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let milli = (peak * 1000.0) as u64;
        self.peak_milli.fetch_max(milli, Ordering::Relaxed);
    }
}

impl AudioInput {
    /// Open an input. `selector` must match a device name exactly; `None` takes the default.
    pub fn open(selector: Option<&str>) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = match selector {
            Some(name) => host
                .input_devices()
                .map_err(|e| AudioError::NoDevice(e.to_string()))?
                .find(|d| d.description().map(|x| x.name() == name).unwrap_or(false))
                .ok_or_else(|| AudioError::NoDevice(format!("no input device named {name:?}")))?,
            None => host
                .default_input_device()
                .ok_or_else(|| AudioError::NoDevice("no default input".into()))?,
        };
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_default();
        let config = device
            .default_input_config()
            .map_err(|e| AudioError::Device(e.to_string()))?;
        let rate = config.sample_rate();
        let channels = config.channels();
        let shared = Arc::new(Buffers {
            samples: Mutex::new(Vec::new()),
            running: AtomicBool::new(true),
            peak_milli: AtomicU64::new(0),
            overflows: AtomicU64::new(0),
        });

        let error_shared = Arc::clone(&shared);
        let on_error = move |e: cpal::Error| {
            tracing::error!(error = %e, "audio input error");
            error_shared.running.store(false, Ordering::SeqCst);
        };
        let stream_config = cpal::StreamConfig {
            channels,
            sample_rate: cpal::SampleRate::from(rate),
            buffer_size: cpal::BufferSize::Default,
        };
        let output = build_input(
            &device,
            &stream_config,
            config.sample_format(),
            Arc::clone(&shared),
            on_error,
        )
        .map_err(|e| AudioError::Device(format!("{name}: {e}")))?;
        output
            .play()
            .map_err(|e| AudioError::Device(format!("{name}: {e}")))?;
        Ok(Self {
            stream: Some(output),
            shared,
            rate,
            device: name,
        })
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Frames captured so far.
    pub fn captured(&self) -> usize {
        self.shared
            .samples
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Blocks dropped because the recording hit its size limit.
    pub fn overflows(&self) -> u64 {
        self.shared.overflows.load(Ordering::Relaxed)
    }

    /// Take what was captured so far and keep recording.
    pub fn take(&self) -> Vec<f32> {
        std::mem::take(
            &mut *self
                .shared
                .samples
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Stop and return everything captured.
    pub fn finish(mut self) -> Capture {
        self.stop();
        Capture {
            rate: self.rate,
            samples: self.take(),
        }
    }

    fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(s) = self.stream.take() {
            drop(s);
        }
    }

    /// Peak since the last read, linear 0..1.
    pub fn take_peak(&self) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let peak = self.shared.peak_milli.swap(0, Ordering::Relaxed) as f32 / 1000.0;
        peak
    }

    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }
}

impl Drop for AudioInput {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_input(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    shared: Arc<Buffers>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels);
    macro_rules! typed {
        ($t:ty, $convert:expr) => {{
            let cb = Arc::clone(&shared);
            let f: fn(&$t) -> f32 = $convert;
            device.build_input_stream(
                *config,
                move |data: &[$t], _: &cpal::InputCallbackInfo| {
                    let mut converted: Vec<f32> = Vec::with_capacity(data.len());
                    for v in data {
                        converted.push(f(v));
                    }
                    cb.push(&converted, channels);
                },
                on_error,
                None,
            )
        }};
    }
    match format {
        cpal::SampleFormat::F32 => {
            let cb = Arc::clone(&shared);
            device.build_input_stream(
                *config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| cb.push(data, channels),
                on_error,
                None,
            )
        }
        cpal::SampleFormat::I16 => typed!(i16, |v: &i16| f32::from(*v) / 32768.0),
        cpal::SampleFormat::U16 => typed!(u16, |v: &u16| (f32::from(*v) - 32768.0) / 32768.0),
        cpal::SampleFormat::I32 => typed!(i32, |v: &i32| *v as f32 / 2_147_483_648.0),
        cpal::SampleFormat::F64 => typed!(f64, |v: &f64| *v as f32),
        other => Err(cpal::Error::with_message(
            cpal::ErrorKind::UnsupportedOperation,
            format!("input sample format {other} is not supported"),
        )),
    }
}
