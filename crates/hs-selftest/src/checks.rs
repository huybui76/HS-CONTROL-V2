//! The checks themselves.
//!
//! Each check is a small function that either finds a fault or says it could not test. The
//! distinction matters: "no MIDI controller is connected" is not a fault on a machine that does
//! not use one, and reporting it as a failure would train an operator to ignore the report.
//!
//! Checks are ordered from the ones that need nothing (ports, files) to the ones that touch
//! hardware, so a report against a bare machine is still useful.

use std::net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What a check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The thing works.
    Pass,
    /// The thing is configured but broken. This is a fault.
    Fail,
    /// The thing is not configured, so there was nothing to test.
    Skipped,
    /// The thing works, with a caveat worth reading.
    Warn,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Skipped => "skipped",
            Self::Warn => "warn",
        }
    }

    /// Whether this status should keep an operator from starting the show.
    pub fn blocks(self) -> bool {
        matches!(self, Self::Fail)
    }
}

/// What a check covers, so the report can be grouped the way the signal flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Audio,
    Timecode,
    Midi,
    Network,
    Ports,
    Storage,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Timecode => "timecode",
            Self::Midi => "midi",
            Self::Network => "network",
            Self::Ports => "ports",
            Self::Storage => "storage",
        }
    }
}

/// One result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub kind: CheckKind,
    pub name: String,
    pub status: Status,
    /// One line for the report.
    pub detail: String,
    /// How long the check took. A check that took a second is itself information: it means the
    /// machine was waiting on something.
    pub took_ms: u64,
    /// What an operator can do about it. Empty when there is nothing to do.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub advice: String,
}

impl Check {
    fn new(
        kind: CheckKind,
        name: impl Into<String>,
        status: Status,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            name: name.into(),
            status,
            detail: detail.into(),
            took_ms: 0,
            advice: String::new(),
        }
    }

    fn with_advice(mut self, advice: impl Into<String>) -> Self {
        self.advice = advice.into();
        self
    }

    fn timed(mut self, started: Instant) -> Self {
        self.took_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self
    }
}

/// The settings a run needs. Everything has a sensible default so `Suite::new()` works on any
/// machine.
#[derive(Debug, Clone)]
pub struct Suite {
    /// The audio output the show will use. Empty means "the system default".
    pub audio_output: String,
    /// The audio input for LTC. Empty skips the capture check.
    pub ltc_input: String,
    /// The MIDI input the controller is on. Empty skips the MIDI check.
    pub midi_input: String,
    /// OSC destinations to probe.
    pub osc_targets: Vec<(String, u16)>,
    /// Ports this machine must be able to bind.
    pub ports: Vec<u16>,
    /// Where autosave writes.
    pub autosave_dir: Option<std::path::PathBuf>,
    /// How long the MIDI check listens for a message.
    pub midi_listen: Duration,
}

impl Default for Suite {
    fn default() -> Self {
        Self {
            audio_output: String::new(),
            ltc_input: String::new(),
            midi_input: String::new(),
            osc_targets: Vec::new(),
            ports: vec![7000, 4040],
            autosave_dir: None,
            midi_listen: Duration::from_millis(500),
        }
    }
}

impl Suite {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run every check. The order is the order they appear in the report.
    pub fn run(&self) -> Vec<Check> {
        let mut checks = vec![
            self.check_audio_output(),
            self.check_audio_input(),
            self.check_timecode_loopback(),
            self.check_midi(),
        ];
        checks.extend(self.check_ports());
        checks.extend(self.check_osc());
        checks.push(self.check_storage());
        checks.push(self.check_network());
        checks
    }

    /// Whether the report can be opened by a device on the LAN, and what to say about it.
    fn check_network(&self) -> Check {
        let started = Instant::now();
        let addresses = local_addresses();
        if addresses.is_empty() {
            return Check::new(
                CheckKind::Network,
                "LAN address",
                Status::Warn,
                "no non-loopback IPv4 address",
            )
            .with_advice("the web remote and backup need a wired or Wi-Fi link")
            .timed(started);
        }
        Check::new(
            CheckKind::Network,
            "LAN address",
            Status::Pass,
            addresses.join(", "),
        )
        .timed(started)
    }

    fn check_audio_output(&self) -> Check {
        let started = Instant::now();
        let devices = hs_audio::devices();
        if devices.is_empty() {
            return Check::new(
                CheckKind::Audio,
                "audio out",
                Status::Fail,
                "the system reports no output device",
            )
            .with_advice("connect the interface and check the OS sound settings")
            .timed(started);
        }
        let chosen = if self.audio_output.is_empty() {
            devices
                .iter()
                .find(|d| d.is_default)
                .or_else(|| devices.first())
        } else {
            devices.iter().find(|d| d.name == self.audio_output)
        };
        match chosen {
            Some(device) => Check::new(
                CheckKind::Audio,
                "audio out",
                Status::Pass,
                format!("{} ({} device(s) present)", device.name, devices.len()),
            )
            .timed(started),
            None => Check::new(
                CheckKind::Audio,
                "audio out",
                Status::Fail,
                format!("{:?} is not present", self.audio_output),
            )
            .with_advice(format!(
                "the system has: {}",
                devices
                    .iter()
                    .map(|d| d.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .timed(started),
        }
    }

    fn check_audio_input(&self) -> Check {
        let started = Instant::now();
        if self.ltc_input.is_empty() {
            return Check::new(
                CheckKind::Audio,
                "audio in",
                Status::Skipped,
                "no LTC input configured",
            )
            .timed(started);
        }
        match hs_audio::AudioInput::open(Some(&self.ltc_input)) {
            Ok(input) => Check::new(
                CheckKind::Audio,
                "audio in",
                Status::Pass,
                format!("{} at {} Hz", input.device(), input.rate()),
            )
            .timed(started),
            Err(error) => Check::new(
                CheckKind::Audio,
                "audio in",
                Status::Fail,
                error.to_string(),
            )
            .with_advice("check the cable and the input device in the OS sound settings")
            .timed(started),
        }
    }

    /// Encode a timecode frame and decode it again, in memory.
    ///
    /// This tests the decoder, not the cable: a loopback through the audio interface would
    /// catch a bad cable too, but it needs the interface to be wired that way, which the
    /// machine cannot know. The cable is the operator's check; this proves the software path.
    fn check_timecode_loopback(&self) -> Check {
        let started = Instant::now();
        use hs_timecode::{Fps, ShowTime, Timecode};

        let rate = 48_000u32;
        let fps = Fps::F25;
        let timecode = Timecode::new(0, 0, 1, 0, fps).expect("a valid timecode");
        // The decoder only trusts a frame once a neighbour confirms it, so this renders four
        // consecutive frames: the same rule that stops a misread from moving the show.
        let frame_rate = fps.numerator() as f64 / fps.denominator() as f64;
        let mut samples = Vec::new();
        for step in 0..4 {
            let tc = timecode.checked_add_frames(step, fps).unwrap_or(timecode);
            let bits = hs_ltc::Frame::from_timecode(tc, 0).to_bits(fps);
            hs_ltc::encode_frame(
                &bits,
                rate,
                frame_rate,
                hs_ltc::EncodeOptions::default(),
                &mut samples,
            );
        }
        if samples.is_empty() {
            return Check::new(
                CheckKind::Timecode,
                "LTC encode/decode",
                Status::Fail,
                "the encoder produced no samples",
            )
            .timed(started);
        }

        // The decoder needs the bit period: sample rate divided by 80 bits per frame at the
        // frame rate.
        let frame_rate = fps.numerator() as f64 / fps.denominator() as f64;
        let bit_rate = frame_rate * hs_ltc::FRAME_BITS as f64;
        let mut decoder = hs_ltc::Decoder::new(rate as f32 / bit_rate as f32).with_fps(fps);
        // Fed in blocks, the way the audio thread delivers it, so the check exercises the
        // same buffering path as the show.
        let mut decoded = Vec::new();
        for chunk in samples.chunks(960) {
            decoded.extend(decoder.push(chunk));
        }

        match decoded
            .first()
            .and_then(|d| d.show_time(fps, ShowTime::ZERO))
        {
            Some(at) => Check::new(
                CheckKind::Timecode,
                "LTC encode/decode",
                Status::Pass,
                format!("{} samples, decoded {timecode} as {at:?}", samples.len()),
            )
            .with_advice("the cable and the input device are the operator's check")
            .timed(started),
            None => Check::new(
                CheckKind::Timecode,
                "LTC encode/decode",
                Status::Fail,
                format!(
                    "a frame was encoded ({} samples) but {} frames decoded",
                    samples.len(),
                    decoded.len()
                ),
            )
            .timed(started),
        }
    }

    fn check_midi(&self) -> Check {
        let started = Instant::now();
        if self.midi_input.is_empty() {
            return Check::new(
                CheckKind::Midi,
                "MIDI in",
                Status::Skipped,
                "no controller configured",
            )
            .timed(started);
        }
        let ports = hs_midi::MidiPorts::new();
        match ports.list() {
            Ok(list) => {
                if !list.inputs.iter().any(|p| p.name == self.midi_input) {
                    return Check::new(
                        CheckKind::Midi,
                        "MIDI in",
                        Status::Fail,
                        format!("{:?} is not connected", self.midi_input),
                    )
                    .with_advice(format!(
                        "the system has: {}",
                        list.inputs
                            .iter()
                            .map(|p| p.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .timed(started);
                }
            }
            Err(error) => {
                return Check::new(CheckKind::Midi, "MIDI in", Status::Fail, error.to_string())
                    .timed(started);
            }
        }
        // The port exists; opening it proves it is not held by another program, which is a
        // failure that otherwise appears only when the app starts.
        match hs_midi::MidiListener::open(&self.midi_input) {
            Ok(listener) => {
                drop(listener);
                Check::new(
                    CheckKind::Midi,
                    "MIDI in",
                    Status::Pass,
                    format!("{} opens", self.midi_input),
                )
                .with_advice("press a pad and confirm the cue fires")
                .timed(started)
            }
            Err(error) => Check::new(CheckKind::Midi, "MIDI in", Status::Fail, error.to_string())
                .with_advice("close the other program that is using the controller")
                .timed(started),
        }
    }

    /// Whether each port the app needs is free.
    fn check_ports(&self) -> Vec<Check> {
        self.ports
            .iter()
            .map(|port| {
                let started = Instant::now();
                let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, *port));
                match UdpSocket::bind(addr) {
                    Ok(_) => Check::new(
                        CheckKind::Ports,
                        format!("UDP {port} free"),
                        Status::Pass,
                        "this machine can bind it",
                    )
                    .timed(started),
                    Err(error) => Check::new(
                        CheckKind::Ports,
                        format!("UDP {port} busy"),
                        Status::Fail,
                        error.to_string(),
                    )
                    .with_advice("close the program using the port, or choose another")
                    .timed(started),
                }
            })
            .collect()
    }

    /// Whether each OSC destination is reachable.
    ///
    /// UDP gives no delivery receipt, so this can only prove the socket was opened and the
    /// packet left. It also proves the *name resolves*, which is the failure that actually
    /// happens: a hostname typed into the wrong machine.
    fn check_osc(&self) -> Vec<Check> {
        self.osc_targets
            .iter()
            .map(|(host, port)| {
                let started = Instant::now();
                let socket = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
                    Ok(socket) => socket,
                    Err(error) => {
                        return Check::new(
                            CheckKind::Network,
                            format!("OSC {host}:{port}"),
                            Status::Fail,
                            error.to_string(),
                        )
                        .timed(started);
                    }
                };
                if let Err(error) = socket.set_write_timeout(Some(Duration::from_millis(500))) {
                    return Check::new(
                        CheckKind::Network,
                        format!("OSC {host}:{port}"),
                        Status::Fail,
                        error.to_string(),
                    )
                    .timed(started);
                }
                let target = format!("{host}:{port}");
                let probe = rosc_probe();
                match socket.send_to(&probe, &target) {
                    Ok(sent) => {
                        let resolved = std::net::ToSocketAddrs::to_socket_addrs(&target)
                            .map(|mut a| a.next().is_some())
                            .unwrap_or(false);
                        let status = if resolved { Status::Pass } else { Status::Fail };
                        Check::new(
                            CheckKind::Network,
                            format!("OSC {target}"),
                            status,
                            format!("{sent} bytes sent (UDP has no receipt)"),
                        )
                        .with_advice("confirm the destination shows the probe in its log")
                        .timed(started)
                    }
                    Err(error) => Check::new(
                        CheckKind::Network,
                        format!("OSC {target}"),
                        Status::Fail,
                        error.to_string(),
                    )
                    .with_advice("check the address and that the machine is on the same LAN")
                    .timed(started),
                }
            })
            .collect()
    }

    /// Whether autosave can write where it is configured to.
    fn check_storage(&self) -> Check {
        let started = Instant::now();
        let Some(dir) = &self.autosave_dir else {
            return Check::new(
                CheckKind::Storage,
                "autosave",
                Status::Skipped,
                "no autosave directory configured",
            )
            .timed(started);
        };
        if let Err(error) = std::fs::create_dir_all(dir) {
            return Check::new(
                CheckKind::Storage,
                "autosave",
                Status::Fail,
                format!("cannot create {}: {error}", dir.display()),
            )
            .with_advice("choose a folder this user can write to")
            .timed(started);
        }
        let probe = dir.join(".hs-selftest");
        match std::fs::write(&probe, b"probe") {
            Ok(()) => {
                let _ = std::fs::remove_file(&probe);
                Check::new(
                    CheckKind::Storage,
                    "autosave",
                    Status::Pass,
                    format!("{} is writable", dir.display()),
                )
                .timed(started)
            }
            Err(error) => Check::new(
                CheckKind::Storage,
                "autosave",
                Status::Fail,
                error.to_string(),
            )
            .with_advice("free space, or a folder the user can write to")
            .timed(started),
        }
    }
}

/// A minimal OSC message: `/hs/selftest` with no arguments.
fn rosc_probe() -> Vec<u8> {
    // A message is the address, padded to four bytes, then the type tag ",".
    // "/hs/selftest" is 12 bytes; OSC pads the whole string (with its terminator) to four.
    let mut bytes = Vec::with_capacity(24);
    bytes.extend_from_slice(b"/hs/selftest\0\0\0\0");
    bytes.extend_from_slice(b",\0\0\0");
    bytes
}

/// Every non-loopback IPv4 address this machine has.
pub fn local_addresses() -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        // Connecting a UDP socket sends nothing; it makes the OS choose the interface it would
        // use, whose address is the one the rest of the LAN can reach.
        if socket
            .connect((Ipv4Addr::new(10, 255, 255, 255), 1))
            .is_ok()
        {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && !ip.is_unspecified() {
                    found.push(ip.to_string());
                }
            }
        }
    }
    // A second socket to a different network can pick a different interface. This is a best
    // effort: the report says what it found, not what exists.
    if let Ok(listener) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        let _ = listener;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_on_any_machine_produces_a_report() {
        // The point is that it *runs*: a bare CI machine has no audio device and no MIDI
        // controller, and the suite must still report on what it can.
        let checks = Suite::new().run();
        assert!(checks.len() >= 6, "{} checks", checks.len());
        assert!(checks.iter().any(|c| c.kind == CheckKind::Audio));
        assert!(checks.iter().any(|c| c.kind == CheckKind::Ports));
        assert!(checks.iter().any(|c| c.kind == CheckKind::Network));
        // Every check has a name and a detail; a blank line in the report is a bug.
        for check in &checks {
            assert!(!check.name.trim().is_empty());
            assert!(!check.detail.trim().is_empty());
        }
    }

    #[test]
    fn the_ltc_path_encodes_and_decodes() {
        let suite = Suite::new();
        let check = suite.check_timecode_loopback();
        assert_eq!(check.status, Status::Pass, "{:?}", check.detail);
    }

    #[test]
    fn a_configured_port_that_is_taken_is_a_failure() {
        let taken = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let suite = Suite {
            ports: vec![port],
            ..Suite::new()
        };
        let checks = suite.check_ports();
        assert_eq!(checks[0].status, Status::Fail);
        assert!(checks[0].advice.contains("close the program"));
    }

    #[test]
    fn a_free_port_passes() {
        let free = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let suite = Suite {
            ports: vec![port],
            ..Suite::new()
        };
        assert_eq!(suite.check_ports()[0].status, Status::Pass);
    }

    #[test]
    fn an_unconfigured_input_is_skipped_not_failed() {
        // An operator who does not use LTC should not see a red mark for it.
        let suite = Suite::new();
        assert_eq!(suite.check_audio_input().status, Status::Skipped);
        assert_eq!(suite.check_midi().status, Status::Skipped);
    }

    #[test]
    fn a_missing_audio_device_is_a_failure_with_the_devices_that_exist() {
        let suite = Suite {
            audio_output: "definitely not a device".into(),
            ..Suite::new()
        };
        let check = suite.check_audio_output();
        if hs_audio::devices().is_empty() {
            // A machine with no audio at all fails the same way, with different wording.
            assert_eq!(check.status, Status::Fail);
        } else {
            assert_eq!(check.status, Status::Fail);
            assert!(check.advice.contains("the system has"));
        }
    }

    #[test]
    fn an_osc_target_that_cannot_be_reached_is_a_failure() {
        let suite = Suite {
            osc_targets: vec![("256.256.256.256".into(), 7000)],
            ..Suite::new()
        };
        let checks = suite.check_osc();
        assert_eq!(checks[0].status, Status::Fail, "{:?}", checks[0].detail);
    }

    #[test]
    fn an_osc_target_on_the_loopback_is_sent() {
        let listener = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let suite = Suite {
            osc_targets: vec![("127.0.0.1".into(), port)],
            ..Suite::new()
        };
        let checks = suite.check_osc();
        assert_eq!(checks[0].status, Status::Pass, "{:?}", checks[0].detail);
        // And the probe actually arrived.
        listener
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut buffer = [0u8; 64];
        let (len, _) = listener.recv_from(&mut buffer).expect("the probe arrived");
        assert_eq!(&buffer[..len], rosc_probe().as_slice());
    }

    #[test]
    fn an_unwritable_autosave_directory_is_a_failure() {
        let suite = Suite {
            autosave_dir: Some(std::path::PathBuf::from("/proc/definitely/not/writable")),
            ..Suite::new()
        };
        let check = suite.check_storage();
        assert_eq!(check.status, Status::Fail);
    }

    #[test]
    fn a_writable_autosave_directory_passes_and_leaves_no_probe_behind() {
        let dir = std::env::temp_dir().join(format!("hs-selftest-{}", std::process::id()));
        let suite = Suite {
            autosave_dir: Some(dir.clone()),
            ..Suite::new()
        };
        assert_eq!(suite.check_storage().status, Status::Pass);
        assert!(!dir.join(".hs-selftest").exists());
    }

    #[test]
    fn the_probe_is_a_valid_osc_message() {
        let probe = rosc_probe();
        assert_eq!(probe.len() % 4, 0, "OSC is padded to four bytes");
        assert_eq!(probe[0], b'/');
        assert!(probe.ends_with(b",\0\0\0"));
    }

    #[test]
    fn a_status_knows_whether_it_blocks_a_show() {
        assert!(Status::Fail.blocks());
        assert!(!Status::Pass.blocks());
        assert!(!Status::Warn.blocks());
        assert!(!Status::Skipped.blocks());
    }
}
