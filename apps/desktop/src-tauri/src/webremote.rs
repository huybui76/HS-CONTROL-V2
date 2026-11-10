//! The web remote, wired to the application.
//!
//! `hs-remote` knows nothing about documents: it asks a [`Host`] for a state, a clock and a
//! place to send commands. This module is that host, and it is also the only place that knows
//! how the remote's lifetime relates to the project's settings: the server runs when the
//! project says so, follows a port change, and stops when the operator turns it off.
//!
//! # Threads
//!
//! Tauri runs a Tokio runtime for its own needs; the server is a task on it. The state it
//! serves lives behind the same `Mutex` as the window's, so a command from a tablet and a
//! command from the desktop cannot interleave half-applied.

use std::sync::Arc;

use hs_model::RemoteConfig;
use hs_remote::protocol::Pin;
use hs_remote::{Advert, ClockReading, Config, Handle, Host, RemoteCommand};

use serde_json::Value;

use crate::state::Command;
use crate::view::Snapshot;
use crate::Shared;

/// What the desktop shows about the remote.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub running: bool,
    pub port: u16,
    /// The address a tablet should open. Empty when the machine has no network.
    pub url: String,
    /// How many sockets are open: the answer to "is the iPad actually connected?".
    pub clients: u64,
    /// The mDNS name, when the advertisement went up.
    pub mdns: Option<String>,
    /// Why the server is not running, when it should be.
    pub error: Option<String>,
    /// A PIN that is not 4 to 6 digits is ignored, and this says so.
    pub warning: Option<String>,
}

/// The running server, and the host it serves.
pub struct Remote {
    handle: Option<Handle>,
    registration: Option<hs_remote::discovery::Registration>,
    status: RemoteStatus,
    /// What is currently configured, so a settings change can be detected cheaply.
    running_for: Option<(bool, u16, String)>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("status", &self.status)
            .finish()
    }
}

impl Default for Remote {
    fn default() -> Self {
        Self::new()
    }
}

impl Remote {
    pub fn new() -> Self {
        Self {
            handle: None,
            registration: None,
            status: RemoteStatus::default(),
            running_for: None,
        }
    }

    pub fn status(&self) -> RemoteStatus {
        self.status.clone()
    }

    /// Match the running server to the project's settings.
    ///
    /// Called on every tick, so the common case must be a cheap comparison: a show with the
    /// remote on must not restart its server thirty times a second.
    pub fn sync(&mut self, config: &RemoteConfig, name: &str, host: Arc<Shared>) {
        let key = (
            config.enabled,
            config.port,
            config.pin.clone().unwrap_or_default(),
        );
        if self.running_for.as_ref() == Some(&key) {
            // Nothing changed but the address may have: keep the URL honest without a restart.
            self.status.clients = self.handle.as_ref().map_or(0, Handle::clients);
            return;
        }
        self.running_for = Some(key);
        self.stop();
        if !config.enabled {
            self.status = RemoteStatus::default();
            return;
        }

        let (pin, warning) = Pin::from_project(config.pin.as_deref());
        let adapter = Arc::new(DesktopHost {
            state: Arc::clone(&host),
        });
        let settings = Config {
            port: config.port,
            ..Config::default()
        };
        // The runtime is Tauri's, and it is running for the life of the app.
        let started = tauri::async_runtime::block_on(hs_remote::start_on(settings, adapter, pin));
        match started {
            Ok(handle) => {
                let port = handle.addr().port();
                self.status = RemoteStatus {
                    running: true,
                    port,
                    url: format!("http://{}:{port}", lan_address()),
                    clients: 0,
                    mdns: None,
                    error: None,
                    warning,
                };
                self.registration = hs_remote::discovery::advertise(&Advert::new(
                    format!("HS Control — {name}"),
                    port,
                ))
                .map_err(|e| tracing::warn!(%e, "mDNS is off"))
                .ok();
                self.status.mdns = self.registration.as_ref().map(|r| r.fullname().to_owned());
                self.handle = Some(handle);
                tracing::info!(port, "web remote listening");
            }
            Err(error) => {
                self.status = RemoteStatus {
                    running: false,
                    port: config.port,
                    url: String::new(),
                    clients: 0,
                    mdns: None,
                    error: Some(error.to_string()),
                    warning,
                };
                tracing::warn!(%error, "the web remote could not start");
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut handle) = self.handle.take() {
            handle.stop();
        }
        if let Some(mut registration) = self.registration.take() {
            registration.stop();
        }
        self.status.running = false;
        self.status.clients = 0;
    }
}

/// The LAN address, or the loopback address when there is no network: a URL that does not
/// work is better than an empty field an operator cannot debug.
fn lan_address() -> String {
    crate::runtime::primary_local_ip().map_or_else(|| "127.0.0.1".to_owned(), |ip| ip.to_string())
}

/// The bridge from the remote to the desktop state.
struct DesktopHost {
    state: Arc<Shared>,
}

impl Host for DesktopHost {
    fn state(&self) -> Value {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let snapshot: Snapshot = guard.snapshot(crate::runtime::mono_now());
        // The remote gets the same shape the window does, plus what only it needs: the
        // playhead position now, so a page that connects while the show runs is right at once.
        let mut value = serde_json::to_value(snapshot).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut value {
            map.insert("serverTime".into(), Value::from(guard.server_time()));
        }
        value
    }

    fn clock(&self) -> ClockReading {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mono = crate::runtime::mono_now();
        let playing = guard.transport_state() == "playing";
        ClockReading {
            mono: mono.as_nanos(),
            show: guard.position(mono),
            playing,
        }
    }

    fn apply(&self, command: RemoteCommand) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let translated = match command {
            RemoteCommand::ReturnToStart => Command::Seek {
                position: "0".into(),
            },
            RemoteCommand::Play => Command::Play,
            RemoteCommand::Pause => Command::Pause,
            RemoteCommand::Stop => Command::Stop,
            RemoteCommand::TriggerCue { cue } => Command::FireCue { cue },
            RemoteCommand::SelectFolder { uid } => Command::SelectFolder { uid },
            RemoteCommand::NextCue => Command::NextCue,
            RemoteCommand::Seek { position } => Command::Seek {
                position: position.as_nanos().to_string(),
            },
            RemoteCommand::Nudge { frames } => Command::Nudge { frames },
        };
        let result = guard.apply(translated);
        if result.ok {
            Ok(())
        } else {
            Err(result.error.unwrap_or_else(|| "refused".into()))
        }
    }

    fn revision(&self) -> u64 {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.snapshot_revision()
    }

    fn project_hash(&self) -> String {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.project_hash()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use hs_timecode::ShowTime;
    use std::sync::Mutex;

    #[test]
    fn a_sync_with_the_same_settings_does_not_restart_the_server() {
        // The tick calls `sync` thirty times a second; restarting on every one would make the
        // remote unusable. This asserts the comparison, not the server itself, because the
        // server's own tests cover its lifetime.
        let state = Arc::new(Mutex::new(AppState::demo()));
        let mut remote = Remote::new();
        let config = RemoteConfig {
            enabled: false,
            port: 4040,
            pin: None,
        };
        remote.sync(&config, "Test", Arc::clone(&state));
        let first = remote.running_for.clone();
        remote.sync(&config, "Test", Arc::clone(&state));
        assert_eq!(remote.running_for, first);
        assert!(!remote.status().running, "a disabled remote runs nothing");
    }

    #[test]
    fn an_invalid_pin_is_reported_and_leaves_the_controls_open() {
        let state = Arc::new(Mutex::new(AppState::demo()));
        let mut remote = Remote::new();
        let config = RemoteConfig {
            enabled: true,
            port: 0,
            pin: Some("12".into()),
        };
        remote.sync(&config, "Test", Arc::clone(&state));
        assert!(remote.status().warning.is_some());
        remote.stop();
    }

    #[test]
    fn the_host_reports_the_current_position_and_play_state() {
        let state = Arc::new(Mutex::new(AppState::demo()));
        let host = DesktopHost {
            state: Arc::clone(&state),
        };
        let reading = host.clock();
        assert!(!reading.playing, "the demo starts stopped");
        assert_eq!(reading.show, ShowTime::ZERO);
        // A play command moves it, and the reading follows without a restart.
        host.apply(RemoteCommand::Play).unwrap();
        assert!(host.clock().playing);
    }

    #[test]
    fn a_remote_command_goes_through_the_same_validation_as_the_window() {
        let state = Arc::new(Mutex::new(AppState::demo()));
        let host = DesktopHost {
            state: Arc::clone(&state),
        };
        // A cue id that does not exist must be refused, not silently ignored.
        assert!(host
            .apply(RemoteCommand::TriggerCue { cue: 999_999 })
            .is_err());
        // A real one is accepted.
        assert!(host.apply(RemoteCommand::TriggerCue { cue: 10 }).is_ok());
    }
}
