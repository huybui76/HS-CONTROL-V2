//! HS Control desktop shell.
//!
//! P0 scope: a window, an `app_version` command, and a fake `clock` event at 30 Hz
//! so the UI plumbing can be verified before the real engine exists (P2+).

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Rate of the placeholder clock event.
pub const CLOCK_HZ: u32 = 30;

/// Payload of the `clock` event. Mirrors `ClockPayload` in `src/lib/bridge.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ClockPayload {
    /// Position in nanoseconds since the ticker started.
    pub ns: u64,
    /// Starts at 0 and grows by one per event.
    pub seq: u64,
}

/// Build the payload for tick number `seq` given the elapsed time since start.
pub fn clock_payload(seq: u64, elapsed: Duration) -> ClockPayload {
    let ns = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
    ClockPayload { ns, seq }
}

/// Version string reported to the UI.
pub fn version_string() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[tauri::command]
fn app_version() -> String {
    version_string()
}

fn spawn_fake_clock(app: AppHandle) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("fake-clock".into())
        .spawn(move || {
            let period = Duration::from_secs(1) / CLOCK_HZ;
            let start = Instant::now();
            let mut seq = 0u64;
            loop {
                // Absolute deadlines: a slow emit does not stretch the following periods.
                let deadline = start + period * u32::try_from(seq).unwrap_or(u32::MAX);
                if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                if app
                    .emit("clock", clock_payload(seq, start.elapsed()))
                    .is_err()
                {
                    tracing::warn!("clock emit failed, stopping fake clock");
                    return;
                }
                seq += 1;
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

    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_version])
        .setup(|app| {
            spawn_fake_clock(app.handle().clone())?;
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
    fn payload_converts_elapsed_to_ns() {
        let p = clock_payload(3, Duration::from_millis(1500));
        assert_eq!(
            p,
            ClockPayload {
                ns: 1_500_000_000,
                seq: 3
            }
        );
    }

    #[test]
    fn payload_serializes_with_expected_field_names() {
        let json = serde_json::to_value(clock_payload(1, Duration::from_nanos(42))).unwrap();
        assert_eq!(json, serde_json::json!({ "ns": 42, "seq": 1 }));
    }

    #[test]
    fn version_matches_cargo_package() {
        assert_eq!(version_string(), env!("CARGO_PKG_VERSION"));
        assert!(!version_string().is_empty());
    }
}
