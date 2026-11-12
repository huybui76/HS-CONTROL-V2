//! HS Control desktop shell.
//!
//! * [`state`]: the document, the transport and the snapshot the UI renders.
//! * [`media`]: audio assets and their waveform peaks.
//! * [`runtime`]: OSC in, MIDI in, LTC in and the audio device list.
//! * [`view`]: the serialised shapes the frontend reads.
//! * The `command`, `snapshot` and `asset_peaks` Tauri commands are the whole contract with
//!   the frontend; `src/lib/bridge.ts` and `src/lib/types.ts` are the other side of it.
//!
//! The snapshot is pushed at 30 Hz from one thread. The UI interpolates the playhead from
//! the transport anchor, so the push rate does not limit how smoothly it moves, and a
//! reloaded webview asks for a snapshot and is instantly up to date without the show
//! noticing.

mod audition;
mod lan;
mod media;
mod runtime;
mod state;
mod view;
mod webremote;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::media::Prepared;
use crate::state::{AppState, Command, CommandResult, Opened};
use crate::view::{Delta, PeaksPayload};

/// Snapshot push rate the UI expects.
pub const SNAPSHOT_HZ: u32 = 30;

/// The shared state handle Tauri manages.
pub type Shared = Mutex<AppState>;

/// Version string reported to the UI.
pub fn version_string() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[tauri::command]
fn app_version() -> String {
    version_string()
}

/// The current state, in full. The UI asks for this after a reload, and the answer is a
/// delta with every part present, so the frontend has one shape to apply.
#[tauri::command]
fn snapshot(state: State<'_, Arc<Shared>>) -> Delta {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snapshot = guard.snapshot(runtime::mono_now());
    // The window is asking for everything, so its idea of what it has is worthless.
    guard.forget_emitted();
    guard.take_delta(snapshot).unwrap_or_default()
}

/// Apply a command from the UI. The result carries the reason when a command is refused, so
/// the UI can show it instead of silently disagreeing with the core.
///
/// This is `async` on purpose. A synchronous Tauri command runs on the main thread, which on
/// macOS is the one that pumps the window: decoding a song there froze the whole app for as
/// long as the decode took, and the window stopped repainting and stopped answering. The
/// heavy half of an import — reading and decoding the file, computing its peaks — therefore
/// runs on the blocking pool, and the state is only locked once the result is ready.
///
/// The `Result` return type is what Tauri requires of an async command that takes a
/// reference argument. A refusal is still a *successful* invocation carrying `ok: false`,
/// because the bridge reports that to the operator as an ordinary answer; the error arm is
/// only for something that broke the command itself.
#[tauri::command]
async fn command(
    app: AppHandle,
    state: State<'_, Arc<Shared>>,
    command: Command,
) -> Result<CommandResult, String> {
    let shared = Arc::clone(&state);
    // The two slow commands do their file work before the lock is taken, so the window keeps
    // painting and the snapshot thread keeps ticking while a song or a whole show loads.
    let opened = match &command {
        Command::ImportAudio { path } => Some(Prepare::Audio(prepare_import(path).await)),
        Command::Open { path } => Some(Prepare::Show(Box::new(prepare_open(path).await))),
        _ => None,
    };
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = match opened {
        Some(Prepare::Audio(Ok(prepared))) => guard.import_prepared(prepared),
        Some(Prepare::Audio(Err(why))) => CommandResult::failed(why),
        Some(Prepare::Show(opened)) => match *opened {
            Ok(opened) => guard.install_show(opened),
            Err(why) => CommandResult::failed(why),
        },
        None => guard.apply(command),
    };
    guard.sync_remote(Arc::clone(&shared));
    guard.sync_lan(Arc::clone(&shared));
    // Push at once so the UI does not wait for the next tick.
    let after = guard.snapshot(runtime::mono_now());
    let delta = guard.take_delta(after);
    drop(guard);
    if let Some(delta) = delta {
        let _ = app.emit("snapshot", delta);
    }
    Ok(result)
}

/// Work that happens off the UI thread before a command takes the state lock.
///
/// The show variant is boxed because an `Opened` is a whole project and its decoded songs,
/// and clippy is right that carrying it inline in an enum the size of a path would be waste.
enum Prepare {
    Audio(Result<Prepared, String>),
    Show(Box<Result<Opened, String>>),
}

/// Read and decode an audio file on the blocking pool.
///
/// Split out so the command above can await it without holding the state lock: a second
/// import, a tick, or a command from the tablet must not wait for this file's decode.
async fn prepare_import(path: &str) -> Result<Prepared, String> {
    let path = path.to_owned();
    tauri::async_runtime::spawn_blocking(move || media::prepare_file(Path::new(&path)))
        .await
        .map_err(|e| format!("the import task failed: {e}"))?
}

/// Read and decode a whole show on the blocking pool.
///
/// Opening a project decodes every song it contains, so it is the same hazard as importing
/// one, multiplied by the number of assets.
async fn prepare_open(path: &str) -> Result<Opened, String> {
    let path = path.to_owned();
    tauri::async_runtime::spawn_blocking(move || state::read_show(Path::new(&path)))
        .await
        .map_err(|e| format!("the open task failed: {e}"))?
}

/// Waveform peaks for one asset. Called when a clip first becomes visible; the answer is
/// cached by the UI and never changes for the same asset.
#[tauri::command]
fn asset_peaks(state: State<'_, Arc<Shared>>, asset: String) -> Option<PeaksPayload> {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.peaks(&asset)
}

/// Show the always-on-top mini window, creating focus if it was hidden.
#[tauri::command]
fn show_mini(app: AppHandle) -> bool {
    let Some(window) = app.get_webview_window("mini") else {
        return false;
    };
    if window.show().is_err() {
        return false;
    }
    let _ = window.set_focus();
    true
}

/// Push snapshots at the UI's rate.
fn spawn_snapshots(app: AppHandle, state: Arc<Shared>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("snapshots".into())
        .spawn(move || {
            let period = Duration::from_micros(1_000_000 / u64::from(SNAPSHOT_HZ));
            loop {
                std::thread::sleep(period);
                let delta = {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    // Live inputs are polled here rather than on their own threads so that
                    // every snapshot reflects everything that arrived before it.
                    guard.tick();
                    guard.sync_remote(Arc::clone(&state));
                    guard.sync_lan(Arc::clone(&state));
                    let snapshot = guard.snapshot(runtime::mono_now());
                    // Only what changed goes out: a playing show produces no traffic at all,
                    // because the UI interpolates the playhead from the anchor.
                    guard.take_delta(snapshot)
                };
                let Some(delta) = delta else { continue };
                if app.emit("snapshot", delta).is_err() {
                    // The window is gone; nothing to push to.
                    return;
                }
            }
        })?;
    Ok(())
}

/// Start the application. Blocks until the last window closes.
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let state: Arc<Shared> = Arc::new(Mutex::new(AppState::demo()));

    let result = tauri::Builder::default()
        .manage(Arc::clone(&state))
        .invoke_handler(tauri::generate_handler![
            app_version,
            snapshot,
            command,
            asset_peaks,
            show_mini
        ])
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            spawn_snapshots(app.handle().clone(), Arc::clone(&state))?;
            Ok(())
        })
        .run(tauri::generate_context!());

    if let Err(err) = result {
        tracing::error!(%err, "tauri exited with an error");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_the_package() {
        assert_eq!(version_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_snapshot_rate_is_the_one_the_ui_expects() {
        assert_eq!(SNAPSHOT_HZ, 30);
    }

    #[test]
    fn a_snapshot_serialises_to_the_shape_the_frontend_reads() {
        let mut state = AppState::demo();
        let snapshot = state.snapshot(runtime::mono_now());
        let json = serde_json::to_value(crate::view::Delta::full(&snapshot)).unwrap();
        // Field names the Svelte side depends on. A rename here breaks the UI silently, so
        // it is asserted rather than assumed.
        for key in [
            "revision",
            "projectName",
            "fps",
            "folder",
            "folders",
            "transport",
            "status",
            "folderEnd",
            "nextCue",
            "panel",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(
            json["folderChanged"], true,
            "a full delta carries the folder"
        );
        let transport = &json["transport"];
        assert_eq!(transport["state"], "stopped");
        assert!(
            transport["anchor"]["mono"].is_string(),
            "positions are strings"
        );
        assert!(json["folder"]["cues"][0]["start"].is_string());
        assert_eq!(json["status"]["ltc"], "none");
        for key in [
            "outputs",
            "midi",
            "osc",
            "automation",
            "remote",
            "assets",
            "problems",
        ] {
            assert!(json["panel"].get(key).is_some(), "missing panel.{key}");
        }
        assert_eq!(json["panel"]["outputs"][0]["port"], 7001);
        assert_eq!(json["folder"]["clips"][0]["name"], "demo-tone.wav");
    }

    #[test]
    fn an_idle_state_produces_no_delta_at_all() {
        let mut state = AppState::demo();
        state.forget_emitted();
        let first = state.snapshot(runtime::mono_now());
        assert!(state.take_delta(first).is_some(), "the first push is full");
        let again = state.snapshot(runtime::mono_now());
        assert!(
            state.take_delta(again).is_none(),
            "nothing changed, so nothing goes on the wire"
        );
    }

    #[test]
    fn an_edit_produces_a_delta_with_the_folder_and_the_rest_spared() {
        let mut state = AppState::demo();
        state.forget_emitted();
        let first = state.snapshot(runtime::mono_now());
        state.take_delta(first);
        state.apply(Command::SetProjectName {
            name: "Renamed".into(),
        });
        let after = state.snapshot(runtime::mono_now());
        let delta = state.take_delta(after).expect("the rename is a change");
        let json = serde_json::to_value(&delta).unwrap();
        assert_eq!(json["projectName"], "Renamed");
        assert_eq!(json["folderChanged"], true);
        // The heavy parts are resent because the revision moved, but not the panel.
        assert!(json.get("panel").is_none(), "the panel did not change");
    }

    /// The DoD asks for a start under 1.5 s. What the app itself does before it can draw is
    /// build the demo project, generate its audio, compute the waveform and serialise the first
    /// snapshot; window creation and webview load are the platform's, and are not measured here.
    #[test]
    fn the_state_is_ready_well_inside_the_startup_budget() {
        let started = std::time::Instant::now();
        let mut state = AppState::demo();
        let snapshot = state.snapshot(runtime::mono_now());
        let _ = serde_json::to_string(&crate::view::Delta::full(&snapshot)).unwrap();
        let took = started.elapsed();
        println!("startup: state ready in {took:?}");
        assert!(
            took < std::time::Duration::from_millis(1500),
            "the state took {took:?}"
        );
    }

    #[test]
    fn the_remote_panel_reflects_what_the_server_is_doing() {
        // A port the OS picks, so the test cannot collide with a real one elsewhere. The
        // server is started through the same path the app uses, which is the point: the panel
        // must reflect the server, not the configuration.
        let shared: Arc<Shared> = Arc::new(Mutex::new(AppState::demo()));
        let mut remote = crate::webremote::Remote::new();
        let config = hs_model::RemoteConfig {
            enabled: true,
            port: 0,
            pin: Some("1234".into()),
        };
        remote.sync(&config, "Test", Arc::clone(&shared));
        let status = remote.status();
        assert!(status.running, "{:?}", status.error);
        assert_ne!(status.port, 0, "the OS port is reported back");
        assert!(status.url.contains(&status.port.to_string()));
        assert!(status.warning.is_none(), "1234 is a valid PIN");
        remote.stop();
        assert!(!remote.status().running);
    }

    #[test]
    fn a_command_reports_the_reason_it_was_refused() {
        let mut state = AppState::demo();
        let result = state.apply(Command::Open {
            path: "/does/not/exist.hsshow".into(),
        });
        assert!(!result.ok);
        assert!(result.error.is_some());
    }
}
