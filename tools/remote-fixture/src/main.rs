//! A stand-in for the desktop app, for the remote's browser tests.
//!
//! Starts `hs-remote` with a fake host: three cues, a clock that runs, and a record of every
//! command that arrived. The browser test can then assert on what the *core* received, not on
//! what the page says it did.
//!
//! Two extra endpoints exist for the test only: `GET /__applied` lists the commands that
//! arrived and `POST /__reset` clears them. They are outside the protocol the page knows, so
//! they cannot be mistaken for part of it.
//!
//! Usage: `cargo run -p remote-fixture -- [port]`

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::extract::State;
use axum::routing::{get, post};
use axum::Router;
use hs_remote::host::{ClockReading, Host, RemoteCommand};
use hs_remote::{Config, RemoteCommand as Command};
use hs_timecode::ShowTime;
use serde_json::json;

/// The fake show: three cues and a folder, enough for the page to render something real.
struct Fixture {
    applied: Mutex<Vec<String>>,
    revision: AtomicU64,
    started: Instant,
    playing: Mutex<bool>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            applied: Mutex::new(Vec::new()),
            revision: AtomicU64::new(1),
            started: Instant::now(),
            playing: Mutex::new(false),
        }
    }

    /// The show position: a stopped show sits at zero, a playing one runs from the start.
    fn position(&self) -> ShowTime {
        let playing = *self.playing.lock().unwrap();
        if playing {
            ShowTime::from_nanos(
                i64::try_from(self.started.elapsed().as_nanos()).unwrap_or(i64::MAX),
            )
        } else {
            ShowTime::ZERO
        }
    }
}

impl Host for Fixture {
    fn state(&self) -> serde_json::Value {
        let playing = *self.playing.lock().unwrap();
        json!({
            "revision": self.revision.load(Ordering::Relaxed),
            "projectName": "Fixture show",
            "fps": "25",
            "folder": {
                "uid": 1,
                "id": "SONG_1",
                "name": "Fixture",
                "offset": "0",
                "color": "#6fa8ff",
                "lanes": [{ "id": 2, "name": "V1", "kind": "video", "locked": false, "height": 48 }],
                "cues": [
                    { "id": 10, "lane": 2, "name": "Intro", "start": "1000000000", "dur": "1000000000",
                      "muted": false, "address": "/a", "target": "all", "mode": "trigger",
                      "color": "#6fa8ff", "note": "" },
                    { "id": 11, "lane": 2, "name": "Verse", "start": "3000000000", "dur": "1000000000",
                      "muted": false, "address": "/b", "target": "all", "mode": "trigger",
                      "color": "#3dffa0", "note": "" },
                    { "id": 12, "lane": 2, "name": "Chorus", "start": "6000000000", "dur": "1000000000",
                      "muted": false, "address": "/c", "target": "all", "mode": "trigger",
                      "color": "#ffd166", "note": "" }
                ],
                "clips": []
            },
            "folders": [{ "uid": 1, "id": "SONG_1", "name": "Fixture", "color": "#6fa8ff" }],
            "transport": {
                "state": if playing { "playing" } else { "stopped" },
                "seq": 0,
                "anchor": { "mono": "0", "show": "0" },
                "folderUid": 1
            },
            "status": {
                "resolume": { "alive": 1, "known": 1 },
                "ltc": "none",
                "audio": { "device": "fixture", "ok": true },
                "backup": "off",
                "dirty": false
            },
            "folderEnd": "7000000000",
            "nextCue": { "id": 10, "name": "Intro", "start": "1000000000" },
            "panel": {
                "outputs": [],
                "midi": { "inputs": [], "outputs": [], "input": null, "open": false },
                "osc": { "bind": "0.0.0.0:7000", "running": true, "learning": false,
                         "received": 0, "learned": [] },
                "automation": {
                    "autoTrigger": true, "ltcEnabled": false, "ltcOffset": "0",
                    "ltcDevice": null, "ltcChannel": 0, "ltcOpen": false, "ltcFrames": 0,
                    "recording": false
                },
                "remote": {
                    "enabled": true, "port": 18080, "url": "http://127.0.0.1:18080",
                    "running": true, "clients": 0, "pinRequired": false
                },
                "assets": [],
                "problems": [],
                "backup": "off",
                "autosaves": []
            }
        })
    }

    fn clock(&self) -> ClockReading {
        ClockReading {
            mono: u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            show: self.position(),
            playing: *self.playing.lock().unwrap(),
        }
    }

    fn apply(&self, command: Command) -> Result<(), String> {
        let label = match &command {
            RemoteCommand::TriggerCue { cue } => format!("trigger_cue:{cue}"),
            other => other.name().to_owned(),
        };
        self.applied.lock().unwrap().push(label);
        self.revision.fetch_add(1, Ordering::Relaxed);
        match command {
            RemoteCommand::Play => *self.playing.lock().unwrap() = true,
            RemoteCommand::Pause | RemoteCommand::Stop | RemoteCommand::ReturnToStart => {
                *self.playing.lock().unwrap() = false;
            }
            _ => {}
        }
        Ok(())
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(18_080);
    let fixture = Arc::new(Fixture::new());

    let mut server = hs_remote::start_on(
        Config {
            bind: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            port,
        },
        Arc::clone(&fixture) as Arc<dyn Host>,
        hs_remote::protocol::Pin::Open,
    )
    .await
    .expect("the fixture server starts");
    let addr = server.addr();
    println!("remote-fixture: http://{addr}");

    // The test's own endpoints, on a second port so the remote's routes stay exactly what the
    // protocol says they are.
    let test_port = port.saturating_add(1);
    let test_addr = std::net::SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), test_port);
    let router = Router::new()
        .route("/__applied", get(applied))
        .route("/__reset", post(reset))
        .with_state(Arc::clone(&fixture));
    let listener = tokio::net::TcpListener::bind(test_addr)
        .await
        .expect("the fixture control port binds");
    println!("remote-fixture control: http://{test_addr}");
    axum::serve(listener, router).await.expect("control server");

    server.stop();
}

async fn applied(State(fixture): State<Arc<Fixture>>) -> axum::Json<Vec<String>> {
    axum::Json(fixture.applied.lock().unwrap().clone())
}

async fn reset(State(fixture): State<Arc<Fixture>>) -> axum::Json<serde_json::Value> {
    fixture.applied.lock().unwrap().clear();
    axum::Json(json!({ "ok": true }))
}
