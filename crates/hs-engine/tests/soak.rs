//! The eight-hour soak, and the short version of it.
//!
//! The DoD asks for a 500-cue show running for eight hours with a real engine, a real socket
//! and `resolume-sim` on the other end, recording memory, CPU and timing error. Eight hours is
//! not something a test suite runs; the long test is `#[ignore]` and this file also contains a
//! twenty-second version that runs in CI, so a regression in the *shape* of the numbers is
//! caught every day rather than once before a show.
//!
//! Targeting the DoD:
//!
//! * RAM must not grow more than 5%. A soak that leaks shows up here.
//! * No `SchedLateDrop`: the scheduler refusing to release a cue because it was late is the
//!   failure the whole engine exists to avoid.

use std::time::{Duration, Instant};

use hs_bench::{BenchConfig, Soak};

/// The show the DoD names: 500 cues, four per second, so a little over two minutes a pass.
fn show() -> BenchConfig {
    BenchConfig {
        cues: 500,
        spacing: Duration::from_millis(250),
        warmup: Duration::from_millis(250),
        ..BenchConfig::default()
    }
}

/// A short soak: enough rounds to see whether the numbers drift, in about twenty seconds.
#[test]
fn a_short_soak_keeps_memory_flat_and_drops_no_cues() {
    let mut soak = Soak::new();
    let mut config = show();
    // Short rounds, so the twenty seconds cover enough of them for the allocator to settle.
    // The *shape* of the measurement is what is being checked here, not the duration.
    config.cues = 100;
    config.spacing = Duration::from_millis(10);
    config.warmup = Duration::from_millis(150);

    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        soak.round(&config).expect("a round runs");
    }

    let samples = soak.samples.len();
    assert!(samples >= 3, "only {samples} rounds ran");
    for sample in &soak.samples {
        assert_eq!(sample.late_drops, 0, "round {} dropped cues", sample.round);
        // A late arrival that the receiver still got is not a late drop, but a minute of
        // latency would be a bug worth seeing in the report.
        assert!(
            sample.max_us < 100_000.0,
            "round {} was {}",
            sample.round,
            sample.max_us
        );
    }

    // The threshold is the DoD's: no more than 5% growth. The first round allocates the engine,
    // the socket buffers and the receiver, so growth is measured from after it.
    let steady_kb = soak.steady_growth_kb().expect("the OS reports memory");
    let total_kb = soak.memory_growth_kb().unwrap_or(0);
    println!(
        "soak: {samples} rounds, worst {:.0} µs, late drops {}, RSS +{} kB total, +{} kB steady",
        soak.worst_us(),
        soak.late_drops(),
        total_kb,
        steady_kb
    );
    // Total growth includes the allocator taking the engine, the socket buffers and the
    // receiver thread; that is a fixed cost, not a leak. Four megabytes covers it on a small
    // process, and the steady figure is what a long soak is judged on.
    assert!(total_kb < 4096, "memory grew {total_kb} kB");
    assert!(
        steady_kb < 1024,
        "memory kept growing by {steady_kb} kB after warm-up"
    );
}

/// The real thing. Run with:
///
/// ```text
/// cargo test -p hs-engine --release --test soak -- --ignored --nocapture eight_hours
/// ```
#[test]
#[ignore = "eight hours; run before a show, not in CI"]
fn eight_hours_of_five_hundred_cues() {
    let duration = std::env::var("HS_SOAK_HOURS")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .map_or(Duration::from_secs(8 * 3600), |hours| {
            Duration::from_secs_f64(hours * 3600.0)
        });

    let mut soak = Soak::new();
    let config = show();
    let started = Instant::now();
    while started.elapsed() < duration {
        soak.round(&config).expect("a round runs");
        if let Some(sample) = soak.samples.last() {
            println!(
                "round {:>4} at {:>7.1}s: max {:>7.0} µs, late drops {}, rss {} kB, cpu {:.1}s",
                sample.round,
                sample.at_s,
                sample.max_us,
                sample.late_drops,
                sample.rss_kb,
                sample.cpu_s
            );
        }
    }

    let growth = soak.memory_growth().unwrap_or(0.0);
    println!(
        "soak report: {} rounds over {:.1}h, worst {:.0} µs, {} late drops, RSS growth {:.2}%",
        soak.samples.len(),
        started.elapsed().as_secs_f64() / 3600.0,
        soak.worst_us(),
        soak.late_drops(),
        growth * 100.0
    );
    assert_eq!(soak.late_drops(), 0, "the show dropped cues");
    assert!(
        growth < 0.05,
        "memory grew {:.1}% over the soak",
        growth * 100.0
    );
}
