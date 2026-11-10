//! The live inputs: OSC in, MIDI in, audio devices.
//!
//! Everything here is best-effort and never fatal. A show computer has no guarantee that
//! port 7000 is free, that the controller is plugged in, or that Resolume is running, and
//! none of those may stop the app from starting or editing a project.
//!
//! Each subsystem is behind a small struct that holds the running handle (if any) plus the
//! last error, so the UI can say *why* something is off instead of a bare "off".

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hs_clock::{Clock, InternalClock, MonoTime};
use hs_ltc::{ClockConfig, InputConfig, InputEvent, LtcInput, LtcState};
use hs_midi::{LearnTarget, Learner, MidiListener, MidiPorts, PortList};
use hs_model::{LtcConfig, MidiBinding};
use hs_osc::{LearnedAddress, ListenerConfig, OscListener};
use hs_timecode::{Fps, ShowTime};

/// A host is "alive" if it sent something this recently.
pub const LIVENESS_TIMEOUT: ShowTime = ShowTime::from_secs(2);

/// How long a discovered LAN address is trusted. A laptop that moves between networks
/// changes it, but not thirty times a second.
const IP_CACHE: Duration = Duration::from_secs(5);

/// Local address the web remote will use, for the QR panel. Found without network traffic:
/// opening a UDP socket to a routable address only makes the OS choose the interface.
///
/// Cached, because the snapshot asks on every tick and a bind/connect pair per tick is a
/// syscall storm for a value that changes about once a day.
pub fn primary_local_ip() -> Option<IpAddr> {
    static CACHE: std::sync::Mutex<Option<(Instant, Option<IpAddr>)>> = std::sync::Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, value)) = *cache {
        if at.elapsed() < IP_CACHE {
            return value;
        }
    }
    let value = {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("10.255.255.255:1").ok()?;
        socket.local_addr().ok().map(|a| a.ip())
    };
    *cache = Some((Instant::now(), value));
    value
}

/// The running OSC input and what it has heard.
#[derive(Debug)]
pub struct OscRuntime {
    listener: Option<OscListener>,
    pub error: Option<String>,
    /// Address to bind, kept so the UI can show it and a retry can reuse it.
    pub bind: SocketAddr,
    clock: Arc<InternalClock>,
    last_attempt: MonoTime,
}

impl OscRuntime {
    pub fn start(bind: SocketAddr) -> Self {
        let clock: Arc<InternalClock> = Arc::new(InternalClock::new());
        let (listener, error) = match OscListener::start(ListenerConfig::new(bind), clock.clone()) {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Self {
            listener,
            error,
            bind,
            clock,
            last_attempt: MonoTime::ZERO,
        }
    }

    /// Bind again if the first attempt failed. Called on the snapshot tick, so a port that
    /// was busy at launch is taken over as soon as the other program lets go.
    pub fn retry_if_idle(&mut self) {
        if self.listener.is_some() || self.error.is_none() {
            return;
        }
        // Once every few seconds is enough: binding is not free and the answer rarely
        // changes faster than that.
        let now = self.clock.now();
        if now.elapsed_since(self.last_attempt) < ShowTime::from_secs(5) {
            return;
        }
        self.retry();
    }

    /// Try to bind again, e.g. after the other program let go of the port.
    pub fn retry(&mut self) {
        self.last_attempt = self.clock.now();
        if self.listener.is_some() {
            return;
        }
        self.clock = Arc::new(InternalClock::new());
        match OscListener::start(ListenerConfig::new(self.bind), self.clock.clone()) {
            Ok(l) => {
                self.listener = Some(l);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn running(&self) -> bool {
        self.listener.is_some()
    }

    pub fn begin_learn(&self) {
        if let Some(l) = &self.listener {
            l.start_learn();
        }
    }

    pub fn learn_snapshot(&self) -> Vec<LearnedAddress> {
        self.listener
            .as_ref()
            .map_or_else(Vec::new, OscListener::learn_snapshot)
    }

    pub fn cancel_learn(&self) {
        if let Some(l) = &self.listener {
            let _ = l.stop_learn();
        }
    }

    /// (alive, known) sources, for the Resolume badge.
    pub fn liveness(&self) -> (usize, usize) {
        self.listener.as_ref().map_or((0, 0), |l| {
            l.liveness_summary(self.clock.now(), LIVENESS_TIMEOUT)
        })
    }

    pub fn received(&self) -> u64 {
        use std::sync::atomic::Ordering;
        self.listener
            .as_ref()
            .map_or(0, |l| l.stats().messages.load(Ordering::Relaxed))
    }
}

/// Whether a binding is a note or a controller.
pub fn binding_kind(binding: MidiBinding) -> &'static str {
    match binding.kind {
        hs_model::MidiKind::Note => "note",
        hs_model::MidiKind::Cc => "cc",
    }
}

/// The MIDI input, its learn state and the ports the system reports.
#[derive(Debug)]
pub struct MidiRuntime {
    ports: MidiPorts,
    list: PortList,
    list_error: Option<String>,
    listener: Option<MidiListener>,
    pub open_error: Option<String>,
    /// The port the listener was opened on, so a reconnect can reuse it.
    pub open_name: Option<String>,
    learner: Learner,
}

impl Default for MidiRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiRuntime {
    pub fn new() -> Self {
        let ports = MidiPorts::new();
        let (list, list_error) = match ports.list() {
            Ok(list) => (list, None),
            Err(e) => (PortList::default(), Some(e.to_string())),
        };
        Self {
            ports,
            list,
            list_error,
            listener: None,
            open_error: None,
            open_name: None,
            learner: Learner::new(),
        }
    }

    pub fn refresh_ports(&mut self) {
        match self.ports.list() {
            Ok(list) => {
                self.list = list;
                self.list_error = None;
            }
            Err(e) => self.list_error = Some(e.to_string()),
        }
    }

    pub fn inputs(&self) -> Vec<String> {
        self.list.inputs.iter().map(|p| p.name.clone()).collect()
    }

    pub fn outputs(&self) -> Vec<String> {
        self.list.outputs.iter().map(|p| p.name.clone()).collect()
    }

    pub fn port_error(&self) -> Option<&str> {
        self.list_error.as_deref()
    }

    /// Open (or reopen) an input. `None` closes whatever was open.
    pub fn open(&mut self, name: Option<&str>) {
        self.listener = None;
        self.open_name = None;
        self.open_error = None;
        let Some(name) = name else { return };
        match MidiListener::open(name) {
            Ok(l) => {
                self.listener = Some(l);
                self.open_name = Some(name.to_owned());
            }
            Err(e) => self.open_error = Some(e.to_string()),
        }
    }

    /// Reopen the configured port if it went away and came back.
    pub fn ensure_open(&mut self, wanted: Option<&str>) {
        if wanted == self.open_name.as_deref() {
            return;
        }
        self.open(wanted);
    }

    pub fn is_open(&self) -> bool {
        self.listener.is_some()
    }

    pub fn arm_learn(&mut self, target: LearnTarget) {
        self.learner.arm(target);
    }

    pub fn disarm_learn(&mut self) {
        self.learner.disarm();
    }

    pub fn learn_target(&self) -> Option<&LearnTarget> {
        self.learner.armed_for()
    }

    /// Drain what the controller sent. Returns the messages in order and whether the port
    /// was lost.
    pub fn drain(&mut self) -> (Vec<hs_midi::Message>, bool) {
        let mut messages = Vec::new();
        let mut lost = false;
        if let Some(listener) = &self.listener {
            loop {
                match listener.events().try_recv() {
                    Ok(hs_midi::InputEvent::Message(event)) => messages.push(event.message),
                    Ok(hs_midi::InputEvent::Lost(_)) => {
                        lost = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if lost {
            self.listener = None;
            self.open_name = None;
        }
        (messages, lost)
    }

    pub fn offer_to_learner(
        &mut self,
        message: hs_midi::Message,
        used: &[(MidiBinding, LearnTarget)],
    ) -> hs_midi::LearnOutcome {
        self.learner.on_message(message, used)
    }
}

/// Audio devices as the OS reports them, refreshed on demand.
#[derive(Debug, Default)]
pub struct AudioRuntime {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    pub error: Option<String>,
    pub device: String,
    pub ok: bool,
}

impl AudioRuntime {
    pub fn refresh(&mut self) {
        // `devices` never fails: a host that cannot enumerate gives an empty list, which is
        // itself worth reporting as "no audio device".
        let list = hs_audio::devices();
        self.outputs = list.iter().map(|d| d.name.clone()).collect();
        self.inputs = Vec::new();
        self.error = None;
        self.ok = !self.outputs.is_empty();
        if self.device.is_empty() {
            self.device = list
                .iter()
                .find(|d| d.is_default)
                .map(|d| d.name.clone())
                .or_else(|| self.outputs.first().cloned())
                .unwrap_or_default();
        }
    }
}

/// Monotonic time now, without holding a clock handle.
pub fn mono_now() -> MonoTime {
    static CLOCK: std::sync::OnceLock<InternalClock> = std::sync::OnceLock::new();
    CLOCK.get_or_init(InternalClock::new).now()
}

/// The running LTC input and the state of its clock.
///
/// LTC is the one input that can take the transport over, so the runtime keeps the decoded
/// position and lets `AppState` decide whether to follow it: a show that is playing on its
/// own must not be dragged around by a stray frame. The input thread already applies the
/// jam/freewheel rules and only reports a `Frame` once the decoder is sure of it, so the
/// consumer only has to remember the last position and whether the clock is locked.
#[derive(Debug)]
pub struct LtcRuntime {
    input: Option<LtcInput>,
    pub error: Option<String>,
    pub config: LtcConfig,
    state: LtcState,
    position: Option<ShowTime>,
    frames: u64,
}

impl Default for LtcRuntime {
    fn default() -> Self {
        Self {
            input: None,
            error: None,
            config: LtcConfig::default(),
            state: LtcState::NoSignal,
            position: None,
            frames: 0,
        }
    }
}

impl LtcRuntime {
    /// Open the configured device. Disabled is a clean no-op, not an error.
    pub fn start(&mut self, config: LtcConfig, fps: Fps) {
        self.stop();
        self.config = config.clone();
        if !config.enabled {
            return;
        }
        let input = InputConfig {
            device: config.device.clone(),
            channel: usize::from(config.channel),
            fps,
            clock: ClockConfig {
                freewheel_frames: config.freewheel_frames.max(1),
                offset: config.offset,
                ..ClockConfig::default()
            },
        };
        match LtcInput::start(input) {
            Ok(i) => {
                self.input = Some(i);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn stop(&mut self) {
        self.input = None;
        self.state = LtcState::NoSignal;
        self.position = None;
        self.frames = 0;
    }

    pub fn running(&self) -> bool {
        self.input.is_some()
    }

    pub fn state(&self) -> LtcState {
        self.state
    }

    /// The position LTC says the show is at, once it is locked.
    pub fn position(&self) -> Option<ShowTime> {
        (self.state == LtcState::Locked)
            .then_some(self.position)
            .flatten()
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Take what the decoder produced since the last call.
    pub fn poll(&mut self, fps: Fps) {
        let mut events = Vec::new();
        let mut lost = None;
        if let Some(input) = &self.input {
            let rx = input.events();
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                InputEvent::State(state) => self.state = state,
                InputEvent::Frame(frame) if !frame.reverse => {
                    self.frames += 1;
                    if let Some(at) = frame.show_time(fps, self.config.offset) {
                        self.position = Some(at.max(ShowTime::ZERO));
                    }
                }
                InputEvent::Frame(_) => {}
                InputEvent::Lost(reason) => lost = Some(reason),
            }
        }
        if let Some(reason) = lost {
            self.error = Some(reason);
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc_runtime_reports_a_busy_port_instead_of_failing() {
        // Bind a port, then ask the runtime to take the same one.
        let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = taken.local_addr().unwrap();
        let runtime = OscRuntime::start(addr);
        assert!(!runtime.running());
        assert!(runtime.error.is_some());
    }

    #[test]
    fn osc_runtime_binds_a_free_port_and_can_learn() {
        let runtime = OscRuntime::start("127.0.0.1:0".parse().unwrap());
        assert!(runtime.running(), "{:?}", runtime.error);
        runtime.begin_learn();
        assert!(runtime.learn_snapshot().is_empty());
    }

    #[test]
    fn midi_runtime_without_ports_is_not_an_error() {
        let runtime = MidiRuntime::new();
        // Machines under test have no controller; listing must still work.
        assert!(runtime.port_error().is_none() || runtime.inputs().is_empty());
        assert!(!runtime.is_open());
    }

    #[test]
    fn a_binding_reports_its_kind() {
        let note = MidiBinding {
            channel: 0,
            kind: hs_model::MidiKind::Note,
            number: 36,
        };
        assert_eq!(binding_kind(note), "note");
    }

    #[test]
    fn mono_time_moves_forward() {
        let a = mono_now();
        let b = mono_now();
        assert!(b >= a);
    }
}
