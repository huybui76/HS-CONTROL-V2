//! Auditioning a music file: listening to the library without running the show.
//!
//! This is deliberately separate from the show's playback. The show's transport, playhead and
//! cue schedule are never touched by anything here, so an operator can check a song while the
//! show is running and the two cannot interfere.
//!
//! # Why a thread of its own
//!
//! `cpal::Stream` is not `Send` on macOS, and the application state lives behind a `Mutex`
//! that the tick thread and the command thread both lock, so a stream cannot live there. The
//! monitor therefore owns a thread which holds the stream, and the rest of the program talks
//! to it through a channel and a few atomics. Nothing here blocks the state lock.
//!
//! # Looping without a click
//!
//! The mixer has no loop of its own: it plays a plan of clips. A gap between repeats would be
//! audible, so the plan tiles the same audio back to back — repeated clips are sample-exact
//! neighbours — and the thread doubles the tiling shortly before the end. The result is
//! seamless, and the position it publishes is wrapped for display.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hs_audio::mix::{Clip, ClipSpec, Plan};
use hs_audio::{AudioOutput, DecodedAudio};
use hs_model::AssetId;
use hs_timecode::ShowTime;

/// Sample rate the monitor asks the device for. Files are decoded to this rate, so a plan is a
/// straight copy and auditioning a song sounds exactly as it will in the show.
pub const RATE: u32 = 48_000;

/// How many times a looping plan covers its file before the thread extends it.
///
/// Small enough that a long file does not build a plan of thousands of clips, large enough
/// that the extension happens while several seconds of audio are still queued.
const LOOP_REPS: usize = 8;

/// A hard cap on tiling, so a very short file cannot make an unbounded plan.
const MAX_REPS: usize = 4096;

/// How often the thread wakes while playing, to publish progress and extend a loop.
const POLL: Duration = Duration::from_millis(20);

/// Playback speeds the UI offers.
pub const SPEEDS: [f32; 4] = [0.5, 0.75, 1.0, 1.5];

/// A message to the monitor thread.
enum Msg {
    /// Play `audio` from the start.
    Play {
        audio: Arc<DecodedAudio>,
        speed: f32,
        looping: bool,
    },
    Pause,
    Stop,
    SetLooping(bool),
    SetSpeed(f32),
    Shutdown,
}

/// What the monitor publishes for the UI, without locking the state.
#[derive(Debug)]
struct Live {
    playing: AtomicBool,
    /// Frames into the *file* (not the tiled plan), so the UI can show progress.
    position: AtomicI64,
    /// Frames of the file.
    frames: AtomicI64,
    /// Why the device could not be opened, if it could not.
    error: Mutex<Option<String>>,
}

impl Live {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            position: AtomicI64::new(0),
            frames: AtomicI64::new(0),
            error: Mutex::new(None),
        }
    }

    fn fail(&self, why: Option<String>) {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = why;
    }

    fn error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A handle to the audition monitor.
///
/// Creating one starts the thread; it opens no device until something is played, so launching
/// the app does not take exclusive access of the output.
#[derive(Debug)]
pub struct Audition {
    tx: Sender<Msg>,
    live: Arc<Live>,
    /// The asset the operator asked to hear, or `None` when nothing is auditioned.
    pub asset: Option<AssetId>,
    pub speed: f32,
    pub looping: bool,
}

impl Audition {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let live = Arc::new(Live::new());
        let thread_live = Arc::clone(&live);
        // Detached: the thread ends when the sender is dropped, which happens when the
        // application state goes away.
        std::thread::Builder::new()
            .name("hs-audition".into())
            .spawn(move || run(rx, thread_live))
            .ok();
        Self {
            tx,
            live,
            asset: None,
            speed: 1.0,
            looping: false,
        }
    }

    pub fn playing(&self) -> bool {
        self.live.playing.load(Ordering::Relaxed)
    }

    /// How far into the file playback is, in nanoseconds.
    pub fn position(&self) -> ShowTime {
        ShowTime::from_nanos(frames_to_nanos(self.live.position.load(Ordering::Relaxed)))
    }

    /// Length of the file being auditioned, in nanoseconds.
    pub fn length(&self) -> ShowTime {
        ShowTime::from_nanos(frames_to_nanos(self.live.frames.load(Ordering::Relaxed)))
    }

    /// Why auditioning failed, if it did.
    pub fn error(&self) -> Option<String> {
        self.live.error()
    }

    /// Start playing `audio` from the beginning. `id` is what the UI asked for.
    pub fn play(&mut self, id: AssetId, audio: Arc<DecodedAudio>, speed: f32, looping: bool) {
        self.asset = Some(id);
        self.speed = speed;
        self.looping = looping;
        self.live.fail(None);
        self.send(Msg::Play {
            audio,
            speed,
            looping,
        });
    }

    pub fn pause(&mut self) {
        self.send(Msg::Pause);
    }

    pub fn stop(&mut self) {
        self.asset = None;
        self.send(Msg::Stop);
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        self.send(Msg::SetLooping(looping));
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
        self.send(Msg::SetSpeed(speed));
    }

    fn send(&self, msg: Msg) {
        if self.tx.send(msg).is_err() {
            self.live.fail(Some("the audio monitor stopped".to_owned()));
        }
    }
}

impl Default for Audition {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Audition {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// What the thread is currently playing, so a loop or speed change can rebuild the plan.
struct Loaded {
    audio: Arc<DecodedAudio>,
    /// The source at the current speed: the plan is built from this.
    source: Arc<DecodedAudio>,
    speed: f32,
    looping: bool,
    /// How many times the plan tiles `source`.
    reps: usize,
}

/// The monitor thread: owns the device, plays one file, extends a loop.
fn run(rx: Receiver<Msg>, live: Arc<Live>) {
    // Opening the device takes tens of milliseconds and can fail, so it happens on the first
    // play rather than at launch.
    let mut output: Option<AudioOutput> = None;
    let mut loaded: Option<Loaded> = None;

    loop {
        let timeout = if live.playing.load(Ordering::Relaxed) {
            POLL
        } else {
            // Idle: nothing to extend, so wait for a command.
            Duration::from_millis(500)
        };
        match rx.recv_timeout(timeout) {
            Ok(Msg::Play {
                audio,
                speed,
                looping,
            }) => {
                if output.is_none() {
                    match AudioOutput::open(None, RATE, 2) {
                        Ok(out) => output = Some(out),
                        Err(e) => {
                            live.playing.store(false, Ordering::Relaxed);
                            live.fail(Some(format!("no audio device: {e}")));
                            continue;
                        }
                    }
                }
                let Some(out) = &output else { continue };
                live.fail(None);
                live.frames.store(
                    i64::try_from(audio.frames()).unwrap_or(i64::MAX),
                    Ordering::Relaxed,
                );
                live.position.store(0, Ordering::Relaxed);
                let source = at_speed(&audio, out.rate(), speed);
                let reps = if looping { LOOP_REPS } else { 1 };
                out.set_plan(tiled(&source, out.rate(), out.channels(), reps));
                out.seek(0);
                out.set_silent(false);
                live.playing.store(true, Ordering::Relaxed);
                loaded = Some(Loaded {
                    audio,
                    source,
                    speed,
                    looping,
                    reps,
                });
            }
            Ok(Msg::Pause) => {
                if let Some(out) = &output {
                    out.set_silent(true);
                }
                live.playing.store(false, Ordering::Relaxed);
            }
            Ok(Msg::Stop) => {
                if let Some(out) = &output {
                    out.set_silent(true);
                    out.seek(0);
                }
                live.playing.store(false, Ordering::Relaxed);
                live.position.store(0, Ordering::Relaxed);
                loaded = None;
            }
            Ok(Msg::SetLooping(looping)) => {
                let Some(out) = &output else { continue };
                let Some(load) = loaded.as_mut() else {
                    continue;
                };
                // Where the operator is, as a frame of the file being played. `out.position`
                // is a frame of the *plan*, which a looping plan tiles, so it has to be
                // wrapped before it means anything.
                let at = in_file(load, out.position());
                load.looping = looping;
                load.reps = if looping { LOOP_REPS } else { 1 };
                out.set_plan(tiled(&load.source, out.rate(), out.channels(), load.reps));
                out.seek(at);
                out.set_silent(!looping && at >= source_frames(load));
            }
            Ok(Msg::SetSpeed(speed)) => {
                let Some(out) = &output else { continue };
                let Some(load) = loaded.as_mut() else {
                    continue;
                };
                // Speed is tape speed: the source is resampled, so the plan is rebuilt. A
                // frame number from the old source is not the same musical point in the new
                // one, so the position is carried across as a fraction of the file.
                let before = source_frames(load).max(1);
                let was = in_file(load, out.position());
                let fraction = was as f64 / before as f64;
                load.speed = speed;
                load.source = at_speed(&load.audio, out.rate(), speed);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let at = ((source_frames(load) as f64) * fraction).round().max(0.0) as i64;
                out.set_plan(tiled(&load.source, out.rate(), out.channels(), load.reps));
                out.seek(at);
                out.set_silent(false);
                live.playing.store(true, Ordering::Relaxed);
            }
            Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(out) = output.take() {
                    out.close();
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        // Publish progress, and extend a looping plan before it runs out.
        let (Some(out), Some(load)) = (&output, &mut loaded) else {
            continue;
        };
        let frames = source_frames(load);
        let played = out.position();
        let in_source = if frames > 0 {
            if load.looping {
                played.rem_euclid(frames)
            } else {
                played.clamp(0, frames)
            }
        } else {
            0
        };
        // Reported against the file's own length, so a speed change rescales the bar rather
        // than making it overflow or stop short.
        let file = file_frames(load).max(1);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let position = if frames > 0 {
            (i128::from(in_source) * i128::from(file) / i128::from(frames)) as i64
        } else {
            0
        };
        live.position.store(position, Ordering::Relaxed);

        if !load.looping {
            // Stop at the end: silence rather than the last sample held.
            if frames > 0 && played >= frames {
                out.set_silent(true);
                live.playing.store(false, Ordering::Relaxed);
            }
            continue;
        }
        // Extend while several seconds are still queued, so the swap is inaudible.
        let margin = i64::from(out.rate().max(1)) * 3;
        if out.plan().end_frame().saturating_sub(played) < margin && load.reps < MAX_REPS {
            load.reps = load.reps.saturating_mul(2).min(MAX_REPS);
            out.set_plan(tiled(&load.source, out.rate(), out.channels(), load.reps));
        }
    }
}

/// Frames in the file as imported, at the device rate.
fn file_frames(load: &Loaded) -> i64 {
    i64::try_from(load.audio.frames()).unwrap_or(i64::MAX)
}

/// Frames in the source actually being played, which differs from the file when the speed is
/// not 1: half speed is twice as many frames.
fn source_frames(load: &Loaded) -> i64 {
    i64::try_from(load.source.frames()).unwrap_or(i64::MAX)
}

/// Where a plan frame sits within the file, wrapped for a looping plan.
fn in_file(load: &Loaded, plan_frame: i64) -> i64 {
    let frames = source_frames(load);
    if frames <= 0 {
        return 0;
    }
    if load.looping {
        plan_frame.rem_euclid(frames)
    } else {
        plan_frame.clamp(0, frames)
    }
}

/// Build a plan that plays `source` `reps` times back to back.
///
/// The clips are exact neighbours on the frame grid, so the join is sample-accurate and no
/// click can occur. `Plan::new` keeps them sorted by start.
fn tiled(source: &Arc<DecodedAudio>, rate: u32, channels: usize, reps: usize) -> Plan {
    let frames = source.frames();
    if frames == 0 || channels == 0 {
        return Plan::silent(rate, channels);
    }
    let frames_i = i64::try_from(frames).unwrap_or(i64::MAX);
    let one = ShowTime::from_nanos(frames_to_nanos(frames_i));
    let mut clips = Vec::with_capacity(reps);
    for i in 0..reps {
        let start = ShowTime::from_nanos(frames_to_nanos(i64::try_from(i).unwrap_or(0) * frames_i));
        let spec = ClipSpec {
            start,
            trim_in: ShowTime::ZERO,
            trim_out: Some(one),
            gain_db: 0.0,
            fade_in: ShowTime::ZERO,
            fade_out: ShowTime::ZERO,
            muted: false,
        };
        if let Some(clip) = Clip::build(Arc::clone(source), rate, &spec) {
            clips.push(clip);
        }
    }
    Plan::new(rate, channels, clips)
}

/// The audio as it sounds at `speed`.
///
/// Speed here is tape speed: the file is resampled as though it had been recorded at
/// `rate * speed`, which changes pitch and length together. That is honest for checking a
/// track, and it is what the resampler already does well; time-stretching that keeps pitch
/// would be a different feature with a different cost.
fn at_speed(audio: &Arc<DecodedAudio>, rate: u32, speed: f32) -> Arc<DecodedAudio> {
    if (speed - 1.0).abs() < 1e-6 || speed <= 0.0 || audio.rate != rate || audio.channels == 0 {
        return Arc::clone(audio);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let from = ((rate as f32) * speed).round().max(1.0) as u32;
    let samples = hs_audio::resample::resample(&audio.samples, audio.channels, from, rate);
    Arc::new(DecodedAudio {
        rate,
        channels: audio.channels,
        samples,
    })
}

fn frames_to_nanos(frames: i64) -> i64 {
    let nanos = i128::from(frames) * 1_000_000_000 / i128::from(RATE);
    i64::try_from(nanos).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize) -> Arc<DecodedAudio> {
        Arc::new(DecodedAudio {
            rate: RATE,
            channels: 1,
            samples: (0..frames).map(|i| (i as f32 * 0.01).sin() * 0.5).collect(),
        })
    }

    #[test]
    fn a_tiled_plan_covers_every_repeat_without_gaps() {
        let source = tone(480);
        let plan = tiled(&source, RATE, 2, 4);
        assert_eq!(plan.clips.len(), 4);
        // Each clip starts exactly where the previous ended: no gap, no overlap, no click.
        for pair in plan.clips.windows(2) {
            assert_eq!(pair[0].end(), pair[1].start);
        }
        assert_eq!(plan.end_frame(), 480 * 4);
    }

    #[test]
    fn an_empty_source_makes_a_silent_plan() {
        let plan = tiled(&tone(0), RATE, 2, 4);
        assert!(plan.clips.is_empty());
        assert_eq!(plan.end_frame(), 0);
    }

    #[test]
    fn speed_one_uses_the_file_as_it_is() {
        let audio = tone(100);
        let same = at_speed(&audio, RATE, 1.0);
        assert_eq!(same.frames(), 100);
        assert!(Arc::ptr_eq(&audio, &same));
    }

    #[test]
    fn a_slower_speed_makes_the_file_longer() {
        let audio = tone(RATE as usize);
        let slow = at_speed(&audio, RATE, 0.5);
        // Half speed is twice as many samples: the same music, stretched.
        assert!((slow.frames() as i64 - 2 * RATE as i64).abs() < 100);
        let fast = at_speed(&audio, RATE, 1.5);
        assert!((fast.frames() as i64 - (RATE as i64 * 2 / 3)).abs() < 100);
    }

    /// A looping plan tiles the file, so a plan frame is not a frame of the file. Reading it
    /// as one would make a loop toggle jump to a random place.
    #[test]
    fn a_plan_frame_is_wrapped_back_into_the_file() {
        let audio = tone(480);
        let mut load = Loaded {
            source: Arc::clone(&audio),
            audio,
            speed: 1.0,
            looping: true,
            reps: LOOP_REPS,
        };
        assert_eq!(in_file(&load, 0), 0);
        assert_eq!(in_file(&load, 480), 0, "the second repeat starts over");
        assert_eq!(in_file(&load, 700), 220);
        load.looping = false;
        assert_eq!(in_file(&load, 700), 480, "not looping: clamped to the end");
    }

    /// Half speed doubles the source, so a frame number means a different moment after a
    /// speed change; the position has to be carried across as a fraction.
    #[test]
    fn a_speed_change_keeps_the_musical_position() {
        let audio = tone(RATE as usize);
        let slow = at_speed(&audio, RATE, 0.5);
        // A quarter of the way into the file is a quarter of the way into it at any speed.
        let was = (audio.frames() / 4) as i64;
        let fraction = was as f64 / audio.frames() as f64;
        let at = (slow.frames() as f64 * fraction).round() as i64;
        assert!((at - (slow.frames() as i64 / 4)).abs() <= 2, "at {at}");
    }

    #[test]
    fn speeds_offered_to_the_ui_are_the_ones_handled() {
        for speed in SPEEDS {
            let audio = tone(4800);
            let out = at_speed(&audio, RATE, speed);
            assert!(out.frames() > 0, "{speed}");
        }
    }
}
