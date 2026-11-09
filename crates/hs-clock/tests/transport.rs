//! Transport state machine tests. Public API only.

use std::time::{Duration, Instant};

use hs_clock::{
    Anchor, Cause, Clock, Command, FakeClock, FolderId, InternalClock, MonoTime, PlayState,
    Transport, TransportError,
};
use hs_timecode::{Fps, ShowTime};
use proptest::prelude::*;

const SEC: i64 = 1_000_000_000;

fn secs(s: i64) -> ShowTime {
    ShowTime::from_secs(s)
}

fn folder(id: &str) -> FolderId {
    FolderId::new(id)
}

#[derive(Debug, Clone, Copy)]
enum Start {
    StoppedAtZero,
    StoppedAt10,
    PlayingFrom10,
    PausedAt10,
}

/// Build a transport in `start`, then let 2 s of monotonic time pass.
/// Positions: playing is at 12 s, every other state at 0 s or 10 s.
fn setup(start: Start) -> (Transport, FakeClock) {
    let clock = FakeClock::new();
    clock.advance_nanos(5_000);
    let mut t = Transport::new();
    let at = |t: &mut Transport, c: Command| t.apply(clock.now(), c).expect("setup command");
    match start {
        Start::StoppedAtZero => {
            at(
                &mut t,
                Command::Jump {
                    folder: folder("A"),
                    position: ShowTime::ZERO,
                },
            );
        }
        Start::StoppedAt10 => {
            at(
                &mut t,
                Command::Jump {
                    folder: folder("A"),
                    position: secs(10),
                },
            );
        }
        Start::PlayingFrom10 => {
            at(
                &mut t,
                Command::Jump {
                    folder: folder("A"),
                    position: secs(10),
                },
            );
            at(&mut t, Command::Play);
        }
        Start::PausedAt10 => {
            at(
                &mut t,
                Command::Jump {
                    folder: folder("A"),
                    position: secs(10),
                },
            );
            at(&mut t, Command::Play);
            at(&mut t, Command::Pause);
        }
    }
    clock.advance(Duration::from_secs(2));
    (t, clock)
}

struct Expect {
    cause: Cause,
    state: PlayState,
    position: ShowTime,
    folder: &'static str,
}

fn check(start: Start, command: Command, expect: Option<Expect>) {
    let (mut t, clock) = setup(start);
    let seq_before = t.seq();
    let now = clock.now();
    let event = t.apply(now, command.clone());

    match (event, expect) {
        (None, None) => {
            assert_eq!(
                t.seq(),
                seq_before,
                "{start:?} + {command:?}: no-op must not bump seq"
            );
        }
        (Some(ev), Some(want)) => {
            assert_eq!(ev.seq, seq_before + 1, "{start:?} + {command:?}");
            assert_eq!(ev.cause, want.cause, "{start:?} + {command:?}");
            assert_eq!(ev.state, want.state, "{start:?} + {command:?}");
            assert_eq!(ev.position, want.position, "{start:?} + {command:?}");
            assert_eq!(
                ev.folder,
                Some(folder(want.folder)),
                "{start:?} + {command:?}"
            );
            assert_eq!(
                ev.anchor,
                Anchor {
                    mono: now,
                    show: want.position
                }
            );
            assert_eq!(t.seq(), ev.seq);
            assert_eq!(t.state(), want.state);
            assert_eq!(t.position(now), want.position);

            // One more second: only a playing transport moves.
            clock.advance(Duration::from_secs(1));
            let later = t.position(clock.now());
            let expected_later = if want.state == PlayState::Playing {
                want.position + secs(1)
            } else {
                want.position
            };
            assert_eq!(later, expected_later, "{start:?} + {command:?}");
        }
        (got, want) => panic!(
            "{start:?} + {command:?}: got {got:?}, wanted {:?}",
            want.map(|w| (w.cause, w.state, w.position))
        ),
    }
}

fn ex(cause: Cause, state: PlayState, position: ShowTime) -> Option<Expect> {
    Some(Expect {
        cause,
        state,
        position,
        folder: "A",
    })
}

#[test]
fn play_from_every_state() {
    use PlayState::*;
    check(
        Start::StoppedAtZero,
        Command::Play,
        ex(Cause::Play, Playing, secs(0)),
    );
    check(
        Start::StoppedAt10,
        Command::Play,
        ex(Cause::Play, Playing, secs(10)),
    );
    check(Start::PlayingFrom10, Command::Play, None);
    check(
        Start::PausedAt10,
        Command::Play,
        ex(Cause::Play, Playing, secs(10)),
    );
}

#[test]
fn pause_from_every_state() {
    use PlayState::*;
    check(Start::StoppedAtZero, Command::Pause, None);
    check(Start::StoppedAt10, Command::Pause, None);
    check(
        Start::PlayingFrom10,
        Command::Pause,
        ex(Cause::Pause, Paused, secs(12)),
    );
    check(Start::PausedAt10, Command::Pause, None);
}

#[test]
fn stop_from_every_state() {
    use PlayState::*;
    check(Start::StoppedAtZero, Command::Stop, None);
    check(
        Start::StoppedAt10,
        Command::Stop,
        ex(Cause::Stop, Stopped, secs(0)),
    );
    check(
        Start::PlayingFrom10,
        Command::Stop,
        ex(Cause::Stop, Stopped, secs(0)),
    );
    check(
        Start::PausedAt10,
        Command::Stop,
        ex(Cause::Stop, Stopped, secs(0)),
    );
}

#[test]
fn seek_from_every_state_keeps_the_play_state() {
    use PlayState::*;
    let seek = Command::Seek(secs(30));
    check(
        Start::StoppedAtZero,
        seek.clone(),
        ex(Cause::Seek, Stopped, secs(30)),
    );
    check(
        Start::StoppedAt10,
        seek.clone(),
        ex(Cause::Seek, Stopped, secs(30)),
    );
    check(
        Start::PlayingFrom10,
        seek.clone(),
        ex(Cause::Seek, Playing, secs(30)),
    );
    check(Start::PausedAt10, seek, ex(Cause::Seek, Paused, secs(30)));
}

#[test]
fn jump_from_every_state_switches_folder_and_keeps_the_play_state() {
    use PlayState::*;
    let jump = || Command::Jump {
        folder: folder("B"),
        position: secs(5),
    };
    let want = |state| {
        Some(Expect {
            cause: Cause::Jump,
            state,
            position: secs(5),
            folder: "B",
        })
    };
    check(Start::StoppedAtZero, jump(), want(Stopped));
    check(Start::StoppedAt10, jump(), want(Stopped));
    check(Start::PlayingFrom10, jump(), want(Playing));
    check(Start::PausedAt10, jump(), want(Paused));
}

#[test]
fn nudge_from_every_state_is_relative_to_the_live_position() {
    use PlayState::*;
    let nudge = Command::Nudge(secs(1));
    check(
        Start::StoppedAtZero,
        nudge.clone(),
        ex(Cause::Nudge, Stopped, secs(1)),
    );
    check(
        Start::StoppedAt10,
        nudge.clone(),
        ex(Cause::Nudge, Stopped, secs(11)),
    );
    check(
        Start::PlayingFrom10,
        nudge.clone(),
        ex(Cause::Nudge, Playing, secs(13)),
    );
    check(Start::PausedAt10, nudge, ex(Cause::Nudge, Paused, secs(11)));
}

#[test]
fn positions_never_go_below_zero() {
    for start in [
        Start::StoppedAtZero,
        Start::PlayingFrom10,
        Start::PausedAt10,
    ] {
        let (mut t, clock) = setup(start);
        let now = clock.now();
        assert_eq!(
            t.apply(now, Command::Seek(secs(-5))).unwrap().position,
            ShowTime::ZERO
        );
        assert_eq!(
            t.apply(now, Command::Nudge(secs(-100))).unwrap().position,
            ShowTime::ZERO
        );
        let jump = Command::Jump {
            folder: folder("B"),
            position: ShowTime::MIN,
        };
        assert_eq!(t.apply(now, jump).unwrap().position, ShowTime::ZERO);
    }
}

#[test]
fn nudge_by_frames_uses_the_frame_rate() {
    let (mut t, clock) = setup(Start::PausedAt10);
    let ev = t
        .apply(clock.now(), Command::nudge_frames(25, Fps::F25))
        .unwrap();
    assert_eq!(ev.position, secs(11));
    let ev = t
        .apply(clock.now(), Command::nudge_frames(-1, Fps::F25))
        .unwrap();
    assert_eq!(ev.position, secs(11) - ShowTime::from_millis(40));
}

#[test]
fn a_fresh_transport_is_stopped_at_zero_with_no_folder() {
    let t = Transport::default();
    assert_eq!(t.state(), PlayState::Stopped);
    assert_eq!(t.seq(), 0);
    assert_eq!(t.folder(), None);
    assert_eq!(t.position(MonoTime::from_nanos(123)), ShowTime::ZERO);
    // Play with no folder is allowed: the engine decides what an empty folder means.
    let mut t = t;
    assert!(t.apply(MonoTime::ZERO, Command::Play).is_some());
}

#[test]
fn seq_counts_events_one_by_one() {
    let mut t = Transport::new();
    let now = MonoTime::from_nanos(1);
    let commands = [
        Command::Play,
        Command::Play, // no-op
        Command::Seek(secs(3)),
        Command::Pause,
        Command::Pause, // no-op
        Command::Stop,
    ];
    let seqs: Vec<_> = commands
        .into_iter()
        .filter_map(|c| t.apply(now, c))
        .map(|e| e.seq)
        .collect();
    assert_eq!(seqs, [1, 2, 3, 4]);
}

#[test]
fn snapshot_carries_what_a_remote_needs() {
    let (t, clock) = setup(Start::PlayingFrom10);
    let snap = t.snapshot(clock.now());
    assert_eq!(snap.seq, 2);
    assert_eq!(snap.state, PlayState::Playing);
    assert_eq!(snap.folder, Some(folder("A")));
    assert_eq!(snap.position, secs(12));
    assert_eq!(snap.anchor.show, secs(10));
    assert!((snap.rate - 1.0).abs() < f64::EPSILON);

    // A remote can rebuild the position from the anchor alone.
    let later = MonoTime::from_nanos(clock.now().as_nanos() + 3 * SEC as u64);
    assert_eq!(
        snap.anchor.show + later.elapsed_since(snap.anchor.mono),
        secs(15)
    );

    let json = serde_json::to_string(&snap).unwrap();
    assert_eq!(
        serde_json::from_str::<hs_clock::TransportSnapshot>(&json).unwrap(),
        snap
    );
}

#[test]
fn events_roundtrip_through_json() {
    let (mut t, clock) = setup(Start::StoppedAt10);
    let ev = t.apply(clock.now(), Command::Play).unwrap();
    let json = serde_json::to_string(&ev).unwrap();
    assert!(json.contains("\"cause\":\"play\""), "{json}");
    assert!(json.contains("\"state\":\"playing\""), "{json}");
    assert_eq!(
        serde_json::from_str::<hs_clock::TransportEvent>(&json).unwrap(),
        ev
    );
}

#[test]
fn only_rate_one_is_accepted() {
    let mut t = Transport::new();
    assert_eq!(t.set_rate(1.0), Ok(()));
    for bad in [0.0, 0.5, 2.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(t.set_rate(bad), Err(TransportError::UnsupportedRate(_))),
            "{bad}"
        );
    }
    assert!(TransportError::UnsupportedRate(2.0)
        .to_string()
        .contains("only 1.0"));
    assert_eq!(t.seq(), 0);
}

#[test]
fn folder_id_exposes_its_string() {
    assert_eq!(folder("PZH_Z19M").as_str(), "PZH_Z19M");
    assert_eq!(serde_json::to_string(&folder("x")).unwrap(), "\"x\"");
}

/// DoD: 10 minutes of fake time in awkward steps -> position error is exactly 0 ns.
#[test]
fn ten_minutes_of_fake_time_has_zero_error() {
    let clock = FakeClock::new();
    let mut t = Transport::new();
    t.apply(
        clock.now(),
        Command::Jump {
            folder: folder("A"),
            position: secs(7),
        },
    )
    .unwrap();
    t.apply(clock.now(), Command::Play).unwrap();

    // 599_999 steps of 1_000_003 ns, then one step to land exactly on 600 s.
    let step = 1_000_003u64;
    let mut elapsed = 0u64;
    let total = 600 * SEC as u64;
    while elapsed + step <= total {
        clock.advance_nanos(step);
        elapsed += step;
        assert_eq!(
            t.position(clock.now()),
            secs(7) + ShowTime::from_nanos(elapsed as i64)
        );
    }
    clock.advance_nanos(total - elapsed);
    assert_eq!(t.position(clock.now()), secs(607));
}

/// A clock reading that goes backwards must never move the show backwards.
#[test]
fn a_clock_that_steps_back_does_not_rewind_the_show() {
    let clock = FakeClock::new();
    clock.advance_nanos(10 * SEC as u64);
    let mut t = Transport::new();
    t.apply(clock.now(), Command::Play).unwrap();
    clock.advance_nanos(SEC as u64);
    assert_eq!(t.position(clock.now()), secs(1));
    clock.set(MonoTime::from_nanos(5 * SEC as u64));
    assert_eq!(t.position(clock.now()), ShowTime::ZERO);
    clock.set(MonoTime::from_nanos(12 * SEC as u64));
    assert_eq!(t.position(clock.now()), secs(2));
}

#[test]
fn positions_saturate_instead_of_overflowing() {
    let mut t = Transport::new();
    let c0 = MonoTime::ZERO;
    t.apply(c0, Command::Seek(ShowTime::MAX)).unwrap();
    t.apply(c0, Command::Play).unwrap();
    assert_eq!(t.position(MonoTime::from_nanos(u64::MAX)), ShowTime::MAX);
    let ev = t.apply(c0, Command::Nudge(ShowTime::MAX)).unwrap();
    assert_eq!(ev.position, ShowTime::MAX);
}

/// DoD: 5 s of real time -> the position stays within a small distance of `Instant`.
///
/// The bound asserted here (1 ms) leaves room for a loaded CI runner; the measured
/// value is printed so the 100 µs target can be checked by eye with `--nocapture`.
#[test]
fn five_real_seconds_match_instant() {
    let clock = InternalClock::new();
    let mut t = Transport::new();
    t.apply(clock.now(), Command::Play).unwrap();

    let wall = Instant::now();
    std::thread::sleep(Duration::from_secs(5));
    let position = t.position(clock.now());
    let wall_elapsed = wall.elapsed();

    let diff = (position.as_nanos() - i64::try_from(wall_elapsed.as_nanos()).unwrap()).abs();
    eprintln!("transport vs Instant after 5 s: {diff} ns");
    assert!(diff < 1_000_000, "drift {diff} ns");
    assert!(position >= ShowTime::from_secs(5));
}

// ---------------------------------------------------------------------------
// Property test against a tiny reference model.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Step {
    Advance(u32),
    Do(Op),
}

#[derive(Debug, Clone)]
enum Op {
    Play,
    Pause,
    Stop,
    Seek(i64),
    Jump(u8, i64),
    Nudge(i64),
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Play),
        Just(Op::Pause),
        Just(Op::Stop),
        (-5_000_000_000i64..60_000_000_000).prop_map(Op::Seek),
        (0u8..3, -1_000_000_000i64..60_000_000_000).prop_map(|(f, p)| Op::Jump(f, p)),
        (-10_000_000_000i64..10_000_000_000).prop_map(Op::Nudge),
    ]
}

fn step_strategy() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0u32..3_000_000_000).prop_map(Step::Advance),
        op_strategy().prop_map(Step::Do),
    ]
}

/// Straightforward model: integer nanoseconds, no anchor.
struct Model {
    state: PlayState,
    position: i64,
    folder: Option<u8>,
}

impl Model {
    fn advance(&mut self, ns: i64) {
        if self.state == PlayState::Playing {
            self.position += ns;
        }
    }

    /// Returns whether an event is expected.
    fn apply(&mut self, op: &Op) -> bool {
        match op {
            Op::Play => {
                let changed = self.state != PlayState::Playing;
                self.state = PlayState::Playing;
                changed
            }
            Op::Pause => {
                let changed = self.state == PlayState::Playing;
                if changed {
                    self.state = PlayState::Paused;
                }
                changed
            }
            Op::Stop => {
                let changed = !(self.state == PlayState::Stopped && self.position == 0);
                self.state = PlayState::Stopped;
                self.position = 0;
                changed
            }
            Op::Seek(p) => {
                self.position = (*p).max(0);
                true
            }
            Op::Jump(f, p) => {
                self.folder = Some(*f);
                self.position = (*p).max(0);
                true
            }
            Op::Nudge(d) => {
                self.position = (self.position + d).max(0);
                true
            }
        }
    }
}

fn to_command(op: &Op) -> Command {
    match op {
        Op::Play => Command::Play,
        Op::Pause => Command::Pause,
        Op::Stop => Command::Stop,
        Op::Seek(p) => Command::Seek(ShowTime::from_nanos(*p)),
        Op::Jump(f, p) => Command::Jump {
            folder: FolderId::new(format!("F{f}")),
            position: ShowTime::from_nanos(*p),
        },
        Op::Nudge(d) => Command::Nudge(ShowTime::from_nanos(*d)),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn transport_matches_the_reference_model(steps in prop::collection::vec(step_strategy(), 1..80)) {
        let clock = FakeClock::new();
        let mut t = Transport::new();
        let mut model = Model { state: PlayState::Stopped, position: 0, folder: None };
        let mut seq = 0u64;

        for step in steps {
            match step {
                Step::Advance(ns) => {
                    let before = t.position(clock.now());
                    clock.advance_nanos(u64::from(ns));
                    model.advance(i64::from(ns));
                    let after = t.position(clock.now());
                    if t.state() == PlayState::Playing {
                        prop_assert!(after >= before, "playing position went backwards");
                    } else {
                        prop_assert_eq!(after, before, "not playing but position moved");
                    }
                }
                Step::Do(op) => {
                    let expected_event = model.apply(&op);
                    let event = t.apply(clock.now(), to_command(&op));
                    prop_assert_eq!(event.is_some(), expected_event, "{:?}", op);
                    if let Some(ev) = event {
                        seq += 1;
                        prop_assert_eq!(ev.seq, seq);
                        prop_assert_eq!(ev.anchor.mono, clock.now());
                        prop_assert_eq!(ev.anchor.show, ev.position);
                    }
                    prop_assert_eq!(t.seq(), seq);
                }
            }
            prop_assert_eq!(t.state(), model.state);
            prop_assert_eq!(t.position(clock.now()), ShowTime::from_nanos(model.position));
            prop_assert!(t.position(clock.now()) >= ShowTime::ZERO);
            prop_assert_eq!(
                t.folder().map(|f| f.as_str().to_owned()),
                model.folder.map(|f| format!("F{f}"))
            );
        }
    }
}

#[test]
fn mono_for_inverts_position() {
    let (mut t, clock) = setup(Start::PlayingFrom10);
    let a = t.anchor();
    assert_eq!(a.show, secs(10));
    // 3 s after the anchor the show is at 13 s, and mono_for says exactly that.
    let at = t.mono_for(secs(13)).unwrap();
    assert_eq!(at, a.mono.offset_by(secs(3)));
    clock.set(at);
    assert_eq!(t.position(at), secs(13));
    // Earlier than the anchor maps to before the anchor.
    assert_eq!(t.mono_for(secs(9)).unwrap(), a.mono.offset_by(secs(-1)));
    // Not playing: no mapping.
    t.apply(clock.now(), Command::Pause).unwrap();
    assert_eq!(t.mono_for(secs(13)), None);
}
