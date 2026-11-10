//! The engine following a real audio device. Ignored by default: needs an output device.
//!
//! `cargo nextest run -p hs-engine --run-ignored ignored-only -E 'test(audio)'`

use std::sync::Arc;
use std::time::Duration;

use hs_audio::decode::DecodedAudio;
use hs_audio::mix::{Clip, ClipSpec, Plan};
use hs_audio::output::AudioOutput;
use hs_clock::{InternalClock, MonoTime};
use hs_engine::audio_clock::AudioClock;
use hs_engine::{EngineConfig, EngineHandle};
use hs_osc::{OscOutputPool, OutputConfig};
use hs_sched::{CompiledShow, CueBody, CueId, CueSpec, SchedConfig};
use hs_timecode::ShowTime;
use resolume_sim::{Sim, SimConfig};

/// The real device, seen through the engine's trait.
#[derive(Debug)]
struct DeviceClock {
    output: AudioOutput,
    anchor_show: ShowTime,
    enabled: std::sync::atomic::AtomicBool,
}

impl DeviceClock {
    /// The device counts frames from the last `seek`, which the caller set to show time
    /// `anchor_show` (zero here).
    fn new(output: AudioOutput) -> Self {
        Self {
            output,
            anchor_show: ShowTime::ZERO,
            enabled: std::sync::atomic::AtomicBool::new(true),
        }
    }
}

impl AudioClock for DeviceClock {
    fn position(&self, now: MonoTime) -> Option<ShowTime> {
        if !self.enabled.load(std::sync::atomic::Ordering::Relaxed) || self.output.is_silent() {
            return None;
        }
        let _ = now;
        let frames = self.output.played_frames();
        Some(hs_engine::audio_clock::show_time_from_frames(
            self.anchor_show,
            frames,
            self.output.rate(),
        ))
    }

    fn latency(&self) -> ShowTime {
        let rate = self.output.rate().max(1);
        let frames = self.output.latency_frames();
        let nanos = i128::from(frames) * 1_000_000_000 / i128::from(rate);
        ShowTime::from_nanos(i64::try_from(nanos).unwrap_or(i64::MAX))
    }

    fn name(&self) -> String {
        self.output.device().to_owned()
    }

    fn is_master(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn set_enabled(&self, enabled: bool) {
        self.enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }
}

fn trigger(id: u64, start: ShowTime) -> CueSpec {
    CueSpec {
        id: CueId(id),
        start,
        dur: ShowTime::from_millis(10),
        muted: false,
        address: format!("/composition/layers/1/clips/{id}/connect"),
        target: hs_osc::Target::All,
        body: CueBody::Trigger {
            args: vec![hs_osc::Arg::Int(1)],
            chase: None,
        },
    }
}

#[test]
#[ignore = "needs a real audio output device"]
fn cues_follow_the_device_clock_not_the_system_clock() {
    let output = match AudioOutput::open(None, 48_000, 2) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("SKIP: no output device: {e}");
            return;
        }
    };
    let rate = output.rate();
    let clock = Arc::new(InternalClock::new());
    let device = Arc::new(DeviceClock::new(output));

    // A silent plan so the device runs but nothing is audible.
    device
        .output
        .set_plan(Plan::silent(rate, device.output.channels()));
    device.output.set_silent(false);
    // Give the device a moment to settle, then re-anchor at zero frames.
    std::thread::sleep(Duration::from_millis(100));
    device.output.seek(0);

    let sim = Sim::start(SimConfig::new("127.0.0.1:0".parse().unwrap())).unwrap();
    let pool = Arc::new(OscOutputPool::new());
    pool.configure(vec![OutputConfig::new(
        "o",
        "sim",
        "127.0.0.1",
        sim.local_addr().port(),
    )])
    .unwrap();

    // Cues at 0.5 s and 1.0 s of device time.
    let show = Arc::new(
        CompiledShow::compile(
            1,
            1,
            vec![
                trigger(1, ShowTime::ZERO),
                trigger(2, ShowTime::from_millis(500)),
                trigger(3, ShowTime::from_millis(1000)),
            ],
        )
        .unwrap(),
    );
    let config = EngineConfig {
        audio: Some(device.clone()),
        sched: SchedConfig {
            catch_up: ShowTime::from_millis(0),
            ..SchedConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = EngineHandle::start(config, clock.clone(), pool, show).unwrap();
    engine.play();

    let got = sim.collect(3, Duration::from_secs(3));
    let stats = engine.stats();
    eprintln!(
        "received {} cues; audio_is_clock={} steps={}",
        got.len(),
        stats
            .audio_is_clock
            .load(std::sync::atomic::Ordering::Relaxed),
        stats.steps.load(std::sync::atomic::Ordering::Relaxed)
    );
    assert_eq!(got.len(), 3, "all three cues must fire on the device clock");
    let addrs: Vec<_> = got.iter().map(|r| r.addr.as_str()).collect();
    assert_eq!(
        addrs,
        [
            "/composition/layers/1/clips/1/connect",
            "/composition/layers/1/clips/2/connect",
            "/composition/layers/1/clips/3/connect"
        ]
    );
    // Device time only moves forward, so arrivals must be ordered and about 500 ms apart.
    let gaps: Vec<f64> = got
        .windows(2)
        .map(|w| (w[1].recv_ns - w[0].recv_ns) as f64 / 1e6)
        .collect();
    eprintln!("gaps ms: {gaps:?}");
    for gap in &gaps {
        assert!((*gap - 500.0).abs() < 60.0, "gap {gap} ms");
    }
    engine.shutdown();
    sim.stop();
}

#[test]
#[ignore = "needs a real audio output device"]
fn losing_the_device_switches_the_engine_to_the_system_clock() {
    let output = match AudioOutput::open(None, 48_000, 2) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("SKIP: {e}");
            return;
        }
    };
    let clock = Arc::new(InternalClock::new());
    let device = Arc::new(DeviceClock::new(output));
    device
        .output
        .set_plan(Plan::silent(device.output.rate(), 2));
    device.output.set_silent(false);

    let pool = Arc::new(OscOutputPool::new());
    let show = Arc::new(CompiledShow::compile(1, 1, vec![]).unwrap());
    let engine = EngineHandle::start(
        EngineConfig {
            audio: Some(device.clone()),
            ..EngineConfig::default()
        },
        clock,
        pool,
        show,
    )
    .unwrap();
    engine.play();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        engine
            .stats()
            .audio_is_clock
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );

    // The device stops reporting (as it would when unplugged).
    device.set_enabled(false);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        engine
            .stats()
            .audio_is_clock
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert!(
        engine.is_running(),
        "the show continues on the system clock"
    );
    engine.shutdown();
}

#[test]
fn the_plan_used_by_this_test_builds() {
    let audio = Arc::new(DecodedAudio {
        rate: 48_000,
        channels: 2,
        samples: vec![0.0; 4800],
    });
    assert!(Clip::build(audio, 48_000, &ClipSpec::default()).is_some());
}
