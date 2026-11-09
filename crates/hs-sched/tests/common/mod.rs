//! Test rig: a fake engine around the scheduler.
//!
//! It owns a transport and a fake clock, ticks the scheduler the way the real engine will
//! (including "tick before and after every transport command, then throw away unsent
//! actions"), and records every packet it would have put on the wire.

#![allow(dead_code)]

use std::time::Duration;

use hs_clock::{Cause, Clock, Command, FakeClock, FolderId, PlayState, Transport};
use hs_osc::{Arg, OutputId, Target};
use hs_sched::{
    Action, ActionKind, ChaseSpec, CompiledShow, CueBody, CueId, CueSpec, Interp, Keyframe,
    LateDrop, OscAction, SchedConfig, Scheduler, TickInput,
};
use hs_timecode::ShowTime;

pub fn ms(v: i64) -> ShowTime {
    ShowTime::from_millis(v)
}

pub fn clip_addr(n: u32) -> String {
    format!("/composition/layers/1/clips/{n}/connect")
}

pub fn trigger(id: u64, start_ms: i64) -> CueSpec {
    CueSpec {
        id: CueId(id),
        start: ms(start_ms),
        dur: ms(100),
        muted: false,
        address: clip_addr(u32::try_from(id).unwrap()),
        target: Target::All,
        body: CueBody::Trigger {
            args: vec![Arg::Int(1)],
            chase: None,
        },
    }
}

pub fn chase_trigger(id: u64, start_ms: i64, dur_ms: i64) -> CueSpec {
    let mut c = trigger(id, start_ms);
    c.dur = ms(dur_ms);
    c.body = CueBody::Trigger {
        args: vec![Arg::Int(1)],
        chase: Some(ChaseSpec {
            video_duration: ms(dur_ms),
        }),
    };
    c
}

pub fn piano(id: u64, start_ms: i64, dur_ms: i64) -> CueSpec {
    CueSpec {
        id: CueId(id),
        start: ms(start_ms),
        dur: ms(dur_ms),
        muted: false,
        address: clip_addr(u32::try_from(id).unwrap()),
        target: Target::All,
        body: CueBody::Piano {
            on: vec![Arg::Int(1)],
            off: vec![Arg::Int(0)],
        },
    }
}

pub fn float(id: u64, start_ms: i64, dur_ms: i64, from: f32, to: f32) -> CueSpec {
    CueSpec {
        id: CueId(id),
        start: ms(start_ms),
        dur: ms(dur_ms),
        muted: false,
        address: format!("/composition/layers/{id}/video/opacity"),
        target: Target::All,
        body: CueBody::Float {
            keys: vec![
                Keyframe {
                    at: ShowTime::ZERO,
                    value: from,
                },
                Keyframe {
                    at: ms(dur_ms),
                    value: to,
                },
            ],
            interp: Interp::Linear,
        },
    }
}

/// One packet the fake engine put on the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    /// Show position when it was sent (the tick that found it due).
    pub at: ShowTime,
    pub action: OscAction,
}

pub struct Rig {
    pub clock: FakeClock,
    pub transport: Transport,
    pub sched: Scheduler,
    pub show: CompiledShow,
    pub pending: Vec<OscAction>,
    pub sent: Vec<Sent>,
    pub drops: Vec<LateDrop>,
    cause: Option<Cause>,
}

impl Rig {
    pub fn new(cues: Vec<CueSpec>) -> Self {
        Self::with_config(cues, SchedConfig::default())
    }

    pub fn with_config(cues: Vec<CueSpec>, config: SchedConfig) -> Self {
        let clock = FakeClock::new();
        // Start well after the clock's zero so "before the anchor" arithmetic is exercised.
        clock.advance_nanos(1_000_000_000);
        Self {
            clock,
            transport: Transport::new(),
            sched: Scheduler::new(config).unwrap(),
            show: CompiledShow::compile(1, 1, cues).unwrap(),
            pending: Vec::new(),
            sent: Vec::new(),
            drops: Vec::new(),
            cause: None,
        }
    }

    pub fn position(&self) -> ShowTime {
        self.transport.position(self.clock.now())
    }

    pub fn input(&self) -> TickInput {
        TickInput {
            position: self.position(),
            playing: self.transport.state() == PlayState::Playing,
            seq: self.transport.seq(),
            cause: self.cause,
        }
    }

    /// Tick once at the current time, then send whatever is due.
    pub fn tick(&mut self) {
        let out = self.sched.tick(&self.input(), &self.show);
        self.drops.extend(out.late_drops);
        for action in out.actions {
            match action {
                Action::SendOsc(a) => self.pending.push(a),
                #[allow(unreachable_patterns)]
                _ => panic!("the rig does not know this action"),
            }
        }
        self.flush();
    }

    fn flush(&mut self) {
        let pos = self.position();
        let mut keep = Vec::new();
        for a in std::mem::take(&mut self.pending) {
            if a.due <= pos {
                self.sent.push(Sent { at: pos, action: a });
            } else {
                keep.push(a);
            }
        }
        self.pending = keep;
    }

    /// Advance the clock by `total` in steps of `step`, ticking after each step.
    pub fn run(&mut self, total_ms: u64, step_ms: u64) {
        let mut left = total_ms;
        while left > 0 {
            let d = step_ms.min(left);
            self.clock.advance(Duration::from_millis(d));
            self.tick();
            left -= d;
        }
    }

    /// Apply a transport command the way the engine does.
    pub fn command(&mut self, command: Command) {
        self.tick(); // pre-command state
        if let Some(ev) = self.transport.apply(self.clock.now(), command) {
            self.cause = Some(ev.cause);
            self.pending.clear(); // unsent actions are discarded on a transport event
        }
        self.tick();
    }

    pub fn play(&mut self) {
        self.command(Command::Play);
    }

    pub fn pause(&mut self) {
        self.command(Command::Pause);
    }

    pub fn stop(&mut self) {
        self.command(Command::Stop);
    }

    pub fn seek(&mut self, to_ms: i64) {
        self.command(Command::Seek(ms(to_ms)));
    }

    pub fn jump(&mut self, folder: &str, to_ms: i64) {
        self.command(Command::Jump {
            folder: FolderId::new(folder),
            position: ms(to_ms),
        });
    }

    /// Jump to another folder the way the engine does: tick the old state with the old
    /// show, then swap the show together with the command.
    pub fn jump_to_show(&mut self, folder: &str, to_ms: i64, show: CompiledShow) {
        self.tick();
        if let Some(ev) = self.transport.apply(
            self.clock.now(),
            Command::Jump {
                folder: FolderId::new(folder),
                position: ms(to_ms),
            },
        ) {
            self.cause = Some(ev.cause);
            self.pending.clear();
        }
        self.show = show;
        self.tick();
    }

    pub fn take(&mut self) -> Vec<Sent> {
        std::mem::take(&mut self.sent)
    }

    pub fn sent_for(&self, id: u64) -> Vec<&Sent> {
        self.sent
            .iter()
            .filter(|s| s.action.cue == CueId(id))
            .collect()
    }

    pub fn kinds_for(&self, id: u64) -> Vec<ActionKind> {
        self.sent_for(id).iter().map(|s| s.action.kind).collect()
    }

    pub fn args_for(&self, id: u64) -> Vec<Vec<Arg>> {
        self.sent_for(id)
            .iter()
            .map(|s| s.action.args.clone())
            .collect()
    }
}

pub fn output(id: &str) -> OutputId {
    OutputId::new(id)
}
