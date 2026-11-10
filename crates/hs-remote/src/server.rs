//! The HTTP and WebSocket server.
//!
//! One task owns the listening socket; each connection gets a task of its own. The state and
//! the clock come from a [`Host`], so this module has no dependency on the app.
//!
//! The socket pushes two things at different rates for a reason: the clock at 10 Hz, because
//! that is all a client needs to interpolate the playhead at 60 fps, and the state only when
//! it changes, because a cue list is large and does not move while the show plays.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::host::Host;
use crate::protocol::{
    ClockPayload, CommandRequest, CommandResponse, Pin, RateLimit, Refusal, ServerMessage,
};

/// The clock push rate. The page interpolates at 60 fps, so ten readings a second is plenty
/// and leaves the LAN quiet.
pub const CLOCK_HZ: u64 = 10;

/// How long `start` waits for the listener to bind. Binding is immediate on a LAN; a wait
/// means the address is not ours.
const BIND_TIMEOUT: Duration = Duration::from_secs(5);

/// Everything the server needs to start.
#[derive(Debug, Clone)]
pub struct Config {
    /// Where to listen. `0.0.0.0` binds every interface, which is what a tablet needs.
    pub bind: IpAddr,
    pub port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
            port: 4040,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
    #[error("the server stopped: {0}")]
    Stopped(String),
}

/// A running server.
///
/// Dropping it stops the listener and the tasks it started. The socket lives as long as the
/// handle, which is what makes "turn the remote off" mean something.
#[derive(Debug)]
pub struct Handle {
    addr: SocketAddr,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    clients: Arc<AtomicU64>,
}

impl Handle {
    /// The address actually bound. With port 0 this is the port the OS chose, which is how the
    /// tests avoid colliding with each other.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// How many sockets are open. Shown in the desktop panel so the operator knows whether the
    /// iPad is connected.
    pub fn clients(&self) -> u64 {
        self.clients.load(Ordering::Relaxed)
    }

    /// Stop listening. Idempotent.
    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        self.task.abort();
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Shared across the whole server.
struct Shared {
    host: Arc<dyn Host>,
    pin: Pin,
    limits: tokio::sync::Mutex<RateLimit>,
    page: &'static str,
    clients: Arc<AtomicU64>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("pin", &self.pin)
            .field("clients", &self.clients.load(Ordering::Relaxed))
            .finish()
    }
}

/// Start on the given address. `pin` comes from the project; `None` leaves controls open.
pub async fn start_on(
    config: Config,
    host: Arc<dyn Host>,
    pin: Pin,
) -> Result<Handle, ServerError> {
    let addr = SocketAddr::new(config.bind, config.port);
    let listener = tokio::time::timeout(BIND_TIMEOUT, TcpListener::bind(addr))
        .await
        .map_err(|_| ServerError::Stopped("the bind timed out".into()))?
        .map_err(|source| ServerError::Bind { addr, source })?;
    let addr = listener
        .local_addr()
        .map_err(|source| ServerError::Bind { addr, source })?;

    let clients = Arc::new(AtomicU64::new(0));
    let (pings, _) = broadcast::channel::<ServerMessage>(64);
    let shared = Arc::new(Shared {
        host: Arc::clone(&host),
        pin,
        limits: tokio::sync::Mutex::new(RateLimit::default()),
        page: crate::page(),
        clients: Arc::clone(&clients),
    });

    let router = Router::new()
        .route("/", get(index))
        .route("/review", get(index))
        .route("/api/state", get(api_state))
        .route("/api/clock", get(api_clock))
        .route("/api/cmd", post(api_command))
        .route("/api/project", get(api_project))
        .route("/ws", get(ws_upgrade))
        .route("/health", get(health))
        .with_state(Arc::clone(&shared));

    let (shutdown, mut stop) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let server = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = (&mut stop).await;
        });
        if let Err(e) = server.await {
            tracing::error!(%e, "remote server stopped");
        }
    });

    // The clock pusher. One task for the whole server, not one per socket: the reading is the
    // same for every client.
    tokio::spawn(clock_pusher(Arc::clone(&host), pings));

    Ok(Handle {
        addr,
        shutdown: Some(shutdown),
        task,
        clients,
    })
}

/// Start with the project's settings.
pub async fn start(
    host: Arc<dyn Host>,
    enabled: bool,
    port: u16,
) -> Result<Option<Handle>, ServerError> {
    if !enabled {
        return Ok(None);
    }
    let config = Config {
        port,
        ..Config::default()
    };
    start_on(config, host, Pin::Open).await.map(Some)
}

/// Broadcasts the clock so the socket tasks can relay it. The channel is created per server;
/// the sender is kept alive by this task for the life of the server.
async fn clock_pusher(host: Arc<dyn Host>, sender: broadcast::Sender<ServerMessage>) {
    let period = Duration::from_millis(1_000 / CLOCK_HZ);
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        // No subscribers is not an error: the show may have no tablet attached.
        let _ = sender.send(ServerMessage::Clock(clock_payload(&*host)));
    }
}

fn clock_payload(host: &dyn Host) -> ClockPayload {
    let reading = host.clock();
    ClockPayload {
        mono: reading.mono.to_string(),
        show: reading.show.as_nanos().to_string(),
        playing: reading.playing,
    }
}

async fn index(State(shared): State<Arc<Shared>>, path: Option<Path<String>>) -> Response {
    let _ = path;
    let mut response = Html(shared.page).into_response();
    // The page changes only when the app does, and a cached remote is a remote showing last
    // week's cue list. No caching at all is the safe answer on a LAN.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, must-revalidate"),
    );
    response
}

async fn health() -> impl IntoResponse {
    Json(json!({ "ok": true }))
}

async fn api_state(State(shared): State<Arc<Shared>>) -> Response {
    let body = shared.host.state_json();
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The bundle, for a backup on the LAN. No PIN: a machine that can read the cue list can
/// already read the show, and the download is read-only.
async fn api_project(State(shared): State<Arc<Shared>>) -> Response {
    match shared.host.project_bytes() {
        Some(bytes) => {
            let mut response = bytes.into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        None => (
            StatusCode::NOT_FOUND,
            "this node does not share its project",
        )
            .into_response(),
    }
}

async fn api_clock(State(shared): State<Arc<Shared>>) -> impl IntoResponse {
    Json(clock_payload(&*shared.host))
}

async fn api_command(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(who): ConnectInfo<SocketAddr>,
    Json(request): Json<CommandRequest>,
) -> Response {
    let outcome = apply_command(&shared, who, request).await;
    match outcome {
        Ok(()) => (StatusCode::OK, Json(CommandResponse::ok())).into_response(),
        Err(refusal) => {
            let status = StatusCode::from_u16(refusal.status()).unwrap_or(StatusCode::BAD_REQUEST);
            (status, Json(CommandResponse::refused(refusal.message()))).into_response()
        }
    }
}

async fn apply_command(
    shared: &Shared,
    who: SocketAddr,
    request: CommandRequest,
) -> Result<(), Refusal> {
    if !shared.pin.accepts(request.pin.as_deref()) {
        return Err(Refusal::Pin);
    }
    {
        let mut limits = shared.limits.lock().await;
        let now = Instant::now();
        if !limits.allow(who, now) {
            return Err(Refusal::TooFast);
        }
        limits.forget_idle(now);
    }
    let command = request.command()?;
    shared.host.apply(command).map_err(Refusal::Refused)
}

async fn ws_upgrade(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(who): ConnectInfo<SocketAddr>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let _ = who;
    upgrade.on_upgrade(move |socket| ws_session(socket, shared))
}

/// One client.
///
/// The session sends the current state and clock immediately, then relays the clock as it is
/// pushed and the state whenever its revision moves. Incoming text is a JSON message: `ping`
/// is answered with `pong`, and everything else is ignored, because the socket is a
/// read-mostly channel: commands go over HTTP where the PIN and the rate limit live.
async fn ws_session(mut socket: WebSocket, shared: Arc<Shared>) {
    let was = shared.clients.fetch_add(1, Ordering::Relaxed);
    tracing::debug!(clients = was + 1, "remote connected");
    let guard = ClientGuard {
        clients: Arc::clone(&shared.clients),
    };

    // First the state, so a page that connects mid-show is complete before it draws anything.
    let hello = ServerMessage::State {
        state: shared.host.state(),
    };
    if send(&mut socket, &hello).await.is_err() {
        return;
    }
    let clock = ServerMessage::Clock(clock_payload(&*shared.host));
    if send(&mut socket, &clock).await.is_err() {
        return;
    }

    let mut emitted_revision = shared.host.revision();
    let mut ticker = tokio::time::interval(Duration::from_millis(1_000 / CLOCK_HZ));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut idle = Instant::now();

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                // State first: a client that only reads the clock would otherwise draw a cue
                // list from before the operator's last edit.
                let revision = shared.host.revision();
                if revision != emitted_revision {
                    emitted_revision = revision;
                    let message = ServerMessage::State { state: shared.host.state() };
                    if send(&mut socket, &message).await.is_err() {
                        break;
                    }
                }
                let message = ServerMessage::Clock(clock_payload(&*shared.host));
                if send(&mut socket, &message).await.is_err() {
                    break;
                }
                if idle.elapsed() > crate::protocol::IDLE_TIMEOUT {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        idle = Instant::now();
                        if let Some(reply) = handle_text(&text, &*shared.host) {
                            if send(&mut socket, &reply).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {
                        idle = Instant::now();
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Binary(_))) => {}
                }
            }
        }
    }
    drop(guard);
    tracing::debug!("remote disconnected");
}

/// Answer a client message. Returns nothing when there is nothing to say.
fn handle_text(text: &str, host: &dyn Host) -> Option<ServerMessage> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match value.get("kind").and_then(serde_json::Value::as_str)? {
        "ping" => {
            let client = value.get("client").and_then(serde_json::Value::as_f64)?;
            Some(ServerMessage::Pong {
                client,
                server: host.clock().mono.to_string(),
            })
        }
        _ => None,
    }
}

struct ClientGuard {
    clients: Arc<AtomicU64>,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.clients.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{ClockReading, RemoteCommand};
    use hs_timecode::ShowTime;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct FakeHost {
        applied: Mutex<Vec<RemoteCommand>>,
        revision: AtomicU64,
        playing: Mutex<bool>,
        refuse: Mutex<Option<String>>,
    }

    impl Host for FakeHost {
        fn state(&self) -> serde_json::Value {
            json!({
                "revision": self.revision.load(Ordering::Relaxed),
                "projectName": "Fake",
                "folder": null,
                "transport": { "state": "stopped" }
            })
        }

        fn clock(&self) -> ClockReading {
            ClockReading {
                mono: 1_000_000_000,
                show: ShowTime::from_millis(4_000),
                playing: *self.playing.lock().unwrap(),
            }
        }

        fn apply(&self, command: RemoteCommand) -> Result<(), String> {
            if let Some(why) = self.refuse.lock().unwrap().clone() {
                return Err(why);
            }
            self.applied.lock().unwrap().push(command.clone());
            if command == RemoteCommand::Play {
                *self.playing.lock().unwrap() = true;
            }
            self.revision.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn revision(&self) -> u64 {
            self.revision.load(Ordering::Relaxed)
        }
    }

    async fn serve(host: Arc<FakeHost>, pin: Pin) -> Handle {
        start_on(
            Config {
                bind: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port: 0,
            },
            host,
            pin,
        )
        .await
        .expect("server starts")
    }

    #[tokio::test]
    async fn the_page_and_the_api_answer() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let base = format!("http://{}", server.addr());

        let page = reqwest::get(format!("{base}/")).await.unwrap();
        assert_eq!(page.status(), 200);
        let body = page.text().await.unwrap();
        assert!(body.starts_with("<!doctype html>"));
        assert!(!body.contains("{{"));

        let review = reqwest::get(format!("{base}/review")).await.unwrap();
        assert_eq!(review.status(), 200, "/review serves the same page");

        let state = reqwest::get(format!("{base}/api/state")).await.unwrap();
        assert_eq!(state.status(), 200);
        let json: serde_json::Value = state.json().await.unwrap();
        assert_eq!(json["projectName"], "Fake");

        let clock = reqwest::get(format!("{base}/api/clock")).await.unwrap();
        let json: serde_json::Value = clock.json().await.unwrap();
        assert_eq!(json["show"], "4000000000");
        assert_eq!(json["mono"], "1000000000");
        assert_eq!(json["playing"], false);

        let health = reqwest::get(format!("{base}/health")).await.unwrap();
        assert_eq!(health.status(), 200);
    }

    #[tokio::test]
    async fn a_command_reaches_the_host() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("http://{}/api/cmd", server.addr()))
            .json(&json!({ "cmd": "play" }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(
            host.applied.lock().unwrap().as_slice(),
            &[RemoteCommand::Play]
        );
    }

    #[tokio::test]
    async fn the_pin_is_enforced_on_commands_but_not_on_reading() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Digits("1234".into())).await;
        let client = reqwest::Client::new();
        let url = format!("http://{}/api/cmd", server.addr());

        let refused = client
            .post(&url)
            .json(&json!({ "cmd": "play" }))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 401);

        let wrong = client
            .post(&url)
            .json(&json!({ "cmd": "play", "pin": "9999" }))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401);

        let accepted = client
            .post(&url)
            .json(&json!({ "cmd": "play", "pin": "1234" }))
            .send()
            .await
            .unwrap();
        assert_eq!(accepted.status(), 200);

        // Reading is free: a review page needs no PIN.
        let state = reqwest::get(format!("http://{}/api/state", server.addr()))
            .await
            .unwrap();
        assert_eq!(state.status(), 200);
    }

    #[tokio::test]
    async fn a_core_refusal_comes_back_with_its_reason() {
        let host = Arc::new(FakeHost::default());
        *host.refuse.lock().unwrap() = Some("the folder is gone".into());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let response = reqwest::Client::new()
            .post(format!("http://{}/api/cmd", server.addr()))
            .json(&json!({ "cmd": "play" }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 422);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"], "the folder is gone");
    }

    #[tokio::test]
    async fn an_unknown_command_is_a_bad_request() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let response = reqwest::Client::new()
            .post(format!("http://{}/api/cmd", server.addr()))
            .json(&json!({ "cmd": "explode" }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert!(host.applied.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_rate_limit_refuses_a_flood() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let url = format!("http://{}/api/cmd", server.addr());
        let client = reqwest::Client::new();
        let mut refused = 0;
        for _ in 0..40 {
            let response = client
                .post(&url)
                .json(&json!({ "cmd": "next_cue" }))
                .send()
                .await
                .unwrap();
            if response.status() == 429 {
                refused += 1;
            }
        }
        assert!(refused > 0, "a flood must be refused");
        assert!(
            host.applied.lock().unwrap().len() < 40,
            "the flood must not all reach the core"
        );
    }

    #[tokio::test]
    async fn the_socket_sends_the_state_and_the_clock_and_answers_ping() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message as ClientMessage;

        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let url = format!("ws://{}/ws", server.addr());
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();

        // The first two messages are the state and the clock, in that order.
        let first = next_json(&mut socket).await;
        assert_eq!(first["kind"], "state");
        assert_eq!(first["state"]["projectName"], "Fake");
        let second = next_json(&mut socket).await;
        assert_eq!(second["kind"], "clock");
        assert_eq!(second["show"], "4000000000");

        // The clock keeps coming at 10 Hz.
        let third = next_json(&mut socket).await;
        assert_eq!(third["kind"], "clock");

        // Ping is answered with the client's own reading echoed, so it can subtract the trip.
        socket
            .send(ClientMessage::Text(
                json!({ "kind": "ping", "client": 1234.5 })
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let pong = loop {
            let message = next_json(&mut socket).await;
            if message["kind"] == "pong" {
                break message;
            }
        };
        assert_eq!(pong["client"], 1234.5);
        assert_eq!(pong["server"], "1000000000");
    }

    #[tokio::test]
    async fn a_state_change_reaches_the_socket_without_a_new_connection() {
        let host = Arc::new(FakeHost::default());
        let server = serve(Arc::clone(&host), Pin::Open).await;
        let url = format!("ws://{}/ws", server.addr());
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();

        let _hello = next_json(&mut socket).await;
        let _clock = next_json(&mut socket).await;

        // The operator does something in the desktop window.
        host.apply(RemoteCommand::Play).unwrap();

        // Within a tick or two the page hears about it.
        let mut saw_state = false;
        for _ in 0..30 {
            let message = next_json(&mut socket).await;
            if message["kind"] == "state" {
                assert_eq!(message["state"]["revision"], 1);
                saw_state = true;
                break;
            }
        }
        assert!(saw_state, "an edited show must reach the remote");
    }

    #[tokio::test]
    async fn the_project_is_served_to_a_backup_and_refused_when_it_is_not_shared() {
        struct Sharing(Option<Vec<u8>>);
        impl Host for Sharing {
            fn state(&self) -> serde_json::Value {
                json!({ "revision": 0 })
            }
            fn clock(&self) -> ClockReading {
                ClockReading {
                    mono: 0,
                    show: ShowTime::ZERO,
                    playing: false,
                }
            }
            fn apply(&self, _command: RemoteCommand) -> Result<(), String> {
                Ok(())
            }
            fn revision(&self) -> u64 {
                0
            }
            fn project_bytes(&self) -> Option<Vec<u8>> {
                self.0.clone()
            }
        }

        let shared = Arc::new(Sharing(Some(b"a bundle".to_vec())));
        let mut server = start_on(
            Config {
                bind: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port: 0,
            },
            shared,
            Pin::Open,
        )
        .await
        .unwrap();
        let response = reqwest::get(format!("http://{}/api/project", server.addr()))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"a bundle");
        server.stop();

        let closed = Arc::new(Sharing(None));
        let server = start_on(
            Config {
                bind: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port: 0,
            },
            closed,
            Pin::Open,
        )
        .await
        .unwrap();
        let response = reqwest::get(format!("http://{}/api/project", server.addr()))
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }

    /// A port another program already holds is a startup failure the panel must be able to
    /// explain, not a panic and not a silently dead remote.
    #[tokio::test]
    async fn a_busy_port_is_reported_as_a_start_failure() {
        let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let host = Arc::new(FakeHost::default());
        let result = start_on(
            Config {
                bind: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                port,
            },
            host,
            Pin::Open,
        )
        .await;
        let error = result.expect_err("the port is taken");
        assert!(error.to_string().contains("cannot listen"), "{error}");
    }

    #[tokio::test]
    async fn dropping_the_handle_closes_the_listener() {
        let host = Arc::new(FakeHost::default());
        let mut server = serve(Arc::clone(&host), Pin::Open).await;
        let addr = server.addr();
        assert!(reqwest::get(format!("http://{addr}/health")).await.is_ok());
        server.stop();
        // The task is aborted; the port stops accepting. A brief retry covers the scheduling
        // gap between aborting a task and the socket actually closing.
        let mut closed = false;
        for _ in 0..20 {
            if reqwest::get(format!("http://{addr}/health")).await.is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(closed, "the port must stop answering");
    }

    async fn next_json(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> serde_json::Value {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as ClientMessage;
        loop {
            let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .expect("the socket went quiet")
                .expect("the socket closed")
                .expect("a socket error");
            if let ClientMessage::Text(text) = message {
                return serde_json::from_str(&text).expect("valid JSON");
            }
        }
    }
}
