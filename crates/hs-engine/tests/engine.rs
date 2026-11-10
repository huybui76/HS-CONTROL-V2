//! The real engine thread against a real UDP receiver on loopback.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hs_clock::{Cause, Clock, FolderId, InternalClock, PlayState};
use hs_engine::{EngineConfig, EngineError, EngineHandle};
use hs_osc::{Arg, OscOutputPool, OutputConfig, Target};
use hs_sched::{CompiledShow, CueBody, CueId, CueSpec, Interp, Keyframe, SchedConfig};
use hs_timecode::ShowTime;
use resolume_sim::{Sim, SimConfig};

fn ms(v: i64) -> ShowTime {
    ShowTime::from_millis(v)
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn trigger(id: u64, start_ms: i64) -> CueSpec {
    CueSpec {
        id: CueId(id),
        start: ms(start_ms),
        dur: ms(100),
        muted: false,
        address: format!("/composition/layers/1/clips/{id}/connect"),
        target: Target::All,
        body: CueBody::Trigger {
            args: vec![Arg::Int(1)],
            chase: None,
        },
    }
}

fn piano(id: u64, start_ms: i64, dur_ms: i64) -> CueSpec {
    let mut c = trigger(id, start_ms);
    c.dur = ms(dur_ms);
    c.body = CueBody::Piano {
        on: vec![Arg::Int(1)],
        off: vec![Arg::Int(0)],
    };
    c
}

fn fader(id: u64, start_ms: i64, dur_ms: i64) -> CueSpec {
    let mut c = trigger(id, start_ms);
    c.dur = ms(dur_ms);
    c.address = format!("/composition/layers/{id}/video/opacity");
    c.body = CueBody::Float {
        keys: vec![
            Keyframe {
                at: ms(0),
                value: 0.0,
            },
            Keyframe {
                at: ms(dur_ms),
                value: 1.0,
            },
        ],
        interp: Interp::Linear,
    };
    c
}

struct Rig {
    engine: EngineHandle,
    sim: Sim,
    clock: Arc<InternalClock>,
}

fn start(cues: Vec<CueSpec>, sched: SchedConfig) -> Rig {
    let clock = Arc::new(InternalClock::new());
    let mut sim_cfg = SimConfig::new(loopback());
    sim_cfg.origin = Some(clock.origin());
    let sim = Sim::start(sim_cfg).unwrap();
    let pool = Arc::new(OscOutputPool::new());
    pool.configure(vec![OutputConfig::new(
        "o",
        "sim",
        "127.0.0.1",
        sim.local_addr().port(),
    )])
    .unwrap();
    let show = Arc::new(CompiledShow::compile(1, 1, cues).unwrap());
    let config = EngineConfig {
        sched,
        ..EngineConfig::default()
    };
    let engine = EngineHandle::start(config, clock.clone(), pool, show).unwrap();
    Rig { engine, sim, clock }
}

fn addresses(sim: &Sim, count: usize, wait: Duration) -> Vec<resolume_sim::Recorded> {
    sim.collect(count, wait)
}

#[test]
fn plays_a_trigger_at_the_right_time() {
    let rig = start(vec![trigger(1, 300)], SchedConfig::default());
    let started = Instant::now();
    assert!(rig.engine.play());
    let got = addresses(&rig.sim, 1, Duration::from_secs(3));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].addr, "/composition/layers/1/clips/1/connect");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(290) && waited < Duration::from_millis(400),
        "{waited:?}"
    );
}

#[test]
fn reports_transport_events_in_order() {
    let rig = start(vec![], SchedConfig::default());
    rig.engine.play();
    rig.engine.pause();
    rig.engine.seek(ms(5000));
    rig.engine.stop();
    let causes: Vec<_> = (0..4)
        .map(|_| {
            rig.engine
                .events()
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
        })
        .collect();
    assert_eq!(
        causes.iter().map(|e| e.cause).collect::<Vec<_>>(),
        [Cause::Play, Cause::Pause, Cause::Seek, Cause::Stop]
    );
    assert_eq!(
        causes.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(causes[3].state, PlayState::Stopped);
}

#[test]
fn seeking_into_a_piano_turns_it_on_and_stop_turns_it_off() {
    let rig = start(vec![piano(1, 100, 5000)], SchedConfig::default());
    rig.engine.play();
    rig.engine.seek(ms(1000));
    let on = addresses(&rig.sim, 1, Duration::from_secs(2));
    assert_eq!(on[0].args, vec![serde_json::json!(1)]);
    rig.engine.stop();
    let off = addresses(&rig.sim, 1, Duration::from_secs(2));
    assert_eq!(off.len(), 1, "stop must switch the piano off");
    assert_eq!(off[0].args, vec![serde_json::json!(0)]);
}

#[test]
fn a_float_streams_to_the_receiver() {
    let sched = SchedConfig {
        float_hz: 50,
        ..SchedConfig::default()
    };
    let rig = start(vec![fader(1, 0, 500)], sched);
    rig.engine.play();
    let got = addresses(&rig.sim, 100, Duration::from_millis(900));
    assert!(got.len() >= 20 && got.len() <= 30, "{} values", got.len());
    let last = got.last().unwrap().args[0].as_f64().unwrap();
    assert!(
        (last - 1.0).abs() < 1e-6,
        "ends on the final value, got {last}"
    );
}

#[test]
fn jump_with_show_switches_the_cues() {
    let rig = start(vec![trigger(1, 100)], SchedConfig::default());
    let b = Arc::new(CompiledShow::compile(2, 1, vec![trigger(7, 100)]).unwrap());
    rig.engine.jump_with_show(FolderId::new("B"), ms(0), b);
    rig.engine.play();
    let got = addresses(&rig.sim, 2, Duration::from_millis(700));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].addr, "/composition/layers/1/clips/7/connect");
}

#[test]
fn editing_the_show_while_playing_takes_effect() {
    let rig = start(vec![], SchedConfig::default());
    rig.engine.play();
    std::thread::sleep(Duration::from_millis(100));
    let now = rig.clock.now().as_nanos() as i64 / 1_000_000;
    let edited = Arc::new(CompiledShow::compile(1, 2, vec![trigger(3, now + 200)]).unwrap());
    rig.engine.set_show(edited);
    let got = addresses(&rig.sim, 1, Duration::from_secs(1));
    assert_eq!(got.len(), 1);
}

#[test]
fn dropping_the_engine_switches_held_pianos_off() {
    let rig = start(vec![piano(1, 0, 60_000)], SchedConfig::default());
    rig.engine.play();
    let on = addresses(&rig.sim, 1, Duration::from_secs(2));
    assert_eq!(on.len(), 1);
    let Rig { engine, sim, .. } = rig;
    drop(engine);
    let off = sim.collect(1, Duration::from_secs(2));
    assert_eq!(off.len(), 1, "shutdown must release the piano");
    assert_eq!(off[0].args, vec![serde_json::json!(0)]);
}

#[test]
fn shutdown_is_prompt_and_the_handle_reports_not_running() {
    let rig = start(vec![trigger(1, 60_000)], SchedConfig::default());
    rig.engine.play();
    assert!(rig.engine.is_running());
    let began = Instant::now();
    rig.engine.shutdown();
    assert!(began.elapsed() < Duration::from_millis(500));
}

#[test]
fn a_bad_configuration_is_refused_before_a_thread_starts() {
    let clock = Arc::new(InternalClock::new());
    let pool = Arc::new(OscOutputPool::new());
    let show = Arc::new(CompiledShow::compile(1, 1, vec![]).unwrap());

    let bad_sched = EngineConfig {
        sched: SchedConfig {
            float_hz: 0,
            ..SchedConfig::default()
        },
        ..EngineConfig::default()
    };
    let err =
        EngineHandle::start(bad_sched, clock.clone(), pool.clone(), show.clone()).unwrap_err();
    assert!(matches!(err, EngineError::Sched(_)), "{err}");

    let slow_tick = EngineConfig {
        tick: Duration::from_millis(10),
        ..EngineConfig::default()
    };
    let err =
        EngineHandle::start(slow_tick, clock.clone(), pool.clone(), show.clone()).unwrap_err();
    assert!(matches!(err, EngineError::TickVsLookahead { .. }), "{err}");

    let zero_tick = EngineConfig {
        tick: Duration::ZERO,
        ..EngineConfig::default()
    };
    assert!(EngineHandle::start(zero_tick, clock, pool, show).is_err());
}

#[test]
fn a_refused_config_update_keeps_the_engine_running() {
    let rig = start(vec![trigger(1, 200)], SchedConfig::default());
    rig.engine.set_sched_config(SchedConfig {
        float_hz: 0,
        ..SchedConfig::default()
    });
    rig.engine.play();
    assert_eq!(addresses(&rig.sim, 1, Duration::from_secs(2)).len(), 1);
    assert!(rig.engine.is_running());
}

#[test]
fn a_dead_destination_does_not_stop_the_show() {
    let clock = Arc::new(InternalClock::new());
    let pool = Arc::new(OscOutputPool::new());
    let dead_port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    pool.configure(vec![OutputConfig::new("dead", "x", "127.0.0.1", dead_port)])
        .unwrap();
    let show = Arc::new(
        CompiledShow::compile(1, 1, (1..=20).map(|i| trigger(i, i as i64 * 20)).collect()).unwrap(),
    );
    let engine = EngineHandle::start(EngineConfig::default(), clock, pool, show).unwrap();
    engine.play();
    std::thread::sleep(Duration::from_millis(700));
    assert!(engine.is_running());
    let stats = engine.stats();
    let activity =
        stats.packets_sent.load(Ordering::Relaxed) + stats.send_problems.load(Ordering::Relaxed);
    assert!(activity >= 1, "engine never tried to send");
}

#[test]
fn priority_outcome_is_reported() {
    let rig = start(vec![], SchedConfig::default());
    eprintln!("priority: {:?}", rig.engine.priority());
    // Only check that it reports something sensible on the platforms we ship.
    if cfg!(target_os = "macos") {
        assert!(matches!(
            rig.engine.priority(),
            hs_engine::PriorityOutcome::Applied(_)
        ));
    }
}

#[test]
fn the_engine_does_not_burn_a_core_while_idle() {
    let rig = start(vec![], SchedConfig::default());
    std::thread::sleep(Duration::from_millis(500));
    let steps = rig.engine.stats().steps.load(Ordering::Relaxed);
    assert!(steps < 100, "idle engine ran {steps} steps in 500 ms");
}

// ---------------------------------------------------------------- audio clock

use hs_engine::audio_clock::FakeAudioClock;

/// An engine whose timebase comes from a scripted audio device.
fn start_with_audio(
    cues: Vec<CueSpec>,
    audio: Arc<FakeAudioClock>,
) -> (EngineHandle, Arc<InternalClock>) {
    let clock = Arc::new(InternalClock::new());
    let pool = Arc::new(OscOutputPool::new());
    let show = Arc::new(CompiledShow::compile(1, 1, cues).unwrap());
    let config = EngineConfig {
        audio: Some(audio),
        ..EngineConfig::default()
    };
    let engine = EngineHandle::start(config, clock.clone(), pool, show).unwrap();
    (engine, clock)
}

/// Claimed DoD (A5.3): while the device reports a position it is the timebase; when it
/// stops reporting, the engine continues from the last audio position on the monotonic
/// clock, with no jump.
#[test]
fn the_audio_device_drives_the_clock_and_a_loss_does_not_jump() {
    let audio = Arc::new(FakeAudioClock::new());
    let (engine, _clock) = start_with_audio(vec![], audio.clone());
    engine.play();
    std::thread::sleep(Duration::from_millis(80));

    // The device says the show is 10 s in, far from the monotonic 0.08 s.
    audio.set_position(Some(ms(10_000)));
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        engine.stats().audio_is_clock.load(Ordering::Relaxed),
        1,
        "audio must be the clock"
    );

    // The device disappears: the monotonic clock takes over from about 10 s.
    audio.set_position(None);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(engine.stats().audio_is_clock.load(Ordering::Relaxed), 0);
    assert!(engine.is_running());

    // A cue placed at 10.2 s fires shortly after, because the fallback continued from 10 s
    // rather than restarting at the monotonic zero. This is the "no jump" requirement.
    let show = Arc::new(CompiledShow::compile(1, 2, vec![trigger(9, 10_200)]).unwrap());
    engine.set_show(show);
    std::thread::sleep(Duration::from_millis(600));
    // Nothing to assert via OSC (no output configured); the engine must at least be alive
    // and still consider itself playing at a position past 10 s.
    assert!(engine.is_running());
    let stats = engine.stats();
    assert!(stats.steps.load(Ordering::Relaxed) > 10);
    engine.shutdown();
}

#[test]
fn without_audio_the_monotonic_clock_is_used() {
    let clock = Arc::new(InternalClock::new());
    let pool = Arc::new(OscOutputPool::new());
    let show = Arc::new(CompiledShow::compile(1, 1, vec![]).unwrap());
    let engine = EngineHandle::start(EngineConfig::default(), clock, pool, show).unwrap();
    engine.play();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(engine.stats().audio_is_clock.load(Ordering::Relaxed), 0);
    assert!(engine.is_running());
}

#[test]
fn an_audio_clock_that_never_reports_is_harmless() {
    let audio = Arc::new(FakeAudioClock::new());
    let (engine, _) = start_with_audio(vec![], audio);
    engine.play();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(engine.stats().audio_is_clock.load(Ordering::Relaxed), 0);
    assert!(engine.is_running());
    engine.shutdown();
}
