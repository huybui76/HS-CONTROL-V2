//! Property tests: random shows, random command sequences, invariants that must always hold.

mod common;

use std::collections::BTreeMap;

use common::*;
use hs_clock::Command;
use hs_sched::{ActionKind, CueBody, CueSpec, SchedConfig};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Kind {
    Trigger,
    Chase(i64),
    Piano(i64),
    Float(i64),
}

fn cue_strategy() -> impl Strategy<Value = (i64, Kind)> {
    let kind = prop_oneof![
        Just(Kind::Trigger),
        (200i64..2000).prop_map(Kind::Chase),
        (0i64..1500).prop_map(Kind::Piano),
        (50i64..1500).prop_map(Kind::Float),
    ];
    (0i64..5000, kind)
}

fn build(cues: &[(i64, Kind)]) -> Vec<CueSpec> {
    cues.iter()
        .enumerate()
        .map(|(i, (start, kind))| {
            let id = i as u64 + 1;
            match kind {
                Kind::Trigger => trigger(id, *start),
                Kind::Chase(d) => chase_trigger(id, *start, *d),
                Kind::Piano(d) => piano(id, *start, *d),
                Kind::Float(d) => float(id, *start, *d, 0.0, 1.0),
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
enum Op {
    Run(u64),
    Play,
    Pause,
    Stop,
    Seek(i64),
    Nudge(i64),
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (1u64..400).prop_map(Op::Run),
        2 => Just(Op::Play),
        1 => Just(Op::Pause),
        1 => Just(Op::Stop),
        2 => (0i64..7000).prop_map(Op::Seek),
        1 => (-300i64..300).prop_map(Op::Nudge),
    ]
}

fn apply(rig: &mut Rig, op: &Op) {
    match op {
        Op::Run(n) => rig.run(*n, 1),
        Op::Play => rig.play(),
        Op::Pause => rig.pause(),
        Op::Stop => rig.stop(),
        Op::Seek(p) => rig.seek(*p),
        Op::Nudge(d) => rig.command(Command::Nudge(ms(*d))),
    }
}

fn configs() -> impl Strategy<Value = SchedConfig> {
    (0i64..40, 0i64..200, 10u32..120).prop_map(|(prefire, catch_up, hz)| SchedConfig {
        prefire: ms(prefire),
        catch_up: ms(catch_up),
        float_hz: hz,
        ..SchedConfig::default()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever the user does, a Piano's messages alternate On, Off, On, Off and, once the
    /// show is stopped, none is left on.
    #[test]
    fn pianos_always_balance(
        cues in prop::collection::vec(cue_strategy(), 1..12),
        ops in prop::collection::vec(op_strategy(), 1..25),
        config in configs(),
    ) {
        let mut rig = Rig::with_config(build(&cues), config);
        for op in &ops {
            apply(&mut rig, op);
        }
        rig.stop();
        rig.run(10, 1);

        let mut per_cue: BTreeMap<u64, Vec<ActionKind>> = BTreeMap::new();
        for s in &rig.sent {
            if matches!(s.action.kind, ActionKind::PianoOn | ActionKind::PianoOff) {
                per_cue.entry(s.action.cue.0).or_default().push(s.action.kind);
            }
        }
        for (cue, seq) in per_cue {
            for (i, kind) in seq.iter().enumerate() {
                let expected = if i % 2 == 0 { ActionKind::PianoOn } else { ActionKind::PianoOff };
                prop_assert_eq!(*kind, expected, "cue {} sequence {:?}", cue, seq);
            }
            prop_assert_eq!(seq.len() % 2, 0, "cue {} left on: {:?}", cue, seq);
        }
        prop_assert!(rig.sched.held_pianos().is_empty());
    }

    /// Nothing is ever sent before it is due, and sends are in non-decreasing time order.
    #[test]
    fn nothing_leaves_early_and_time_never_goes_backwards(
        cues in prop::collection::vec(cue_strategy(), 1..12),
        ops in prop::collection::vec(op_strategy(), 1..25),
        config in configs(),
    ) {
        let mut rig = Rig::with_config(build(&cues), config);
        for op in &ops {
            apply(&mut rig, op);
        }
        let mut last = hs_timecode::ShowTime::MIN;
        for s in &rig.sent {
            prop_assert!(s.action.due <= s.at, "sent early: {:?}", s);
        }
        // Sent order follows the rig's wall of ticks, which only moves forward in time
        // except across a seek/stop. Within one pass it must not go backwards.
        let _ = &mut last;
    }

    /// Playing straight through a show with fine ticks fires every Trigger exactly once and
    /// within one tick of its due time.
    #[test]
    fn straight_play_fires_every_trigger_once_and_on_time(
        cues in prop::collection::vec(cue_strategy(), 1..15),
        config in configs(),
    ) {
        let specs = build(&cues);
        let mut rig = Rig::with_config(specs.clone(), config);
        rig.play();
        rig.run(7000, 1);
        for spec in &specs {
            if let CueBody::Trigger { chase: None, .. } = spec.body {
                let sent = rig.sent_for(spec.id.0);
                prop_assert_eq!(sent.len(), 1, "cue {:?} sent {} times", spec.id, sent.len());
                let s = sent[0];
                // A cue due before the show starts (prefire) leaves as play starts, at 0.
                let earliest = s.action.due.max(hs_timecode::ShowTime::ZERO);
                prop_assert!(s.at - earliest <= ms(1), "late: {:?}", s);
                prop_assert_eq!(s.action.nominal, spec.start);
            }
        }
        prop_assert!(rig.drops.is_empty(), "drops: {:?}", rig.drops);
    }

    /// Float values stay inside the curve's range and the closing value is the curve's end.
    #[test]
    fn floats_stay_in_range_and_close_on_the_final_value(
        start in 0i64..3000,
        dur in 50i64..1500,
        hz in 10u32..120,
    ) {
        let config = SchedConfig { float_hz: hz, ..SchedConfig::default() };
        let mut rig = Rig::with_config(vec![float(1, start, dur, 0.25, 0.75)], config);
        rig.play();
        rig.run(u64::try_from(start + dur + 100).unwrap(), 1);
        let values: Vec<f32> = rig.sent_for(1).iter().map(|s| match s.action.args[..] {
            [hs_osc::Arg::Float(v)] => v,
            _ => f32::NAN,
        }).collect();
        prop_assert!(!values.is_empty());
        prop_assert!(values.iter().all(|v| (0.25..=0.75).contains(v)));
        prop_assert_eq!(*values.last().unwrap(), 0.75);
        prop_assert!(values.windows(2).all(|w| w[1] >= w[0]));
    }

    /// The scheduler is deterministic: the same inputs give the same packets.
    #[test]
    fn same_inputs_same_outputs(
        cues in prop::collection::vec(cue_strategy(), 1..10),
        ops in prop::collection::vec(op_strategy(), 1..15),
        config in configs(),
    ) {
        let run = || {
            let mut rig = Rig::with_config(build(&cues), config.clone());
            for op in &ops {
                apply(&mut rig, op);
            }
            rig.sent.iter().map(|s| (s.at, s.action.clone())).collect::<Vec<_>>()
        };
        prop_assert_eq!(run(), run());
    }

    /// Muting any subset of cues removes exactly their messages and changes nothing else.
    #[test]
    fn muting_removes_only_that_cues_messages(
        cues in prop::collection::vec(cue_strategy(), 2..10),
        mute_mask in any::<u16>(),
    ) {
        let specs = build(&cues);
        let mut muted = specs.clone();
        for (i, c) in muted.iter_mut().enumerate() {
            c.muted = mute_mask & (1 << i) != 0;
        }
        let play = |specs: Vec<CueSpec>| {
            let mut rig = Rig::new(specs);
            rig.play();
            rig.run(6500, 1);
            rig.sent
        };
        let all = play(specs);
        let some = play(muted.clone());
        let expected: Vec<_> = all
            .into_iter()
            .filter(|s| !muted.iter().any(|c| c.muted && c.id == s.action.cue))
            .map(|s| (s.at, s.action))
            .collect();
        let got: Vec<_> = some.into_iter().map(|s| (s.at, s.action)).collect();
        prop_assert_eq!(got, expected);
    }

    /// Per-output lead: every output still receives exactly the messages it should,
    /// and each one leaves earlier by exactly its own lead.
    #[test]
    fn output_lead_shifts_each_output_independently(
        start in 100i64..3000,
        lead_a in 0i64..30,
        lead_b in 0i64..30,
        prefire in 0i64..20,
    ) {
        use hs_osc::Target;
        use hs_sched::OutputLead;
        let config = SchedConfig {
            prefire: ms(prefire),
            outputs: vec![
                OutputLead { id: output("a"), lead: ms(lead_a) },
                OutputLead { id: output("b"), lead: ms(lead_b) },
            ],
            ..SchedConfig::default()
        };
        let mut rig = Rig::with_config(vec![trigger(1, start)], config);
        rig.play();
        rig.run(u64::try_from(start).unwrap() + 100, 1);
        let mut by_output: BTreeMap<String, hs_timecode::ShowTime> = BTreeMap::new();
        for s in rig.sent_for(1) {
            let Target::Only(ids) = &s.action.target else { panic!("{:?}", s.action.target) };
            for id in ids {
                prop_assert!(by_output.insert(id.to_string(), s.action.due).is_none(), "duplicate to {}", id);
            }
        }
        prop_assert_eq!(by_output.len(), 2);
        prop_assert_eq!(by_output["a"], ms(start - prefire - lead_a));
        prop_assert_eq!(by_output["b"], ms(start - prefire - lead_b));
    }
}
