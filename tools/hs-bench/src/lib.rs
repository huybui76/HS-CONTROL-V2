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

/// One soak round: what the machine looked like before and after a run.
#[allow(clippy::struct_field_names)]
#[derive(Debug, Clone, Serialize)]
pub struct SoakSample {
    pub round: u32,
    /// Seconds since the soak began.
    pub at_s: f64,
    /// Resident set size, in kilobytes, as the OS reports it. -1 when unavailable.
    pub rss_kb: i64,
    /// CPU time used by this process so far, in tenths of a second.
    pub cpu_s: f64,
    /// The worst arrival error of this round, in microseconds.
    pub max_us: f64,
    /// How many cues the engine refused to release because they were late.
    pub late_drops: u64,
}

/// A soak: the same show, over and over, with the machine's own vital signs recorded.
///
/// The DoD is an eight-hour run. It is marked `#[ignore]` in the tests because eight hours is
/// not a unit test; this function is what that test calls, and what an operator can call for
/// twenty minutes if they want a sample before a show.
#[derive(Debug)]
pub struct Soak {
    started: std::time::Instant,
    pub samples: Vec<SoakSample>,
}

impl Soak {
    pub fn new() -> Self {
        Self {
            started: std::time::Instant::now(),
            samples: Vec::new(),
        }
    }

    /// Run one round and record what it cost.
    pub fn round(&mut self, config: &BenchConfig) -> anyhow::Result<&SoakSample> {
        let report = run(config)?;
        let elapsed = self.started.elapsed().as_secs_f64();
        let sample = SoakSample {
            round: self.samples.len() as u32 + 1,
            at_s: elapsed,
            rss_kb: rss_kb(),
            cpu_s: cpu_seconds(),
            max_us: report.arrival.max_us,
            late_drops: report.sched_late_drops,
        };
        self.samples.push(sample);
        Ok(self.samples.last().expect("just pushed"))
    }

    /// How much the resident set grew from the first sample, as a fraction. `None` when the OS
    /// does not report it.
    /// Memory growth from the warm-up to the end.
    ///
    /// The baseline is the *largest* reading of the first third of the rounds: the allocator
    /// grows into its working set over the first few rounds, and measuring from the very first
    /// sample would count that as a leak. After the warm-up the number should be flat, and any
    /// growth after it is the only kind worth reporting.
    pub fn memory_growth(&self) -> Option<f64> {
        let (baseline, last) = self.memory_extremes()?;
        Some((last - baseline) as f64 / baseline as f64)
    }

    /// The growth in kilobytes, which is what a 5% threshold means on a small process.
    pub fn memory_growth_kb(&self) -> Option<i64> {
        let (baseline, last) = self.memory_extremes()?;
        Some(last - baseline)
    }

    /// Growth after the warm-up has finished, which is the number a long soak reports.
    ///
    /// The baseline is the largest reading of the middle third: by then the allocator has taken
    /// what it needs, and anything after it is a leak rather than the process settling.
    pub fn steady_growth_kb(&self) -> Option<i64> {
        if self.samples.len() < 6 {
            return None;
        }
        let third = self.samples.len() / 3;
        let baseline = self
            .samples
            .iter()
            .skip(third)
            .take(third)
            .map(|s| s.rss_kb)
            .filter(|kb| *kb > 0)
            .max()?;
        let last = self.samples.last()?.rss_kb;
        (last > 0).then_some(last - baseline)
    }

    fn memory_extremes(&self) -> Option<(i64, i64)> {
        if self.samples.len() < 3 {
            return None;
        }
        let warmup = (self.samples.len() / 3).max(1);
        let baseline = self
            .samples
            .iter()
            .take(warmup)
            .map(|s| s.rss_kb)
            .filter(|kb| *kb > 0)
            .max()?;
        let last = self.samples.last()?.rss_kb;
        if last <= 0 {
            return None;
        }
        Some((baseline, last))
    }

    /// The worst arrival error of the whole soak.
    pub fn worst_us(&self) -> f64 {
        self.samples.iter().map(|s| s.max_us).fold(0.0, f64::max)
    }

    pub fn late_drops(&self) -> u64 {
        self.samples.iter().map(|s| s.late_drops).sum()
    }
}

impl Default for Soak {
    fn default() -> Self {
        Self::new()
    }
}

/// Resident set size in kilobytes, or -1.
#[cfg(target_os = "macos")]
fn rss_kb() -> i64 {
    // `ps` is the portable way to read it without linking a platform crate for one number.
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p"])
        .arg(std::process::id().to_string())
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(-1)
}

#[cfg(target_os = "linux")]
fn rss_kb() -> i64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(-1)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn rss_kb() -> i64 {
    -1
}

/// CPU time used by this process, in seconds.
fn cpu_seconds() -> f64 {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        std::process::Command::new("ps")
            .args(["-o", "time=", "-p"])
            .arg(std::process::id().to_string())
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|text| parse_ps_time(text.trim()))
            .unwrap_or(0.0)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        0.0
    }
}

/// `ps` prints CPU time as `MM:SS`, `HH:MM:SS` or `D-HH:MM:SS`.
fn parse_ps_time(text: &str) -> Option<f64> {
    let (days, rest) = match text.split_once('-') {
        Some((days, rest)) => (days.parse::<f64>().ok()?, rest),
        None => (0.0, text),
    };
    let parts: Vec<f64> = rest
        .split(':')
        .map(|part| part.parse::<f64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let seconds = match parts.as_slice() {
        [minutes, seconds] => minutes * 60.0 + seconds,
        [hours, minutes, seconds] => hours * 3600.0 + minutes * 60.0 + seconds,
        _ => return None,
    };
    Some(days * 86_400.0 + seconds)
}
