use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use hs_bench::{run, BenchConfig, Report, Spread};

/// Cue timing benchmark: real engine, real UDP on loopback, arrival error at the receiver.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Number of cues.
    #[arg(long, default_value_t = 1000)]
    cues: u32,
    /// Milliseconds between cues.
    #[arg(long, default_value_t = 40)]
    spacing_ms: u64,
    /// Send this many milliseconds before each cue's time.
    #[arg(long, default_value_t = 0)]
    prefire_ms: u64,
    /// Busy-wait this many microseconds before each send.
    #[arg(long, default_value_t = 2000)]
    spin_us: u64,
    /// Do not ask the OS for higher thread priority.
    #[arg(long)]
    no_boost: bool,
    /// Leave the receiver at normal priority (what a real Resolume gets).
    #[arg(long)]
    plain_receiver: bool,
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
    /// Fail (exit 1) when p99 is above this many microseconds.
    #[arg(long, default_value_t = 2000.0)]
    max_p99_us: f64,
    /// Fail (exit 1) when the worst case is above this many microseconds.
    #[arg(long, default_value_t = 5000.0)]
    max_us: f64,
}

fn row(label: &str, v: f64) {
    println!("    {label:<6} {v:>9.1}");
}

fn spread(title: &str, s: &Spread) {
    println!("  {title}");
    row("min", s.min_us);
    row("p50", s.p50_us);
    row("p90", s.p90_us);
    row("p99", s.p99_us);
    row("p99.9", s.p999_us);
    row("max", s.max_us);
    println!("    mean   {:>9.1}   stddev {:.1}", s.mean_us, s.stddev_us);
}

fn print(report: &Report) {
    println!("cues sent       : {}", report.cues);
    println!(
        "received        : {} (lost {}, out of order {})",
        report.received, report.lost, report.out_of_order
    );
    println!("thread priority : {}", report.priority);
    println!(
        "receiver thread : {}",
        if report.receiver_boosted {
            "same priority as the engine"
        } else {
            "normal priority"
        }
    );
    println!("errors in microseconds, positive = late:");
    spread("engine send  (send call returned - due time)", &report.send);
    spread(
        "arrival      (receiver timestamp - cue time)",
        &report.arrival,
    );
    println!(
        "scheduler late drops: {}   stale drops: {}   longest gap between ticks: {:.2} ms",
        report.sched_late_drops, report.stale_drops, report.max_step_gap_ms
    );
}

fn main() -> ExitCode {
    let args = Args::parse();
    let config = BenchConfig {
        cues: args.cues,
        spacing: Duration::from_millis(args.spacing_ms),
        prefire: Duration::from_millis(args.prefire_ms),
        spin: Duration::from_micros(args.spin_us),
        boost_priority: !args.no_boost,
        boost_receiver: !args.plain_receiver,
        ..BenchConfig::default()
    };
    let report = match run(&config) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("benchmark failed: {e:#}");
            return ExitCode::from(2);
        }
    };
    if args.json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(e) => eprintln!("cannot print JSON: {e}"),
        }
    } else {
        print(&report);
    }
    let pass = report.lost == 0
        && report.out_of_order == 0
        && report.arrival.p99_us <= args.max_p99_us
        && report.arrival.max_us <= args.max_us;
    if pass {
        println!(
            "PASS (p99 <= {} us, max <= {} us)",
            args.max_p99_us, args.max_us
        );
        ExitCode::SUCCESS
    } else {
        println!(
            "FAIL (limits: p99 <= {} us, max <= {} us, nothing lost)",
            args.max_p99_us, args.max_us
        );
        ExitCode::FAILURE
    }
}
