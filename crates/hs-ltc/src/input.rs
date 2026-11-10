//! Receiving LTC from a sound card.
//!
//! A capture thread takes audio from one channel and pushes it through a [`Decoder`],
//! turning it into LTC frames. Two things matter for a show:
//!
//! * **One channel, chosen by the operator.** LTC usually arrives on one input of a
//!   multichannel interface, often patched into a channel that is silent otherwise.
//! * **A ring buffer, not a queue of allocations.** Audio arrives on the driver's thread,
//!   which must never block; the decode thread reads what has piled up.
//!
//! The decoder is fed the audio in the order it arrived, so a dropped buffer shows up as a
//! gap in the LTC and is handled by the freewheel logic, not by a panic.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, TrySendError};

use crate::clock::{ClockConfig, LtcClock, LtcState};
use crate::decoder::{Decoded, Decoder};
use crate::error::LtcError;

/// Settings for one input.
#[derive(Debug, Clone)]
pub struct InputConfig {
    /// Device name, matched exactly. `None` takes the system default input.
    pub device: Option<String>,
    /// Zero-based channel to read.
    pub channel: usize,
    /// Frame rate expected in the stream.
    pub fps: hs_timecode::Fps,
    pub clock: ClockConfig,
}

/// What the consumer hears about.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// A frame was decoded and confirmed.
    Frame(Decoded),
    /// The state changed (locked, freewheeling, no signal).
    State(LtcState),
    /// The device or stream failed. The clock should be considered lost.
    Lost(String),
}

/// A running LTC input. Dropping it stops the thread and the stream.
pub struct LtcInput {
    stream: Option<cpal::Stream>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    events: Receiver<InputEvent>,
    device: String,
    rate: u32,
    /// Audio frames captured, so the caller can tell a dead input from a silent one.
    captured: Arc<AtomicU64>,
    /// Audio buffers dropped because the decode thread could not keep up.
    overflows: Arc<AtomicU64>,
}

impl std::fmt::Debug for LtcInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LtcInput")
            .field("device", &self.device)
            .field("rate", &self.rate)
            .finish()
    }
}

impl LtcInput {
    /// Open `config` and start decoding. The first event is a `State`.
    pub fn start(config: InputConfig) -> Result<Self, LtcError> {
        let host = cpal::default_host();
        let device = match &config.device {
            Some(name) => host
                .input_devices()
                .map_err(|e| LtcError::NoDevice(e.to_string()))?
                .find(|d| {
                    d.description()
                        .map(|x| x.name() == name.as_str())
                        .unwrap_or(false)
                })
                .ok_or_else(|| LtcError::NoDevice(format!("no input device named {name:?}")))?,
            None => host
                .default_input_device()
                .ok_or_else(|| LtcError::NoDevice("no default input".into()))?,
        };
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_default();
        let supported = device
            .default_input_config()
            .map_err(|e| LtcError::Device(e.to_string()))?;
        let rate = supported.sample_rate();
        let channels = usize::from(supported.channels());
        if config.channel >= channels {
            return Err(LtcError::NoChannel {
                channel: config.channel,
                channels,
            });
        }

        let (tx, events) = crossbeam_channel::bounded(1024);
        // Audio between the driver and the decoder. One second at 48 kHz is far more than
        // the decoder ever needs, and keeps a scheduling hiccup from losing audio.
        let (audio_tx, audio_rx) = crossbeam_channel::bounded::<Vec<f32>>(64);
        let stop = Arc::new(AtomicBool::new(false));
        let captured = Arc::new(AtomicU64::new(0));
        let overflows = Arc::new(AtomicU64::new(0));

        // Decode thread.
        let fps = config.fps;
        let bit_rate = fps.numerator() as f64 / fps.denominator() as f64 * 80.0;
        let decoder = Decoder::new(rate as f32 / bit_rate as f32).with_fps(fps);
        let clock = LtcClock::new(fps, config.clock);
        let decode_stop = Arc::clone(&stop);
        let decode_tx = tx.clone();
        let handle = thread::Builder::new()
            .name("ltc-decode".into())
            .spawn(move || {
                let mut decoder = decoder;
                let mut clock = clock;
                let mut last_state = clock.state();
                while !decode_stop.load(Ordering::Relaxed) {
                    match audio_rx.recv_timeout(std::time::Duration::from_millis(20)) {
                        Ok(samples) => {
                            let frames = decoder.push(&samples);
                            for decoded in frames {
                                // The clock decides whether a frame is believable; the
                                // decoder only decides whether it parses. A full event
                                // channel drops the event, never the audio.
                                if clock.on_frame(&decoded) {
                                    let _ = decode_tx.try_send(InputEvent::Frame(decoded));
                                }
                            }
                            // Each buffer without a confirming frame is a tick for the
                            // freewheel.
                            if clock.state() != LtcState::Locked {
                                clock.on_tick();
                            }
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => clock.on_tick(),
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                    if clock.state() != last_state {
                        last_state = clock.state();
                        match decode_tx.try_send(InputEvent::State(last_state)) {
                            Ok(())
                            | Err(TrySendError::Full(_))
                            | Err(TrySendError::Disconnected(_)) => {}
                        }
                    }
                }
            })
            .map_err(LtcError::Thread)?;

        // Capture callback: take one channel, never block.
        let channel = config.channel;
        let on_error_tx = tx.clone();
        let on_error = move |e: cpal::Error| {
            tracing::error!(error = %e, "ltc input error");
            match on_error_tx.try_send(InputEvent::Lost(e.to_string())) {
                Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
            }
        };
        let stream_config = cpal::StreamConfig {
            channels: supported.channels(),
            sample_rate: cpal::SampleRate::from(rate),
            buffer_size: cpal::BufferSize::Default,
        };
        // One capture closure per sample format. Each owns its own sender and counters. The
        // audio goes to the *audio* channel, never to the event channel: sending the wrong
        // type there type-checks only if both are the same shape.
        macro_rules! capture {
            ($t:ty, $convert:expr) => {{
                let tx = audio_tx.clone();
                let counter = Arc::clone(&captured);
                let over = Arc::clone(&overflows);
                let convert: fn(&$t) -> f32 = $convert;
                device.build_input_stream(
                    stream_config,
                    move |data: &[$t], _: &cpal::InputCallbackInfo| {
                        let mono: Vec<f32> = data
                            .iter()
                            .skip(channel)
                            .step_by(channels)
                            .map(convert)
                            .collect();
                        counter.fetch_add(mono.len() as u64, Ordering::Relaxed);
                        if tx.try_send(mono).is_err() {
                            over.fetch_add(1, Ordering::Relaxed);
                        }
                    },
                    on_error,
                    None,
                )
            }};
        }
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => capture!(f32, |v: &f32| *v / 4.0),
            cpal::SampleFormat::I16 => capture!(i16, |v: &i16| f32::from(*v) / 32768.0 / 4.0),
            cpal::SampleFormat::U16 => {
                capture!(u16, |v: &u16| (f32::from(*v) - 32768.0) / 32768.0 / 4.0)
            }
            cpal::SampleFormat::I32 => capture!(i32, |v: &i32| *v as f32 / 2_147_483_648.0 / 4.0),
            cpal::SampleFormat::F64 => capture!(f64, |v: &f64| *v as f32 / 4.0),
            other => Err(cpal::Error::with_message(
                cpal::ErrorKind::UnsupportedOperation,
                format!("input sample format {other} is not supported"),
            )),
        }
        .map_err(|e| LtcError::Device(format!("{name}: {e}")))?;
        stream
            .play()
            .map_err(|e| LtcError::Device(format!("{name}: {e}")))?;

        Ok(Self {
            stream: Some(stream),
            stop,
            handle: Some(handle),
            events,
            device: name,
            rate,
            captured,
            overflows,
        })
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Audio samples captured so far: a silent input still counts, a dead one does not.
    pub fn captured(&self) -> u64 {
        self.captured.load(Ordering::Relaxed)
    }

    /// Buffers dropped between capture and decoding.
    pub fn overflows(&self) -> u64 {
        self.overflows.load(Ordering::Relaxed)
    }

    pub fn events(&self) -> &Receiver<InputEvent> {
        &self.events
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.stream.take() {
            drop(s);
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for LtcInput {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hs_timecode::Fps;

    #[test]
    fn an_unknown_device_is_a_clear_error() {
        let config = InputConfig {
            device: Some("no such input device 98765".into()),
            channel: 0,
            fps: Fps::F25,
            clock: ClockConfig::default(),
        };
        match LtcInput::start(config) {
            Err(LtcError::NoDevice(m)) => assert!(m.contains("no such input device 98765")),
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("opened a device that does not exist"),
        }
    }
}
