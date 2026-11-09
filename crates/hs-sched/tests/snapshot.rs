//! Snapshot of a 200-cue show: any change in what the scheduler sends shows up in review.

mod common;

use common::*;
use hs_sched::{CueSpec, SchedConfig};

fn show() -> Vec<CueSpec> {
    let mut cues = Vec::new();
    // 100 Triggers every 90 ms.
    for i in 0..100u64 {
        cues.push(trigger(1 + i, 200 + 90 * i64::try_from(i).unwrap()));
    }
    // 60 Pianos, 150 ms each, every 150 ms (back to back on different clips).
    for i in 0..60u64 {
        cues.push(piano(101 + i, 300 + 150 * i64::try_from(i).unwrap(), 150));
    }
    // 20 Floats of 300 ms.
    for i in 0..20u64 {
        cues.push(float(
            161 + i,
            500 + 400 * i64::try_from(i).unwrap(),
            300,
            0.0,
            1.0,
        ));
    }
    // 20 chase Triggers.
    for i in 0..20u64 {
        cues.push(chase_trigger(
            181 + i,
            600 + 450 * i64::try_from(i).unwrap(),
            1000,
        ));
    }
    assert_eq!(cues.len(), 200);
    cues
}

fn dump(rig: &Rig) -> String {
    rig.sent
        .iter()
        .map(|s| {
            let a = &s.action;
            format!(
                "at={:>6.1}ms due={:>6.1}ms cue={:<3} {:<13} {} {:?}",
                s.at.as_nanos() as f64 / 1e6,
                a.due.as_nanos() as f64 / 1e6,
                a.cue.0,
                format!("{:?}", a.kind),
                a.address,
                a.args,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn two_hundred_cue_show_with_a_seek() {
    let config = SchedConfig {
        prefire: ms(12),
        float_hz: 10,
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(show(), config);
    rig.play();
    rig.run(6000, 1); // play through the first six seconds
    rig.seek(2500); // back in time: replays, re-chases, re-releases pianos
    rig.run(3000, 1);
    rig.stop();
    rig.run(50, 1);
    insta::assert_snapshot!(dump(&rig));
}
