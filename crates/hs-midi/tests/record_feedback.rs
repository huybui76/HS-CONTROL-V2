//! MIDI REC against a real OSC feedback path.
//!
//! The DoD asks for "a fake MIDI source plus `resolume-sim` replying over OSC, producing
//! cues with the right address, mode and time". This test does exactly that over real UDP:
//! the simulator is the fake Resolume, and it echoes every message it receives back to our
//! listener, which is how the recorder learns addresses in the app.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hs_midi::record::{dedupe, RecordedMode, Recorder, DEFAULT_DEDUPE};
use hs_midi::Message as MidiMessage;
use hs_osc::{
    Arg, ListenerConfig, Message as OscMessage, OscListener, OscOutputPool, OutputConfig, Target,
};
use hs_timecode::ShowTime;
use resolume_sim::{Sim, SimConfig};

fn ms(v: i64) -> ShowTime {
    ShowTime::from_millis(v)
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

/// A fake Resolume that echoes what it receives, plus a listener standing in for the app's
/// OSC input.
struct Rig {
    sim: Sim,
    listener: OscListener,
    output: OscOutputPool,
    recorder: Recorder,
}

fn rig() -> Rig {
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let listener = OscListener::start(
        ListenerConfig::new(loopback()),
        Arc::new(hs_clock::InternalClock::new()),
    )
    .expect("listener");
    // The simulator echoes to the listener, exactly as "Output all OSC messages" does.
    let mut config = SimConfig::new(loopback());
    config.reply_to = Some(listener.local_addr());
    drop(sim);
    let sim = Sim::start(config).unwrap();

    let output = OscOutputPool::new();
    output
        .configure(vec![OutputConfig::new(
            "resolume",
            "sim",
            "127.0.0.1",
            sim.local_addr().port(),
        )])
        .unwrap();
    let mut recorder = Recorder::new();
    recorder.start();
    Rig {
        sim,
        listener,
        output,
        recorder,
    }
}

impl Rig {
    /// A MIDI event, sent to a rig whose simulator echoes it back. Returns the OSC message
    /// that came back, as the recorder would see it.
    fn midi(&mut self, message: MidiMessage, at: ShowTime) -> Vec<hs_midi::record::RecordedCue> {
        let cues = self.recorder.on_midi(message, at);
        self.drain_feedback(at);
        cues
    }

    /// Send an OSC message through the simulator and let the recorder see the echo.
    fn osc(&mut self, address: &str, args: Vec<Arg>, at: ShowTime) {
        self.output
            .send_message(&Target::All, &OscMessage::new(address, args))
            .unwrap();
        self.drain_feedback(at);
    }

    fn drain_feedback(&mut self, at: ShowTime) {
        while let Ok(event) = self
            .listener
            .events()
            .recv_timeout(Duration::from_millis(120))
        {
            let message = OscMessage::new(event.address, event.args);
            self.recorder.on_osc(&message, at);
        }
    }
}

#[test]
fn a_pad_press_learns_its_address_from_real_osc_feedback() {
    let mut rig = rig();
    // The operator presses a pad; at the same time Resolume echoes the connect it received.
    let cue = rig.midi(
        MidiMessage::NoteOn {
            channel: 0,
            note: 36,
            velocity: 100,
        },
        ms(1000),
    );
    assert!(cue.is_empty(), "a note waits for its feedback window");
    rig.osc(
        "/composition/layers/1/clips/3/connect",
        vec![Arg::Int(1)],
        ms(1020),
    );

    let cues = rig.recorder.tick(ms(1400));
    assert_eq!(cues.len(), 1);
    assert_eq!(
        cues[0].address.as_deref(),
        Some("/composition/layers/1/clips/3/connect")
    );
    assert_eq!(cues[0].mode, RecordedMode::Trigger);
    assert_eq!(
        cues[0].start,
        ms(1000),
        "the cue sits where the pad was hit"
    );
    assert!(!cues[0].needs_address());
    rig.sim.stop();
}

#[test]
fn a_knob_move_learns_a_float_with_the_feedback_value() {
    let mut rig = rig();
    rig.midi(
        MidiMessage::ControlChange {
            channel: 0,
            controller: 7,
            value: 64,
        },
        ms(500),
    );
    rig.osc(
        "/composition/layers/2/video/opacity",
        vec![Arg::Float(0.42)],
        ms(520),
    );
    let cues = rig.recorder.tick(ms(900));
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].mode, RecordedMode::Float);
    assert!((cues[0].value - 0.42).abs() < 1e-6, "{}", cues[0].value);
    rig.sim.stop();
}

#[test]
fn without_feedback_the_cue_is_kept_and_flagged() {
    // A rig whose simulator has no echo: the operator forgot to enable OSC output.
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let mut recorder = Recorder::new();
    recorder.start();
    recorder.on_midi(
        MidiMessage::NoteOn {
            channel: 0,
            note: 40,
            velocity: 100,
        },
        ms(0),
    );
    let cues = recorder.tick(ms(400));
    assert_eq!(cues.len(), 1);
    assert!(cues[0].needs_address());
    assert_eq!(
        cues[0].missing,
        Some(hs_midi::record::MissingAddress::NoFeedback)
    );
    assert!(hs_midi::describe(&cues[0]).contains("OSC Output"));
    sim.stop();
}

#[test]
fn a_recorded_take_can_be_cleaned_up_into_playable_cues() {
    let mut rig = rig();
    let mut all = Vec::new();
    let mut t = 0i64;
    // Three takes of the same pad (a bouncing click) then a knob sweep.
    for _ in 0..3 {
        all.extend(rig.midi(
            MidiMessage::NoteOn {
                channel: 0,
                note: 36,
                velocity: 100,
            },
            ms(t),
        ));
        rig.osc(
            "/composition/layers/1/clips/3/connect",
            vec![Arg::Int(1)],
            ms(t + 20),
        );
        t += 40;
    }
    for (i, v) in [10u8, 60, 120].iter().enumerate() {
        all.extend(rig.midi(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: *v,
            },
            ms(2000 + i as i64 * 30),
        ));
        rig.osc(
            "/composition/layers/2/video/opacity",
            vec![Arg::Float(f32::from(*v) / 127.0)],
            ms(2010 + i as i64 * 30),
        );
    }
    all.extend(rig.recorder.tick(ms(4000)));

    let cleaned = dedupe(all, DEFAULT_DEDUPE);
    eprintln!("recorded {} events, {cleaned:?}", cleaned.len());
    assert_eq!(cleaned.len(), 2, "one trigger and one float after cleaning");
    assert_eq!(cleaned[0].mode, RecordedMode::Trigger);
    assert_eq!(cleaned[1].mode, RecordedMode::Float);
    assert!(cleaned.iter().all(|c| c.address.is_some()));
    rig.sim.stop();
}
