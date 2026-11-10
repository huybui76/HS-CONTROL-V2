//! The engine thread.
//!
//! One thread owns the [`Transport`], the [`Scheduler`] and the pending packets. It ticks
//! the scheduler about every millisecond, keeps released packets already encoded, and puts
//! each on the wire at its exact due time by sleeping coarsely and then spinning.
//!
//! Everything slow stays off this thread: opening sockets and resolving hosts happens in
//! [`OscOutputPool::configure`] (called by the owner), file I/O and UI live elsewhere.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, unbounded, Receiver, Sender, TrySendError};
use hs_clock::{Cause, Clock, Command, FolderId, MonoTime, PlayState, Transport, TransportEvent};
use hs_osc::{encode_message, Message, OscOutputPool, Target};
use hs_sched::{Action, CompiledShow, ConfigError, OscAction, SchedConfig, Scheduler, TickInput};
use hs_timecode::ShowTime;
use thiserror::Error;

use crate::timing::{raise_current_thread, wait_until, PriorityOutcome, WaitMode, Woken};

/// One packet leaving the engine, for measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendProbe {
    /// The packet's due time, as a show position.
    pub due: ShowTime,
    /// The show position when the send call returned.
    pub sent: ShowTime,
}

/// Engine settings.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub sched: SchedConfig,
    /// How often the scheduler runs while playing. Must be shorter than `sched.lookahead`.
    pub tick: Duration,
    /// Busy-wait this long before each send. Longer is more precise and costs more CPU.
    pub spin: Duration,
    /// How often the thread wakes while not playing (it also wakes at once on a command).
    pub idle_poll: Duration,
    /// Ask the OS for higher thread priority.
    pub boost_priority: bool,
    /// Receives one entry per packet sent, never blocking the engine (a full channel loses
    /// entries). `None` in production.
    pub send_probe: Option<Sender<SendProbe>>,
    /// Show time from the audio device while music plays. `None` follows the monotonic clock.
    pub audio: Option<Arc<dyn crate::audio_clock::AudioClock>>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            sched: SchedConfig::default(),
            tick: Duration::from_millis(1),
            spin: Duration::from_millis(2),
            idle_poll: Duration::from_millis(20),
            boost_priority: true,
            send_probe: None,
            audio: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("invalid scheduler settings: {0}")]
    Sched(#[from] ConfigError),
    #[error("tick ({tick:?}) must be positive and shorter than the lookahead ({lookahead:?})")]
    TickVsLookahead { tick: Duration, lookahead: Duration },
    #[error("cannot start the engine thread: {0}")]
    Thread(io::Error),
    #[error("the engine thread did not start")]
    NotStarted,
}

/// Counters the UI and the benchmark read. All relaxed atomics, safe from any thread.
#[derive(Debug, Default)]
pub struct EngineStats {
    pub steps: AtomicU64,
    pub packets_sent: AtomicU64,
    /// Packets some output refused or that were dropped by a full buffer.
    pub send_problems: AtomicU64,
    /// Triggers the scheduler refused to release because they were late.
    pub sched_late_drops: AtomicU64,
    /// Triggers that were released in time but left the thread too late.
    pub stale_drops: AtomicU64,
    pub encode_errors: AtomicU64,
    /// Longest time between two steps while playing, in nanoseconds.
    pub max_step_gap_ns: AtomicU64,
    /// Greatest distance between a packet's due time and the moment it was sent.
    pub max_send_late_ns: AtomicU64,
    pub commands: AtomicU64,
    /// 1 while the audio device is the timebase.
    pub audio_is_clock: AtomicU64,
}

enum Cmd {
    Transport(Command),
    JumpWithShow {
        folder: FolderId,
        position: ShowTime,
        show: Arc<CompiledShow>,
    },
    SetShow(Arc<CompiledShow>),
    SetConfig(SchedConfig),
    Shutdown,
}

/// Handle to the running engine. Dropping it shuts the engine down cleanly.
#[derive(Debug)]
pub struct EngineHandle {
    tx: Sender<Cmd>,
    events: Receiver<TransportEvent>,
    stats: Arc<EngineStats>,
    priority: PriorityOutcome,
    handle: Option<JoinHandle<()>>,
}

impl EngineHandle {
    /// Start the engine. `clock` must be a real-time clock: the thread sleeps in real time.
    pub fn start(
        config: EngineConfig,
        clock: Arc<dyn Clock>,
        pool: Arc<OscOutputPool>,
        show: Arc<CompiledShow>,
    ) -> Result<Self, EngineError> {
        let sched = Scheduler::new(config.sched.clone())?;
        let lookahead = Duration::from_nanos(config.sched.lookahead.as_nanos().unsigned_abs());
        if config.tick.is_zero() || config.tick >= lookahead {
            return Err(EngineError::TickVsLookahead {
                tick: config.tick,
                lookahead,
            });
        }

        let (tx, rx) = unbounded();
        let (event_tx, events) = bounded(1024);
        let (ready_tx, ready_rx) = bounded(1);
        let stats = Arc::new(EngineStats::default());

        let core = Core {
            max_late: config.sched.max_late,
            clock,
            pool,
            transport: Transport::new(),
            sched,
            show,
            pending: VecDeque::new(),
            cause: None,
            tick: config.tick,
            spin: config.spin,
            idle_poll: config.idle_poll,
            stats: Arc::clone(&stats),
            events: event_tx,
            last_step: None,
            probe: config.send_probe.clone(),
            audio: config.audio.clone(),
            last_audio: None,
            audio_master: false,
        };
        let boost = config.boost_priority;
        let handle = thread::Builder::new()
            .name("hs-engine".into())
            .spawn(move || core.run(&rx, boost, &ready_tx))
            .map_err(EngineError::Thread)?;

        let priority = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| EngineError::NotStarted)?;
        Ok(Self {
            tx,
            events,
            stats,
            priority,
            handle: Some(handle),
        })
    }

    /// Send a transport command. Returns false if the engine is gone.
    pub fn command(&self, command: Command) -> bool {
        self.tx.send(Cmd::Transport(command)).is_ok()
    }

    pub fn play(&self) -> bool {
        self.command(Command::Play)
    }

    pub fn pause(&self) -> bool {
        self.command(Command::Pause)
    }

    pub fn stop(&self) -> bool {
        self.command(Command::Stop)
    }

    pub fn seek(&self, to: ShowTime) -> bool {
        self.command(Command::Seek(to))
    }

    /// Switch folder and show together, so the scheduler never sees the old show at the
    /// new position.
    pub fn jump_with_show(
        &self,
        folder: FolderId,
        position: ShowTime,
        show: Arc<CompiledShow>,
    ) -> bool {
        self.tx
            .send(Cmd::JumpWithShow {
                folder,
                position,
                show,
            })
            .is_ok()
    }

    /// Replace the cues of the current folder (an edit). Pianos that vanished are switched off.
    pub fn set_show(&self, show: Arc<CompiledShow>) -> bool {
        self.tx.send(Cmd::SetShow(show)).is_ok()
    }

    pub fn set_sched_config(&self, config: SchedConfig) -> bool {
        self.tx.send(Cmd::SetConfig(config)).is_ok()
    }

    /// Transport events in order. The channel holds 1024; if nobody reads, newer ones are lost.
    pub fn events(&self) -> &Receiver<TransportEvent> {
        &self.events
    }

    pub fn stats(&self) -> Arc<EngineStats> {
        Arc::clone(&self.stats)
    }

    pub fn priority(&self) -> &PriorityOutcome {
        &self.priority
    }

    /// False once the thread has ended (a panic, or after shutdown).
    pub fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Switch off held Pianos, stop the thread and wait for it.
    pub fn shutdown(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(handle) = self.handle.take() {
            if handle.join().is_err() {
                tracing::error!("engine thread panicked");
            }
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.finish();
    }
}

struct Pending {
    due: ShowTime,
    droppable: bool,
    target: Target,
    bytes: Vec<u8>,
}

struct Core {
    clock: Arc<dyn Clock>,
    pool: Arc<OscOutputPool>,
    transport: Transport,
    sched: Scheduler,
    show: Arc<CompiledShow>,
    pending: VecDeque<Pending>,
    cause: Option<Cause>,
    max_late: ShowTime,
    tick: Duration,
    spin: Duration,
    idle_poll: Duration,
    stats: Arc<EngineStats>,
    events: Sender<TransportEvent>,
    last_step: Option<MonoTime>,
    probe: Option<Sender<SendProbe>>,
    audio: Option<Arc<dyn crate::audio_clock::AudioClock>>,
    /// Last position taken from the audio device, and whether the device was the clock.
    last_audio: Option<ShowTime>,
    audio_master: bool,
}

fn nanos(d: Duration) -> i64 {
    i64::try_from(d.as_nanos()).unwrap_or(i64::MAX)
}

impl Core {
    fn run(mut self, rx: &Receiver<Cmd>, boost: bool, ready: &Sender<PriorityOutcome>) {
        let (_guard, outcome) = if boost {
            let (guard, outcome) = raise_current_thread();
            (Some(guard), outcome)
        } else {
            (None, PriorityOutcome::Unsupported)
        };
        tracing::info!(?outcome, "engine thread started");
        let _ = ready.send(outcome);

        loop {
            self.step();
            let (target, mode) = self.plan_wait();
            match wait_until(&*self.clock, target, mode, rx) {
                Woken::Time => {}
                Woken::Message(cmd) => {
                    if !self.handle(cmd) {
                        break;
                    }
                }
                Woken::Closed => {
                    self.shutdown();
                    break;
                }
            }
        }
    }

    /// Tick the scheduler and send whatever is due.
    fn step(&mut self) {
        let now = self.clock.now();
        let playing = self.transport.state() == PlayState::Playing;
        if playing {
            if let Some(prev) = self.last_step {
                let gap = now.elapsed_since(prev).as_nanos().unsigned_abs();
                self.stats.max_step_gap_ns.fetch_max(gap, Ordering::Relaxed);
            }
            self.last_step = Some(now);
        } else {
            self.last_step = None;
        }
        self.stats.steps.fetch_add(1, Ordering::Relaxed);

        let monotonic = self.transport.position(now);
        // While the device is playing it owns the timebase, so music and cues cannot drift
        // apart. When it is silent or gone, the monotonic clock continues from the last
        // position with no jump at all.
        let (position, _latency) = match (playing, self.audio.as_ref()) {
            (true, Some(audio)) => match audio.position(now) {
                Some(from_audio) => {
                    self.audio_master = true;
                    self.last_audio = Some(from_audio);
                    (from_audio, audio.latency())
                }
                None => {
                    if self.audio_master {
                        tracing::warn!(
                            device = %audio.name(),
                            "audio is no longer the clock; continuing on the monotonic clock"
                        );
                    }
                    self.audio_master = false;
                    (
                        monotonic.max(self.last_audio.unwrap_or(monotonic)),
                        ShowTime::ZERO,
                    )
                }
            },
            _ => {
                self.audio_master = false;
                (monotonic, ShowTime::ZERO)
            }
        };

        self.stats
            .audio_is_clock
            .store(u64::from(self.audio_master), Ordering::Relaxed);

        let input = TickInput {
            position,
            playing,
            seq: self.transport.seq(),
            cause: self.cause,
        };
        let out = self.sched.tick(&input, &self.show);
        self.stats
            .sched_late_drops
            .fetch_add(out.late_drops.len() as u64, Ordering::Relaxed);
        let released = !out.actions.is_empty();
        for action in out.actions {
            if let Action::SendOsc(a) = action {
                self.enqueue(&a);
            }
        }
        if released {
            self.pending.make_contiguous().sort_by_key(|p| p.due);
        }
        self.send_due();
    }

    fn enqueue(&mut self, action: &OscAction) {
        match encode_message(&Message::new(action.address.clone(), action.args.clone())) {
            Ok(bytes) => self.pending.push_back(Pending {
                due: action.due,
                droppable: action.droppable_when_late(),
                target: action.target.clone(),
                bytes,
            }),
            Err(error) => {
                self.stats.encode_errors.fetch_add(1, Ordering::Relaxed);
                tracing::error!(%error, address = %action.address, "cannot encode OSC action");
            }
        }
    }

    /// Send every pending packet whose due time has come.
    fn send_due(&mut self) {
        while let Some(front) = self.pending.front() {
            let pos = self.transport.position(self.clock.now());
            if front.due > pos {
                break;
            }
            if let Some(item) = self.pending.pop_front() {
                self.transmit(&item, pos);
            }
        }
    }

    fn transmit(&self, item: &Pending, pos: ShowTime) {
        let late = pos - item.due;
        if item.droppable && late > self.max_late {
            self.stats.stale_drops.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let report = self.pool.send_bytes(&item.target, &item.bytes);
        if let Some(probe) = &self.probe {
            let sent = self.transport.position(self.clock.now());
            let _ = probe.try_send(SendProbe {
                due: item.due,
                sent,
            });
        }
        self.stats
            .packets_sent
            .fetch_add(report.sent as u64, Ordering::Relaxed);
        if !report.all_ok() {
            self.stats.send_problems.fetch_add(1, Ordering::Relaxed);
        }
        self.stats
            .max_send_late_ns
            .fetch_max(late.as_nanos().max(0).unsigned_abs(), Ordering::Relaxed);
    }

    /// When to wake next and how to wait for it.
    fn plan_wait(&self) -> (MonoTime, WaitMode) {
        let now = self.clock.now();
        if self.transport.state() != PlayState::Playing {
            let at = now.offset_by(ShowTime::from_nanos(nanos(self.idle_poll)));
            return (at, WaitMode::Idle);
        }
        let tick_at = now.offset_by(ShowTime::from_nanos(nanos(self.tick)));
        if let Some(front) = self.pending.front() {
            if let Some(due_at) = self.transport.mono_for(front.due) {
                if due_at <= tick_at {
                    return (due_at, WaitMode::Timed { spin: self.spin });
                }
            }
        }
        (
            tick_at,
            WaitMode::Timed {
                spin: Duration::ZERO,
            },
        )
    }

    /// Returns false when the thread should end.
    fn handle(&mut self, cmd: Cmd) -> bool {
        self.stats.commands.fetch_add(1, Ordering::Relaxed);
        match cmd {
            Cmd::Transport(command) => self.apply(command, None),
            Cmd::JumpWithShow {
                folder,
                position,
                show,
            } => {
                self.apply(Command::Jump { folder, position }, Some(show));
            }
            Cmd::SetShow(show) => {
                self.show = show;
                self.step();
            }
            Cmd::SetConfig(config) => {
                self.max_late = config.max_late;
                if let Err(error) = self.sched.set_config(config) {
                    tracing::error!(%error, "scheduler settings refused, keeping the old ones");
                }
            }
            Cmd::Shutdown => {
                self.shutdown();
                return false;
            }
        }
        true
    }

    /// Run the pre-command tick, apply the command, swap the show, then tick again.
    fn apply(&mut self, command: Command, new_show: Option<Arc<CompiledShow>>) {
        self.step();
        let now = self.clock.now();
        if let Some(event) = self.transport.apply(now, command) {
            self.cause = Some(event.cause);
            // Unsent packets belong to a timeline that no longer exists.
            self.pending.clear();
            match self.events.try_send(event) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => tracing::warn!("transport event channel is full"),
            }
        }
        if let Some(show) = new_show {
            self.show = show;
        }
        self.step();
    }

    /// Switch off every held Piano immediately, then forget everything pending.
    fn shutdown(&mut self) {
        self.pending.clear();
        let pos = self.transport.position(self.clock.now());
        let out = self.sched.release_all(pos);
        for action in out.actions {
            if let Action::SendOsc(a) = action {
                self.enqueue(&a);
            }
        }
        while let Some(item) = self.pending.pop_front() {
            self.transmit(&item, pos.max(item.due));
        }
    }
}
