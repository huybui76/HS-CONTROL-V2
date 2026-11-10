//! Print timecode conversion fixtures for the Svelte frontend.
//!
//! The UI must convert positions to labels exactly as the core does, or the timeline and
//! the engine disagree by a frame. Instead of reimplementing by eye, this prints a table
//! from the Rust implementation and the frontend test checks against the same file.
//!
//! Regenerate with:
//!   cargo run -q -p hs-timecode --example dump_fixtures -- <file.json>

use std::io::Write;

use hs_timecode::{Fps, ShowTime, Timecode};

fn main() {
    let mut cases = Vec::new();
    let positions_ns: [i64; 12] = [
        0,
        1,
        33_366_667,
        40_000_000,
        999_999_999,
        1_000_000_000,
        1_001_000_000,
        59_999_999_999,
        3_600_000_000_000,
        3_661_234_567_890,
        -1_000_000_000,
        -40_000_001,
    ];
    for fps in Fps::ALL {
        for ns in positions_ns {
            let time = ShowTime::from_nanos(ns);
            let label = Timecode::from_time(time, fps);
            let frame = fps.time_to_frame(time);
            cases.push(format!(
                "{{\"fps\":\"{fps}\",\"ns\":{ns},\"label\":\"{label}\",\"frame\":{frame}}}"
            ));
        }
    }
    let mut frames = Vec::new();
    for fps in Fps::ALL {
        for frame in [
            0i64, 1, 24, 25, 29, 30, 1799, 1800, 17_982, 107_892, -25, -1,
        ] {
            let label = Timecode::from_frame(frame, fps);
            frames.push(format!(
                "{{\"fps\":\"{fps}\",\"frame\":{frame},\"label\":\"{label}\"}}"
            ));
        }
    }
    let text = format!(
        "{{\n  \"positions\": [\n    {}\n  ],\n  \"frames\": [\n    {}\n  ]\n}}\n",
        cases.join(",\n    "),
        frames.join(",\n    ")
    );
    match std::env::args().nth(1) {
        Some(path) => std::fs::write(path, text).expect("write"),
        None => {
            let mut out = std::io::stdout();
            out.write_all(text.as_bytes()).expect("write");
        }
    }
}
