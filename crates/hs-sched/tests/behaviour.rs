//! Scheduler behaviour: every mode against play, seek, jump, stop and stalls.

mod common;

use common::*;
use hs_clock::Command;
use hs_osc::{Arg, Target};
use hs_sched::{
    ActionKind, CompileError, CompiledShow, ConfigError, CueBody, CueId, Interp, Keyframe,
    OutputLead, SchedConfig, Scheduler,
};
use hs_timecode::ShowTime;

fn floats(rig: &Rig, id: u64) -> Vec<f32> {
    rig.sent_for(id)
        .iter()
        .map(|s| match s.action.args[..] {
            [Arg::Float(v)] => v,
            ref other => panic!("not a float: {other:?}"),
        })
        .collect()
}

// ------------------------------------------------------------------ Trigger

#[test]
fn a_trigger_fires_once_at_its_time() {
    let mut rig = Rig::new(vec![trigger(1, 500)]);
    rig.play();
    rig.run(1000, 1);
    let sent = rig.sent_for(1);
    assert_eq!(sent.len(), 1);
    let s = sent[0];
    assert_eq!(s.action.kind, ActionKind::Trigger);
    assert_eq!(s.action.args, vec![Arg::Int(1)]);
    assert_eq!(s.action.address, clip_addr(1));
    assert_eq!(s.action.target, Target::All);
    assert_eq!(s.action.nominal, ms(500));
    assert_eq!(s.action.due, ms(500));
    assert_eq!(
        s.at,
        ms(500),
        "sent on the first tick at or after its due time"
    );
}

#[test]
fn a_trigger_at_zero_fires_when_play_starts() {
    let mut rig = Rig::new(vec![trigger(1, 0)]);
    rig.play();
    rig.run(10, 1);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn prefire_moves_the_due_time_earlier() {
    let config = SchedConfig {
        prefire: ms(30),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![trigger(1, 500)], config);
    rig.play();
    rig.run(600, 1);
    let s = rig.sent_for(1)[0];
    assert_eq!(s.action.due, ms(470));
    assert_eq!(s.at, ms(470));
    assert_eq!(s.action.nominal, ms(500));
}

#[test]
fn a_prefired_trigger_near_zero_is_sent_immediately() {
    let config = SchedConfig {
        prefire: ms(30),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![trigger(1, 10)], config);
    rig.play();
    rig.run(50, 1);
    let s = rig.sent_for(1);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].action.due, ms(-20), "due before the start of the show");
    assert_eq!(s[0].at, ShowTime::ZERO);
}

#[test]
fn per_output_lead_splits_one_cue_into_one_action_per_lead() {
    let config = SchedConfig {
        prefire: ms(10),
        outputs: vec![
            OutputLead {
                id: output("a"),
                lead: ms(0),
            },
            OutputLead {
                id: output("b"),
                lead: ms(20),
            },
            OutputLead {
                id: output("c"),
                lead: ms(20),
            },
        ],
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![trigger(1, 500)], config);
    rig.play();
    rig.run(600, 1);
    let sent = rig.sent_for(1);
    assert_eq!(sent.len(), 2);
    // b and c share a lead: one packet, sent first (due 470).
    assert_eq!(sent[0].action.due, ms(470));
    assert_eq!(
        sent[0].action.target,
        Target::Only(vec![output("b"), output("c")])
    );
    assert_eq!(sent[1].action.due, ms(490));
    assert_eq!(sent[1].action.target, Target::Only(vec![output("a")]));
}

#[test]
fn a_targeted_cue_only_involves_its_outputs() {
    let config = SchedConfig {
        outputs: vec![
            OutputLead {
                id: output("a"),
                lead: ms(0),
            },
            OutputLead {
                id: output("b"),
                lead: ms(15),
            },
        ],
        ..SchedConfig::default()
    };
    let mut cue = trigger(1, 500);
    cue.target = Target::Only(vec![output("b"), output("ghost")]);
    let mut rig = Rig::with_config(vec![cue], config);
    rig.play();
    rig.run(600, 1);
    let sent = rig.sent_for(1);
    assert_eq!(
        sent.len(),
        2,
        "b (lead 15) and the unknown id (lead 0) are separate groups"
    );
    assert_eq!(sent[0].action.target, Target::Only(vec![output("b")]));
    assert_eq!(sent[0].action.due, ms(485));
    assert_eq!(sent[1].action.target, Target::Only(vec![output("ghost")]));
}

#[test]
fn muted_cues_never_send() {
    let mut cues = vec![
        trigger(1, 100),
        piano(2, 100, 200),
        float(3, 100, 200, 0.0, 1.0),
    ];
    for c in &mut cues {
        c.muted = true;
    }
    let mut rig = Rig::new(cues);
    assert!(rig.show.is_empty());
    rig.play();
    rig.run(500, 1);
    rig.seek(150);
    rig.run(500, 1);
    assert!(rig.sent.is_empty());
}

#[test]
fn play_from_the_start_fires_everything_in_order() {
    let mut rig = Rig::new(vec![trigger(3, 300), trigger(1, 100), trigger(2, 200)]);
    rig.play();
    rig.run(500, 1);
    let order: Vec<_> = rig.sent.iter().map(|s| s.action.cue).collect();
    assert_eq!(order, [CueId(1), CueId(2), CueId(3)]);
}

#[test]
fn simultaneous_cues_keep_a_stable_order_by_id() {
    let mut rig = Rig::new(vec![trigger(5, 100), trigger(2, 100), trigger(9, 100)]);
    rig.play();
    rig.run(200, 1);
    let order: Vec<_> = rig.sent.iter().map(|s| s.action.cue.0).collect();
    assert_eq!(order, [2, 5, 9]);
}

// --------------------------------------------------------- seek / jump / stop

#[test]
fn seeking_forward_skips_cues_and_seeking_back_replays_them() {
    let mut rig = Rig::new(vec![trigger(1, 100), trigger(2, 1000), trigger(3, 2000)]);
    rig.play();
    rig.run(200, 1);
    assert_eq!(rig.take().len(), 1);

    rig.seek(1500); // skips cue 2 (400 ms before the playhead, beyond catch_up)
    rig.run(10, 1);
    assert!(
        rig.sent.is_empty(),
        "skipped cues stay silent: {:?}",
        rig.sent
    );

    rig.run(600, 1);
    assert_eq!(rig.kinds_for(3), [ActionKind::Trigger]);
    rig.take();

    rig.seek(50); // back before everything: all fire again
    rig.run(2500, 1);
    let ids: Vec<_> = rig.sent.iter().map(|s| s.action.cue.0).collect();
    assert_eq!(ids, [1, 2, 3]);
}

#[test]
fn seeking_just_after_a_trigger_still_fires_it_within_catch_up() {
    let mut rig = Rig::new(vec![trigger(1, 1000)]);
    rig.play();
    rig.seek(1060); // 60 ms after the cue, catch_up is 100 ms
    assert_eq!(rig.kinds_for(1), [ActionKind::Trigger]);
    assert_eq!(rig.sent_for(1)[0].at, ms(1060), "sent immediately");
    assert_eq!(rig.sent_for(1)[0].action.nominal, ms(1000));
}

#[test]
fn seeking_beyond_catch_up_does_not_fire() {
    let mut rig = Rig::new(vec![trigger(1, 1000)]);
    rig.play();
    rig.seek(1101);
    rig.run(500, 1);
    assert!(rig.sent.is_empty());
}

#[test]
fn catch_up_is_inclusive_at_the_boundary() {
    let mut rig = Rig::new(vec![trigger(1, 1000)]);
    rig.play();
    rig.seek(1100);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn seeking_while_stopped_sends_nothing_until_play() {
    let mut rig = Rig::new(vec![trigger(1, 1000), piano(2, 900, 500)]);
    rig.seek(1050);
    rig.run(100, 1);
    assert!(rig.sent.is_empty());
    rig.play();
    assert_eq!(rig.kinds_for(2), [ActionKind::PianoOn]);
    assert_eq!(rig.kinds_for(1), [ActionKind::Trigger]);
}

#[test]
fn a_trigger_does_not_repeat_when_pausing_and_resuming() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(150, 1);
    assert_eq!(rig.sent_for(1).len(), 1);
    rig.pause();
    rig.run(500, 1);
    rig.play();
    rig.run(100, 1);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn pausing_just_before_a_cue_does_not_lose_it() {
    let config = SchedConfig {
        prefire: ms(20),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![trigger(1, 500)], config);
    rig.play();
    rig.run(478, 1); // lookahead released it (due 480) but it has not left yet
    assert!(rig.sent.is_empty());
    rig.pause();
    rig.run(1000, 1);
    rig.play();
    rig.run(100, 1);
    assert_eq!(
        rig.sent_for(1).len(),
        1,
        "the unsent cue must come back after the pause"
    );
}

#[test]
fn stop_returns_to_zero_and_a_new_play_starts_a_fresh_run() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(200, 1);
    assert_eq!(rig.take().len(), 1);
    rig.stop();
    assert_eq!(rig.position(), ShowTime::ZERO);
    rig.play();
    rig.run(200, 1);
    assert_eq!(rig.sent_for(1).len(), 1, "fires again after a stop");
}

#[test]
fn jumping_to_another_folder_forgets_what_fired() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(200, 1);
    assert_eq!(rig.take().len(), 1);
    // The engine switches the compiled show when the folder changes.
    let other = CompiledShow::compile(2, 1, vec![trigger(1, 100)]).unwrap();
    rig.jump_to_show("B", 0, other);
    rig.run(200, 1);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn nudging_by_a_frame_does_not_refire_earlier_cues() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(150, 1);
    assert_eq!(rig.take().len(), 1);
    rig.command(Command::Nudge(ms(40)));
    rig.run(10, 1);
    assert!(rig.sent.is_empty());
}

// ------------------------------------------------------------------- stalls

#[test]
fn a_short_stall_still_fires_a_trigger() {
    let mut rig = Rig::new(vec![trigger(1, 500)]);
    rig.play();
    rig.run(499, 1);
    rig.run(50, 50); // one tick 49 ms late
    let s = rig.sent_for(1);
    assert_eq!(s.len(), 1);
    assert!(rig.drops.is_empty());
    assert_eq!(s[0].at, ms(549));
}

#[test]
fn a_long_stall_drops_the_trigger_and_reports_it() {
    let mut rig = Rig::new(vec![trigger(1, 500), trigger(2, 520)]);
    rig.play();
    rig.run(490, 1); // lookahead is 5 ms, so nothing is released yet
    rig.run(89, 89); // the tick comes at 579: cue 1 is 79 ms late, cue 2 is 59 ms late
    assert!(rig.sent.is_empty());
    let drops: Vec<_> = rig.drops.iter().map(|d| (d.cue.0, d.late_by)).collect();
    assert_eq!(drops, [(1, ms(79)), (2, ms(59))]);
}

#[test]
fn the_late_limit_is_inclusive() {
    let mut rig = Rig::new(vec![trigger(1, 500)]);
    rig.play();
    rig.run(490, 1);
    rig.run(60, 60); // 550: exactly 50 ms late
    assert_eq!(rig.sent_for(1).len(), 1);
    assert!(rig.drops.is_empty());
}

#[test]
fn after_a_stall_later_cues_still_fire_on_time() {
    let mut rig = Rig::new(vec![trigger(1, 500), trigger(2, 800)]);
    rig.play();
    rig.run(490, 1);
    rig.run(129, 129); // 619: cue 1 is 119 ms late
    rig.run(400, 1);
    assert_eq!(rig.kinds_for(1), []);
    assert_eq!(rig.kinds_for(2), [ActionKind::Trigger]);
    assert_eq!(rig.sent_for(2)[0].at, ms(800));
}

#[test]
fn lateness_ignores_prefire() {
    // Due at 480, released with the tick at 480: not late even though the cue time is 500.
    let config = SchedConfig {
        prefire: ms(20),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![trigger(1, 500)], config);
    rig.play();
    rig.run(470, 1); // lookahead + prefire = 25 ms: cue 500 is not released yet
    rig.run(64, 64); // tick at 534: 54 ms past the due time of 480
    assert!(rig.sent.is_empty());
    assert_eq!(rig.drops.len(), 1);
    assert_eq!(rig.drops[0].late_by, ms(54));
}

// -------------------------------------------------------------------- Piano

#[test]
fn a_piano_sends_on_then_off() {
    let mut rig = Rig::new(vec![piano(1, 100, 300)]);
    rig.play();
    rig.run(500, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    assert_eq!(rig.args_for(1), [vec![Arg::Int(1)], vec![Arg::Int(0)]]);
    let at: Vec<_> = rig.sent_for(1).iter().map(|s| s.at).collect();
    assert_eq!(at, [ms(100), ms(400)]);
    assert!(rig.sched.held_pianos().is_empty());
}

#[test]
fn seeking_into_a_piano_turns_it_on_and_it_ends_normally() {
    let mut rig = Rig::new(vec![piano(1, 100, 300)]);
    rig.play();
    rig.seek(250);
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOn]);
    assert_eq!(rig.sent_for(1)[0].at, ms(250));
    rig.run(300, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    assert_eq!(rig.sent_for(1)[1].at, ms(400));
}

#[test]
fn seeking_out_of_a_piano_turns_it_off() {
    let mut rig = Rig::new(vec![piano(1, 100, 300)]);
    rig.play();
    rig.run(200, 1);
    rig.take();
    rig.seek(1000);
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOff]);
    assert!(rig.sched.held_pianos().is_empty());
    rig.run(500, 1);
    assert_eq!(
        rig.sent_for(1).len(),
        1,
        "no second off when its end passes"
    );
}

#[test]
fn seeking_within_the_same_piano_sends_nothing() {
    let mut rig = Rig::new(vec![piano(1, 100, 1000)]);
    rig.play();
    rig.run(200, 1);
    rig.take();
    rig.seek(600);
    assert!(
        rig.sent.is_empty(),
        "still on, nothing to change: {:?}",
        rig.sent
    );
    assert_eq!(rig.sched.held_pianos(), [CueId(1)]);
}

#[test]
fn stop_releases_a_held_piano() {
    let mut rig = Rig::new(vec![piano(1, 100, 1000)]);
    rig.play();
    rig.run(300, 1);
    rig.take();
    rig.stop();
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOff]);
    assert!(rig.sched.held_pianos().is_empty());
}

#[test]
fn stop_can_leave_pianos_on_when_configured() {
    let config = SchedConfig {
        release_pianos_on_stop: false,
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![piano(1, 100, 1000)], config);
    rig.play();
    rig.run(300, 1);
    rig.take();
    rig.stop();
    assert!(rig.sent.is_empty());
    assert_eq!(rig.sched.held_pianos(), [CueId(1)]);
}

#[test]
fn pause_keeps_a_piano_on_and_resume_does_not_repeat_it() {
    let mut rig = Rig::new(vec![piano(1, 100, 1000)]);
    rig.play();
    rig.run(300, 1);
    rig.take();
    rig.pause();
    rig.run(500, 1);
    rig.play();
    rig.run(10, 1);
    assert!(rig.sent.is_empty());
    rig.run(1000, 1);
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOff]);
}

#[test]
fn back_to_back_pianos_on_the_same_address_release_before_they_retrigger() {
    let mut a = piano(1, 0, 200);
    let mut b = piano(2, 200, 200);
    b.address = a.address.clone();
    a.body = CueBody::Piano {
        on: vec![Arg::Int(1)],
        off: vec![Arg::Int(0)],
    };
    let mut rig = Rig::new(vec![a, b]);
    rig.play();
    rig.run(500, 1);
    let order: Vec<_> = rig
        .sent
        .iter()
        .map(|s| (s.action.cue.0, s.action.kind))
        .collect();
    assert_eq!(
        order,
        [
            (1, ActionKind::PianoOn),
            (1, ActionKind::PianoOff),
            (2, ActionKind::PianoOn),
            (2, ActionKind::PianoOff),
        ]
    );
}

#[test]
fn a_zero_length_piano_is_on_then_off() {
    let mut rig = Rig::new(vec![piano(1, 100, 0)]);
    rig.play();
    rig.run(200, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
}

#[test]
fn pausing_just_before_a_piano_does_not_leave_a_phantom_on() {
    let config = SchedConfig {
        prefire: ms(20),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![piano(1, 500, 200)], config);
    rig.play();
    rig.run(478, 1); // released, due at 480, not sent
    assert!(rig.sent.is_empty());
    rig.stop(); // would send "off" for a piano that never turned on
    assert!(rig.sent.is_empty(), "off without on: {:?}", rig.sent);
    assert!(rig.sched.held_pianos().is_empty());
}

#[test]
fn a_piano_is_never_dropped_for_being_late() {
    let mut rig = Rig::new(vec![piano(1, 500, 200)]);
    rig.play();
    rig.run(490, 1);
    rig.run(309, 309); // far later than max_late
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    assert!(rig.drops.is_empty());
}

#[test]
fn release_all_switches_everything_off_at_once() {
    let mut rig = Rig::new(vec![piano(1, 0, 1000), piano(2, 0, 1000)]);
    rig.play();
    rig.run(100, 1);
    rig.take();
    let out = rig.sched.release_all(rig.position());
    assert_eq!(out.actions.len(), 2);
    assert!(rig.sched.held_pianos().is_empty());
}

// -------------------------------------------------------------------- Float

#[test]
fn a_float_follows_its_curve_at_the_configured_rate() {
    let config = SchedConfig {
        float_hz: 50,
        ..SchedConfig::default()
    }; // every 20 ms
    let mut rig = Rig::with_config(vec![float(1, 100, 1000, 0.0, 1.0)], config);
    rig.play();
    rig.run(1500, 1);
    let v = floats(&rig, 1);
    // Samples at 0, 20, ... 980 ms of the cue = 50, plus the closing value at the end.
    assert_eq!(v.len(), 51);
    assert_eq!(v[0], 0.0);
    assert!((v[25] - 0.5).abs() < 1e-5, "{}", v[25]);
    assert_eq!(*v.last().unwrap(), 1.0);
    assert!(v.windows(2).all(|w| w[1] > w[0]));
    let at: Vec<_> = rig.sent_for(1).iter().map(|s| s.at.as_nanos()).collect();
    assert_eq!(at[0], ms(100).as_nanos());
    assert_eq!(at[1], ms(120).as_nanos());
    assert_eq!(*at.last().unwrap(), ms(1100).as_nanos());
}

#[test]
fn a_flat_float_sends_only_when_the_value_changes() {
    let mut rig = Rig::new(vec![float(1, 0, 1000, 0.5, 0.5)]);
    rig.play();
    rig.run(1200, 1);
    assert_eq!(floats(&rig, 1), [0.5], "one value, nothing repeated");
}

#[test]
fn float_epsilon_suppresses_tiny_changes() {
    let config = SchedConfig {
        float_epsilon: 0.05,
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![float(1, 0, 1000, 0.0, 1.0)], config);
    rig.play();
    rig.run(1200, 1);
    let v = floats(&rig, 1);
    assert!(v.len() < 25, "{} values", v.len());
    assert!(v
        .windows(2)
        .all(|w| (w[1] - w[0]).abs() > 0.05 || w[1] == 1.0));
    assert_eq!(*v.last().unwrap(), 1.0, "the closing value ignores epsilon");
}

#[test]
fn seeking_into_a_float_sends_its_current_value_then_continues() {
    let mut rig = Rig::new(vec![float(1, 100, 1000, 0.0, 1.0)]);
    rig.play();
    rig.seek(600); // halfway
    let v = floats(&rig, 1);
    assert_eq!(v.len(), 1);
    assert!((v[0] - 0.5).abs() < 1e-5);
    assert_eq!(rig.sent_for(1)[0].at, ms(600));
    rig.run(600, 1);
    let v = floats(&rig, 1);
    assert!(v.len() > 10);
    assert_eq!(*v.last().unwrap(), 1.0);
    assert!(v.windows(2).all(|w| w[1] >= w[0]));
}

#[test]
fn seeking_out_of_a_float_stops_it_without_a_closing_value() {
    let mut rig = Rig::new(vec![float(1, 100, 1000, 0.0, 1.0)]);
    rig.play();
    rig.run(500, 1);
    rig.take();
    rig.seek(3000);
    rig.run(500, 1);
    assert!(rig.sent.is_empty());
}

#[test]
fn a_stall_skips_old_float_samples_and_sends_the_newest() {
    let mut rig = Rig::new(vec![float(1, 0, 10_000, 0.0, 1.0)]);
    rig.play();
    rig.run(100, 1);
    rig.take();
    rig.run(3000, 3000); // one huge tick
    let v = floats(&rig, 1);
    assert!(v.len() <= 121, "{} samples", v.len());
    assert!(
        (v.last().unwrap() - 0.31).abs() < 0.02,
        "{}",
        v.last().unwrap()
    );
}

#[test]
fn float_hold_and_ease_are_respected() {
    let mut cue = float(1, 0, 1000, 0.0, 1.0);
    cue.body = CueBody::Float {
        keys: vec![
            Keyframe {
                at: ShowTime::ZERO,
                value: 0.0,
            },
            Keyframe {
                at: ms(500),
                value: 1.0,
            },
            Keyframe {
                at: ms(1000),
                value: 0.0,
            },
        ],
        interp: Interp::Hold,
    };
    let mut rig = Rig::new(vec![cue]);
    rig.play();
    rig.run(1200, 1);
    let v = floats(&rig, 1);
    assert_eq!(v, [0.0, 1.0, 0.0], "a stepped curve sends only its steps");
}

// ------------------------------------------------------------------- Chase

#[test]
fn a_chase_trigger_fires_normally_when_played_through() {
    let mut rig = Rig::new(vec![chase_trigger(1, 500, 2000)]);
    rig.play();
    rig.run(600, 1);
    assert_eq!(rig.kinds_for(1), [ActionKind::Trigger]);
}

#[test]
fn seeking_into_a_chase_clip_connects_it_and_positions_it() {
    let mut rig = Rig::new(vec![chase_trigger(1, 1000, 2000)]);
    rig.play();
    rig.seek(1500); // a quarter of the way through a 2 s clip
    let sent = rig.sent_for(1);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].action.kind, ActionKind::ChaseConnect);
    assert_eq!(sent[0].action.address, clip_addr(1));
    assert_eq!(sent[1].action.kind, ActionKind::ChasePosition);
    assert_eq!(
        sent[1].action.address,
        "/composition/layers/1/clips/1/transport/position"
    );
    match sent[1].action.args[..] {
        [Arg::Float(f)] => assert!((f - 0.25).abs() < 1e-6, "{f}"),
        ref other => panic!("{other:?}"),
    }
    assert!(sent.iter().all(|s| s.at == ms(1500)));
}

#[test]
fn a_chase_clip_that_has_finished_sends_nothing() {
    let mut rig = Rig::new(vec![chase_trigger(1, 1000, 2000)]);
    rig.play();
    rig.seek(3000);
    rig.run(100, 1);
    assert!(rig.sent.is_empty());
}

#[test]
fn a_chase_clip_is_chased_only_once_per_seek() {
    let mut rig = Rig::new(vec![chase_trigger(1, 1000, 2000)]);
    rig.play();
    rig.seek(1500);
    rig.take();
    rig.run(500, 1);
    assert!(rig.sent.is_empty());
}

#[test]
fn a_custom_position_template_is_used() {
    let config = SchedConfig {
        position_template: "/x/{layer}/{clip}/pos".into(),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![chase_trigger(1, 1000, 2000)], config);
    rig.play();
    rig.seek(1500);
    assert_eq!(rig.sent_for(1)[1].action.address, "/x/1/1/pos");
}

#[test]
fn a_late_chase_trigger_joins_the_running_clip_instead_of_being_dropped() {
    let mut rig = Rig::new(vec![chase_trigger(1, 500, 2000)]);
    rig.play();
    rig.run(490, 1);
    rig.run(209, 209); // 699: 199 ms late
    let kinds = rig.kinds_for(1);
    assert_eq!(kinds, [ActionKind::ChaseConnect, ActionKind::ChasePosition]);
    assert!(rig.drops.is_empty());
}

// ------------------------------------------------------------ compile errors

fn compile(cues: Vec<hs_sched::CueSpec>) -> Result<CompiledShow, CompileError> {
    CompiledShow::compile(1, 1, cues)
}

#[test]
fn compile_rejects_bad_cues() {
    assert_eq!(
        compile(vec![trigger(1, 0), trigger(1, 5)]).unwrap_err(),
        CompileError::DuplicateCue(CueId(1))
    );

    let mut c = trigger(1, 0);
    c.start = ms(-1);
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::NegativeStart(CueId(1))
    );

    let mut c = trigger(1, 0);
    c.dur = ms(-1);
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::NegativeDuration(CueId(1))
    );

    let mut c = trigger(1, 0);
    c.dur = ShowTime::MAX;
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::EndOverflow(CueId(1))
    );

    let mut c = trigger(1, 0);
    c.address = "no-slash".into();
    assert!(matches!(
        compile(vec![c]).unwrap_err(),
        CompileError::BadAddress { .. }
    ));

    let mut c = float(1, 0, 100, 0.0, 1.0);
    c.body = CueBody::Float {
        keys: vec![],
        interp: Interp::Linear,
    };
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::EmptyCurve(CueId(1))
    );

    let mut c = float(1, 0, 100, 0.0, f32::NAN);
    assert_eq!(
        compile(vec![c.clone()]).unwrap_err(),
        CompileError::NonFiniteKeyframe(CueId(1))
    );
    c.body = CueBody::Float {
        keys: vec![Keyframe {
            at: ms(200),
            value: 0.0,
        }],
        interp: Interp::Linear,
    };
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::KeyframeOutOfRange(CueId(1))
    );

    let mut c = chase_trigger(1, 0, 1000);
    c.address = "/composition/layers/2/video/opacity".into();
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::ChaseNeedsClipConnect(CueId(1))
    );

    let mut c = chase_trigger(1, 0, 1000);
    c.body = CueBody::Trigger {
        args: vec![],
        chase: Some(hs_sched::ChaseSpec {
            video_duration: ShowTime::ZERO,
        }),
    };
    assert_eq!(
        compile(vec![c]).unwrap_err(),
        CompileError::ChaseDuration(CueId(1))
    );
}

#[test]
fn compile_errors_have_readable_messages() {
    assert!(CompileError::DuplicateCue(CueId(7))
        .to_string()
        .contains("twice"));
}

#[test]
fn compile_sorts_cues_and_float_keys() {
    let mut f = float(2, 50, 1000, 0.0, 1.0);
    f.body = CueBody::Float {
        keys: vec![
            Keyframe {
                at: ms(1000),
                value: 1.0,
            },
            Keyframe {
                at: ms(0),
                value: 0.0,
            },
        ],
        interp: Interp::Linear,
    };
    let show = compile(vec![trigger(3, 900), f, trigger(1, 10)]).unwrap();
    assert_eq!(show.len(), 3);
    assert!(!show.is_empty());
    assert_eq!((show.folder(), show.revision()), (1, 1));
    let mut rig = Rig::new(vec![]);
    rig.show = show;
    rig.play();
    rig.run(1200, 1);
    let first = rig.sent[0].action.cue;
    assert_eq!(first, CueId(1));
}

// -------------------------------------------------------------- config checks

#[test]
fn config_validation() {
    let ok = SchedConfig::default();
    assert!(ok.validate().is_ok());
    assert!(Scheduler::new(ok.clone()).is_ok());

    let bad = |f: fn(&mut SchedConfig)| {
        let mut c = SchedConfig::default();
        f(&mut c);
        Scheduler::new(c).map(|_| ()).unwrap_err()
    };
    assert_eq!(
        bad(|c| c.prefire = ms(-1)),
        ConfigError::Negative("prefire")
    );
    assert_eq!(
        bad(|c| c.catch_up = ms(-1)),
        ConfigError::Negative("catch_up")
    );
    assert_eq!(
        bad(|c| c.max_late = ms(-1)),
        ConfigError::Negative("max_late")
    );
    assert_eq!(
        bad(|c| c.strict_tol = ms(-1)),
        ConfigError::Negative("strict_tol")
    );
    assert_eq!(
        bad(|c| c.lookahead = ms(-1)),
        ConfigError::Negative("lookahead")
    );
    assert_eq!(bad(|c| c.float_hz = 0), ConfigError::FloatHz(0));
    assert_eq!(bad(|c| c.float_hz = 1001), ConfigError::FloatHz(1001));
    assert_eq!(
        bad(|c| c.float_epsilon = f32::NAN),
        ConfigError::FloatEpsilon
    );
    assert_eq!(bad(|c| c.float_epsilon = -1.0), ConfigError::FloatEpsilon);
    assert_eq!(
        bad(|c| c.position_template = "/x/{layer}".into()),
        ConfigError::PositionTemplate
    );
    assert_eq!(
        bad(|c| {
            c.outputs = vec![
                OutputLead {
                    id: output("a"),
                    lead: ms(0),
                },
                OutputLead {
                    id: output("a"),
                    lead: ms(5),
                },
            ]
        }),
        ConfigError::DuplicateOutput("a".into())
    );
    assert!(ConfigError::FloatHz(0)
        .to_string()
        .contains("between 1 and 1000"));
}

#[test]
fn a_bad_config_update_is_refused_and_the_old_one_stays() {
    let mut s = Scheduler::new(SchedConfig::default()).unwrap();
    let bad = SchedConfig {
        float_hz: 0,
        ..SchedConfig::default()
    };
    assert!(s.set_config(bad).is_err());
    assert_eq!(s.config().float_hz, 60);
    assert!(s
        .set_config(SchedConfig {
            float_hz: 30,
            ..SchedConfig::default()
        })
        .is_ok());
    assert_eq!(s.config().float_hz, 30);
}

#[test]
fn editing_the_show_while_playing_switches_off_a_removed_piano() {
    let mut rig = Rig::new(vec![piano(1, 0, 5000)]);
    rig.play();
    rig.run(100, 1);
    rig.take();
    rig.show = CompiledShow::compile(1, 2, vec![]).unwrap(); // same folder, cue deleted
    rig.run(10, 1);
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOff]);
    assert!(rig.sched.held_pianos().is_empty());
}

#[test]
fn editing_the_show_while_playing_does_not_refire_anything() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(200, 1);
    rig.take();
    rig.show = CompiledShow::compile(1, 2, vec![trigger(1, 100), trigger(2, 300)]).unwrap();
    rig.run(500, 1);
    assert_eq!(rig.kinds_for(1), []);
    assert_eq!(rig.kinds_for(2), [ActionKind::Trigger]);
}

#[test]
fn nudging_back_then_forward_over_a_cue_does_not_double_fire_it() {
    let mut rig = Rig::new(vec![trigger(1, 100)]);
    rig.play();
    rig.run(150, 1);
    assert_eq!(rig.take().len(), 1);
    rig.command(Command::Nudge(ms(-20))); // still after the cue
    rig.command(Command::Nudge(ms(20)));
    rig.run(10, 1);
    assert!(rig.sent.is_empty());
    // Going back before the cue and playing over it fires it again.
    rig.seek(50);
    rig.run(100, 1);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn seeking_exactly_onto_a_cue_start_fires_it_again() {
    let mut rig = Rig::new(vec![trigger(1, 1000)]);
    rig.play();
    rig.run(1100, 1);
    assert_eq!(rig.take().len(), 1);
    rig.seek(1000);
    assert_eq!(rig.sent_for(1).len(), 1);
}

#[test]
fn only_triggers_are_droppable_when_late() {
    let mut rig = Rig::new(vec![
        trigger(1, 0),
        piano(2, 0, 100),
        float(3, 0, 100, 0.0, 1.0),
    ]);
    rig.play();
    rig.run(10, 1);
    for s in &rig.sent {
        let droppable = s.action.droppable_when_late();
        assert_eq!(
            droppable,
            s.action.kind == ActionKind::Trigger,
            "{:?}",
            s.action.kind
        );
    }
}

/// Found by a property test: the lookahead had already released the piano's "off" (due
/// 2135) when stop discarded it, leaving the piano on at the receiver.
#[test]
fn stop_after_the_off_was_released_but_not_sent_still_switches_the_piano_off() {
    let config = SchedConfig {
        prefire: ms(31),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![piano(1, 1915, 251)], config);
    rig.play();
    rig.seek(2130);
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOn]);
    rig.stop();
    rig.run(10, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    assert!(rig.sched.held_pianos().is_empty());
}

#[test]
fn pausing_before_a_released_off_keeps_the_piano_on_until_resume() {
    let config = SchedConfig {
        prefire: ms(31),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![piano(1, 1915, 251)], config);
    rig.play();
    rig.seek(2130);
    rig.pause();
    rig.run(500, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn],
        "no off while paused"
    );
    rig.play();
    rig.run(100, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
}

#[test]
fn an_off_that_has_certainly_left_is_not_sent_twice_after_a_later_stop() {
    let mut rig = Rig::new(vec![piano(1, 100, 100)]);
    rig.play();
    rig.run(300, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    rig.stop();
    assert_eq!(rig.kinds_for(1).len(), 2);
}

#[test]
fn release_all_also_covers_an_off_that_has_not_left_yet() {
    let config = SchedConfig {
        prefire: ms(31),
        ..SchedConfig::default()
    };
    let mut rig = Rig::with_config(vec![piano(1, 1915, 251)], config);
    rig.play();
    rig.seek(2130);
    let out = rig.sched.release_all(rig.position());
    assert_eq!(out.actions.len(), 1);
}

/// Found by a property test: seeking while paused moved `last_pos`, so the next transport
/// event thought a Piano that had really been switched on never was.
#[test]
fn seeking_while_paused_does_not_make_sent_actions_look_unsent() {
    let mut rig = Rig::new(vec![piano(1, 3910, 1322)]);
    rig.seek(3910);
    rig.play();
    assert_eq!(rig.kinds_for(1), [ActionKind::PianoOn]);
    rig.pause();
    rig.seek(0);
    rig.stop();
    rig.run(10, 1);
    assert_eq!(
        rig.kinds_for(1),
        [ActionKind::PianoOn, ActionKind::PianoOff]
    );
    assert!(rig.sched.held_pianos().is_empty());
}
