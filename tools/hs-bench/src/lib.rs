//! Measure how far from its nominal time each cue arrives at the receiver.
//!
//! The engine runs for real on its own thread. Cues are Triggers on consecutive clip
//! addresses; the receiver (`resolume-sim`) timestamps every datagram on the same
//! monotonic clock the engine uses, so `arrival - nominal` is the end-to-end error.
//!
//! This measures the loopback path on the machine it runs on. It says nothing about a
//! network, about Resolume's own reaction time, or about audio output latency.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hs_clock::{Clock, InternalClock};
use hs_engine::timing::raise_current_thread;
use hs_engine::{EngineConfig, EngineHandle, PriorityOutcome, SendProbe};
use hs_osc::{Arg, OscOutputPool, OutputConfig, Target};
use hs_sched::{CompiledShow, CueBody, CueId, CueSpec, SchedConfig};
use hs_timecode::ShowTime;
use resolume_sim::{Sim, SimConfig, ThreadInit};
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct BenchConfig {
    pub cues: u32,
    pub spacing: Duration,
    /// Added to every cue time before it is scheduled, so the engine settles first.
    pub warmup: Duration,
    pub prefire: Duration,
    pub spin: Duration,
    pub boost_priority: bool,
    /// Give the receiver thread the same priority as the engine. A real Resolume does not
    /// get this, so with it off the arrival figures include a normal-priority receiver's
    /// own wake-up delay.
    pub boost_receiver: bool,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            cues: 1000,
            spacing: Duration::from_millis(40),
            warmup: Duration::from_millis(300),
            prefire: Duration::ZERO,
            spin: Duration::from_millis(2),
            boost_priority: true,
            boost_receiver: true,
        }
    }
}

/// Distribution of signed errors in microseconds (positive is late).
#[derive(Debug, Clone, Serialize)]
pub struct Spread {
    pub min_us: f64,
    pub p50_us: f64,
    pub p90_us: f64,
    pub p99_us: f64,
    pub p999_us: f64,
    pub max_us: f64,
    pub mean_us: f64,
    pub stddev_us: f64,
}

impl Spread {
    pub fn of(errors: &[f64]) -> Self {
        let mut sorted = errors.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len().max(1) as f64;
        let mean = sorted.iter().sum::<f64>() / n;
        let variance = sorted.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / n;
        Self {
            min_us: sorted.first().copied().unwrap_or(f64::NAN),
            p50_us: percentile(&sorted, 0.50),
            p90_us: percentile(&sorted, 0.90),
            p99_us: percentile(&sorted, 0.99),
            p999_us: percentile(&sorted, 0.999),
            max_us: sorted.last().copied().unwrap_or(f64::NAN),
            mean_us: mean,
            stddev_us: variance.sqrt(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub cues: u32,
    pub received: usize,
    pub lost: usize,
    pub out_of_order: usize,
    pub priority: String,
    /// Engine side: the send call returned minus the packet's due time.
    pub send: Spread,
    /// Receiver side: arrival minus the cue's nominal time (includes the receiver's own wake-up).
    pub arrival: Spread,
    pub receiver_boosted: bool,
    pub sched_late_drops: u64,
    pub stale_drops: u64,
    pub max_step_gap_ms: f64,
}

/// Nearest-rank percentile of a sorted slice. `q` in 0..=1.
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = (q * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

fn show(config: &BenchConfig) -> Vec<CueSpec> {
    (0..config.cues)
        .map(|i| {
            let id = u64::from(i) + 1;
            let start = config.warmup + config.spacing * i;
            CueSpec {
                id: CueId(id),
                start: ShowTime::from_nanos(i64::try_from(start.as_nanos()).unwrap_or(i64::MAX)),
                dur: ShowTime::from_millis(10),
                muted: false,
                address: format!("/composition/layers/1/clips/{id}/connect"),
                target: Target::All,
                body: CueBody::Trigger {
                    args: vec![Arg::Int(1)],
                    chase: None,
                },
            }
        })
        .collect()
}

/// Run the benchmark. Takes about `warmup + cues * spacing`.
pub fn run(config: &BenchConfig) -> anyhow::Result<Report> {
    let clock = Arc::new(InternalClock::new());
    let mut sim_config = SimConfig::new("127.0.0.1:0".parse::<SocketAddr>()?);
    sim_config.origin = Some(clock.origin());
    if config.boost_receiver {
        sim_config.thread_init = Some(ThreadInit(Arc::new(|| {
            let (guard, _outcome) = raise_current_thread();
            // On Windows the guard undoes the timer setting when dropped; keep it for the
            // life of the receiver thread. Elsewhere it holds nothing.
            #[cfg(windows)]
            std::mem::forget(guard);
            #[cfg(not(windows))]
            let _ = guard;
        })));
    }
    let sim = Sim::start(sim_config)?;
    let (probe_tx, probe_rx) =
        crossbeam_channel::bounded::<SendProbe>(config.cues as usize * 2 + 16);

    let pool = Arc::new(OscOutputPool::new());
    pool.configure(vec![OutputConfig::new(
        "bench",
        "bench",
        "127.0.0.1",
        sim.local_addr().port(),
    )])?;

    let cues = show(config);
    let nominal: Vec<f64> = cues.iter().map(|c| c.start.as_nanos() as f64).collect();
    let compiled = Arc::new(CompiledShow::compile(1, 1, cues)?);

    let sched = SchedConfig {
        prefire: ShowTime::from_nanos(i64::try_from(config.prefire.as_nanos()).unwrap_or(0)),
        ..SchedConfig::default()
    };
    let engine_config = EngineConfig {
        sched,
        spin: config.spin,
        boost_priority: config.boost_priority,
        send_probe: Some(probe_tx),
        ..EngineConfig::default()
    };
    let engine = EngineHandle::start(engine_config, clock.clone(), pool, compiled)?;
    let priority = match engine.priority() {
        PriorityOutcome::Applied(what) => format!("applied: {what}"),
        PriorityOutcome::Failed(why) => format!("FAILED: {why}"),
        PriorityOutcome::Unsupported => "unsupported on this platform".to_owned(),
    };

    // The show starts at engine time zero of the transport anchor; record when play begins
    // on the shared clock so show time can be turned into clock time.
    let play_started = clock.now().as_nanos() as f64;
    engine.play();

    let total = config.warmup + config.spacing * config.cues + Duration::from_millis(500);
    let received = sim.collect(config.cues as usize, total);
    let stats = engine.stats();
    let sched_late_drops = stats
        .sched_late_drops
        .load(std::sync::atomic::Ordering::Relaxed);
    let stale_drops = stats.stale_drops.load(std::sync::atomic::Ordering::Relaxed);
    let max_step_gap_ms = stats
        .max_step_gap_ns
        .load(std::sync::atomic::Ordering::Relaxed) as f64
        / 1e6;
    engine.shutdown();
    sim.stop();

    let mut errors = Vec::with_capacity(received.len());
    let mut out_of_order = 0;
    let mut last_index: Option<usize> = None;
    for rec in &received {
        let Some(index) = rec
            .addr
            .rsplit('/')
            .nth(1)
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .filter(|i| *i < nominal.len())
        else {
            continue;
        };
        if last_index.is_some_and(|l| index < l) {
            out_of_order += 1;
        }
        last_index = Some(index);
        // Show time zero equals the moment `play` took effect; `play_started` is taken just
        // before the command so the error includes the command's own latency (a few
        // microseconds), which is the honest end-to-end figure.
        errors.push((rec.recv_ns as f64 - play_started - nominal[index]) / 1000.0);
    }

    let send_errors: Vec<f64> = probe_rx
        .try_iter()
        .map(|p| (p.sent - p.due).as_nanos() as f64 / 1000.0)
        .collect();

    Ok(Report {
        cues: config.cues,
        received: received.len(),
        lost: config.cues as usize - received.len().min(config.cues as usize),
        out_of_order,
        priority,
        send: Spread::of(&send_errors),
        arrival: Spread::of(&errors),
        receiver_boosted: config.boost_receiver,
        sched_late_drops,
        stale_drops,
        max_step_gap_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_uses_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 0.50), 50.0);
        assert_eq!(percentile(&v, 0.99), 99.0);
        assert_eq!(percentile(&v, 1.0), 100.0);
        assert_eq!(percentile(&v, 0.0), 1.0);
        assert_eq!(percentile(&[7.0], 0.99), 7.0);
        assert!(percentile(&[], 0.5).is_nan());
    }

    #[test]
    fn a_short_run_receives_every_cue_and_reports_sane_numbers() {
        let config = BenchConfig {
            cues: 50,
            spacing: Duration::from_millis(20),
            ..BenchConfig::default()
        };
        let report = run(&config).unwrap();
        assert_eq!(report.received, 50, "{report:?}");
        assert_eq!(report.lost, 0);
        assert_eq!(report.out_of_order, 0);
        // A sanity bound loose enough for a loaded CI runner; the real target is checked by the binary.
        assert!(report.arrival.max_us < 100_000.0, "{report:?}");
        assert!(
            report.arrival.min_us > -1_000.0,
            "never meaningfully early: {report:?}"
        );
        assert!(
            report.send.min_us >= 0.0,
            "sent before its due time: {report:?}"
        );
    }
}
