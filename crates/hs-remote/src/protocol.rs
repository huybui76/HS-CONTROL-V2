//! The wire format, and the rules for accepting a command.
//!
//! Kept separate from the server so the parsing, the PIN check and the rate limit can be
//! tested without sockets. Everything a client sends is untrusted: the numbers are parsed
//! from JSON (where a nanosecond position would otherwise lose precision as a float), the
//! PIN is compared in constant time, and the rate limiter is a plain token bucket because a
//! remote that is held in one hand still needs to be usable at a tap a second.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use hs_timecode::ShowTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::RemoteCommand;

/// Commands one address may send per second, as a sustained rate.
pub const COMMANDS_PER_SECOND: f64 = 8.0;
/// How much burst is allowed on top: a quick stop-then-play must not be refused.
pub const COMMAND_BURST: f64 = 12.0;

/// What the page posts to `/api/cmd`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    /// The command name, e.g. `play`.
    pub cmd: String,
    /// The control PIN, when the project has one.
    #[serde(default)]
    pub pin: Option<String>,
    /// Cue id for `trigger_cue`.
    #[serde(default)]
    pub cue: Option<u64>,
    /// Folder uid for `select_folder`.
    #[serde(default)]
    pub uid: Option<u64>,
    /// Position for `seek`, in nanoseconds as a string so JavaScript keeps precision.
    #[serde(default)]
    pub position: Option<String>,
    /// Frames for `nudge`.
    #[serde(default)]
    pub frames: Option<i64>,
}

/// What `/api/cmd` answers with.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CommandResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
        }
    }

    pub fn refused(why: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(why.into()),
        }
    }
}

/// The playback anchor as the client sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockPayload {
    /// Monotonic reading of the server, in nanoseconds, as a string.
    pub mono: String,
    /// Show position at that reading.
    pub show: String,
    pub playing: bool,
}

/// Anything the server pushes over the socket.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerMessage {
    /// The playback anchor. Sent at 10 Hz and on every transport change.
    Clock(ClockPayload),
    /// The UI state, sent when it changes.
    State { state: Value },
    /// The answer to a `ping`: the client's clock reading, echoed, plus the server's.
    ///
    /// The echo lets the client subtract the round trip: the server's reading corresponds to
    /// the moment halfway between sending and receiving, which is the best estimate available
    /// without a synchronised clock.
    Pong { client: f64, server: String },
}

/// Why a command was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The PIN was wrong or missing.
    Pin,
    /// Too many commands from this address.
    TooFast,
    /// The request does not name a command this build understands.
    UnknownCommand,
    /// A command that needs an argument did not get a usable one.
    BadArgument,
    /// The core refused it, with its reason.
    Refused(String),
}

impl Refusal {
    pub fn message(&self) -> String {
        match self {
            Self::Pin => "wrong or missing PIN".into(),
            Self::TooFast => "too many commands, slow down".into(),
            Self::UnknownCommand => "unknown command".into(),
            Self::BadArgument => "bad argument".into(),
            Self::Refused(why) => why.clone(),
        }
    }

    /// The HTTP status the refusal maps to.
    pub fn status(&self) -> u16 {
        match self {
            Self::Pin => 401,
            Self::TooFast => 429,
            Self::UnknownCommand | Self::BadArgument => 400,
            Self::Refused(_) => 422,
        }
    }
}

impl CommandRequest {
    /// Turn a request into a command, checking the arguments.
    pub fn command(&self) -> Result<RemoteCommand, Refusal> {
        match self.cmd.as_str() {
            "return_to_start" => Ok(RemoteCommand::ReturnToStart),
            "play" => Ok(RemoteCommand::Play),
            "pause" => Ok(RemoteCommand::Pause),
            "stop" => Ok(RemoteCommand::Stop),
            "next_cue" => Ok(RemoteCommand::NextCue),
            "trigger_cue" => Ok(RemoteCommand::TriggerCue {
                cue: self.cue.ok_or(Refusal::BadArgument)?,
            }),
            "select_folder" => Ok(RemoteCommand::SelectFolder {
                uid: self.uid.ok_or(Refusal::BadArgument)?,
            }),
            "seek" => {
                let raw = self.position.as_deref().ok_or(Refusal::BadArgument)?;
                let at: i64 = raw.parse().map_err(|_| Refusal::BadArgument)?;
                Ok(RemoteCommand::Seek {
                    position: ShowTime::from_nanos(at.max(0)),
                })
            }
            "nudge" => {
                let frames = self.frames.ok_or(Refusal::BadArgument)?;
                // A nudge is a gesture, not a transport: clamp it so a stuck button cannot
                // spin the playhead across the whole show.
                Ok(RemoteCommand::Nudge {
                    frames: frames.clamp(-1_000, 1_000),
                })
            }
            _ => Err(Refusal::UnknownCommand),
        }
    }
}

/// The PIN rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Pin {
    /// No PIN: any address on the LAN may control the show.
    #[default]
    Open,
    /// A 4 to 6 digit code.
    Digits(String),
}

impl Pin {
    /// Build a rule from the project's setting. A PIN that is not 4 to 6 digits is treated as
    /// "open" *and reported*, because silently accepting an unselectable PIN would lock the
    /// operator out of their own show.
    pub fn from_project(pin: Option<&str>) -> (Self, Option<String>) {
        match pin {
            None => (Self::Open, None),
            Some(text) => {
                let trimmed = text.trim();
                if trimmed.len() >= 4
                    && trimmed.len() <= 6
                    && trimmed.chars().all(|c| c.is_ascii_digit())
                {
                    (Self::Digits(trimmed.to_owned()), None)
                } else {
                    (
                        Self::Open,
                        Some(format!(
                            "the PIN {trimmed:?} is not 4 to 6 digits; controls are open"
                        )),
                    )
                }
            }
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    /// Check a supplied PIN. Compared without early exit so the answer does not leak the
    /// prefix through timing, which matters even on a LAN if someone is bored.
    pub fn accepts(&self, supplied: Option<&str>) -> bool {
        match self {
            Self::Open => true,
            Self::Digits(expected) => {
                let Some(supplied) = supplied else {
                    return false;
                };
                let a = expected.as_bytes();
                let b = supplied.as_bytes();
                if a.len() != b.len() {
                    return false;
                }
                let mut diff = 0u8;
                for (x, y) in a.iter().zip(b) {
                    diff |= x ^ y;
                }
                diff == 0
            }
        }
    }
}

/// A per-address token bucket.
///
/// One bucket per address, refilled at [`COMMANDS_PER_SECOND`] and capped at
/// [`COMMAND_BURST`]. A remote held in a hand taps a few times a second; a loop that hammers
/// the endpoint drains its own bucket and nobody else's.
#[derive(Debug)]
pub struct RateLimit {
    buckets: std::collections::HashMap<IpAddr, Bucket>,
    rate: f64,
    burst: f64,
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self::new(COMMANDS_PER_SECOND, COMMAND_BURST)
    }
}

impl RateLimit {
    pub fn new(rate: f64, burst: f64) -> Self {
        Self {
            buckets: std::collections::HashMap::new(),
            rate: rate.max(0.001),
            burst: burst.max(1.0),
        }
    }

    /// Take a token for `who` at `now`. `false` means "too fast".
    pub fn allow(&mut self, who: SocketAddr, now: Instant) -> bool {
        let bucket = self.buckets.entry(who.ip()).or_insert(Bucket {
            tokens: self.burst,
            at: now,
        });
        let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.rate).min(self.burst);
        bucket.at = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Forget addresses that have refilled completely: they cost nothing to forget and the
    /// map would otherwise grow with every tablet that ever connected.
    pub fn forget_idle(&mut self, now: Instant) {
        let rate = self.rate;
        let burst = self.burst;
        self.buckets.retain(|_, bucket| {
            let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
            bucket.tokens + elapsed * rate < burst
        });
    }

    pub fn tracked(&self) -> usize {
        self.buckets.len()
    }
}

/// How long before an idle socket is dropped, so a tablet that went to sleep does not hold a
/// task forever.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(600);

#[cfg(test)]
mod tests {
    use super::*;

    fn request(cmd: &str) -> CommandRequest {
        CommandRequest {
            cmd: cmd.into(),
            pin: None,
            cue: None,
            uid: None,
            position: None,
            frames: None,
        }
    }

    #[test]
    fn every_page_command_parses() {
        assert_eq!(request("play").command(), Ok(RemoteCommand::Play));
        assert_eq!(request("pause").command(), Ok(RemoteCommand::Pause));
        assert_eq!(request("stop").command(), Ok(RemoteCommand::Stop));
        assert_eq!(
            request("return_to_start").command(),
            Ok(RemoteCommand::ReturnToStart)
        );
        assert_eq!(request("next_cue").command(), Ok(RemoteCommand::NextCue));
        assert_eq!(
            CommandRequest {
                cue: Some(7),
                ..request("trigger_cue")
            }
            .command(),
            Ok(RemoteCommand::TriggerCue { cue: 7 })
        );
        assert_eq!(
            CommandRequest {
                uid: Some(2),
                ..request("select_folder")
            }
            .command(),
            Ok(RemoteCommand::SelectFolder { uid: 2 })
        );
        assert_eq!(
            CommandRequest {
                position: Some("1500000000".into()),
                ..request("seek")
            }
            .command(),
            Ok(RemoteCommand::Seek {
                position: ShowTime::from_millis(1_500)
            })
        );
        assert_eq!(
            CommandRequest {
                frames: Some(-1),
                ..request("nudge")
            }
            .command(),
            Ok(RemoteCommand::Nudge { frames: -1 })
        );
    }

    #[test]
    fn a_position_keeps_nanosecond_precision_that_a_json_number_would_lose() {
        // 2^53 + 1: the smallest integer a JSON double cannot hold. Sent as a string, it
        // survives.
        let at = "9007199254740993";
        let parsed = CommandRequest {
            position: Some(at.into()),
            ..request("seek")
        }
        .command()
        .unwrap();
        let RemoteCommand::Seek { position } = parsed else {
            panic!("not a seek");
        };
        assert_eq!(position.as_nanos().to_string(), at);
    }

    #[test]
    fn a_missing_argument_is_refused() {
        assert_eq!(request("trigger_cue").command(), Err(Refusal::BadArgument));
        assert_eq!(
            request("select_folder").command(),
            Err(Refusal::BadArgument)
        );
        assert_eq!(request("seek").command(), Err(Refusal::BadArgument));
        assert_eq!(request("nudge").command(), Err(Refusal::BadArgument));
        assert_eq!(
            CommandRequest {
                position: Some("soon".into()),
                ..request("seek")
            }
            .command(),
            Err(Refusal::BadArgument)
        );
    }

    #[test]
    fn an_unknown_command_is_refused() {
        assert_eq!(
            request("launch_rocket").command(),
            Err(Refusal::UnknownCommand)
        );
    }

    #[test]
    fn a_negative_seek_lands_at_zero_instead_of_going_backwards() {
        let parsed = CommandRequest {
            position: Some("-5000".into()),
            ..request("seek")
        }
        .command()
        .unwrap();
        assert_eq!(
            parsed,
            RemoteCommand::Seek {
                position: ShowTime::ZERO
            }
        );
    }

    #[test]
    fn a_stuck_nudge_button_is_clamped() {
        let parsed = CommandRequest {
            frames: Some(1_000_000),
            ..request("nudge")
        }
        .command()
        .unwrap();
        assert_eq!(parsed, RemoteCommand::Nudge { frames: 1_000 });
    }

    #[test]
    fn a_pin_of_four_to_six_digits_is_accepted() {
        assert_eq!(
            Pin::from_project(Some("1234")).0,
            Pin::Digits("1234".into())
        );
        assert_eq!(
            Pin::from_project(Some("123456")).0,
            Pin::Digits("123456".into())
        );
        assert_eq!(
            Pin::from_project(Some(" 1234 ")).0,
            Pin::Digits("1234".into())
        );
    }

    #[test]
    fn a_bad_pin_opens_the_controls_and_says_so() {
        for bad in ["123", "1234567", "abcd", ""] {
            let (pin, warning) = Pin::from_project(Some(bad));
            assert!(pin.is_open(), "{bad} should have been refused as a PIN");
            assert!(warning.is_some(), "{bad} should be reported");
        }
    }

    #[test]
    fn no_pin_means_open_and_quiet() {
        let (pin, warning) = Pin::from_project(None);
        assert!(pin.is_open());
        assert!(warning.is_none());
    }

    #[test]
    fn the_pin_check_accepts_the_right_code_and_nothing_else() {
        let pin = Pin::Digits("4321".into());
        assert!(pin.accepts(Some("4321")));
        assert!(!pin.accepts(Some("4322")));
        assert!(!pin.accepts(Some("432")));
        assert!(!pin.accepts(Some("43210")));
        assert!(!pin.accepts(None));
        assert!(Pin::Open.accepts(None));
    }

    #[test]
    fn the_rate_limit_allows_a_burst_then_enforces_the_rate() {
        let mut limit = RateLimit::new(8.0, 12.0);
        let who: SocketAddr = "10.0.0.5:1000".parse().unwrap();
        let start = Instant::now();
        // The burst goes through.
        for i in 0..12 {
            assert!(
                limit.allow(who, start + Duration::from_millis(i)),
                "burst command {i} refused"
            );
        }
        // And then it stops.
        assert!(!limit.allow(who, start + Duration::from_millis(13)));
        // A second of patience buys eight more.
        let later = start + Duration::from_millis(13) + Duration::from_secs(1);
        assert!(limit.allow(who, later));
    }

    #[test]
    fn one_hammering_address_does_not_starve_another() {
        let mut limit = RateLimit::new(8.0, 12.0);
        let noisy: SocketAddr = "10.0.0.5:1000".parse().unwrap();
        let quiet: SocketAddr = "10.0.0.6:1000".parse().unwrap();
        let start = Instant::now();
        for _ in 0..100 {
            let _ = limit.allow(noisy, start);
        }
        assert!(
            limit.allow(quiet, start),
            "a quiet address keeps its bucket"
        );
    }

    #[test]
    fn idle_addresses_are_forgotten() {
        let mut limit = RateLimit::new(8.0, 12.0);
        let who: SocketAddr = "10.0.0.5:1000".parse().unwrap();
        let start = Instant::now();
        assert!(limit.allow(who, start));
        assert_eq!(limit.tracked(), 1);
        limit.forget_idle(start + Duration::from_secs(10));
        assert_eq!(limit.tracked(), 0);
    }

    #[test]
    fn refusals_carry_a_usable_status() {
        assert_eq!(Refusal::Pin.status(), 401);
        assert_eq!(Refusal::TooFast.status(), 429);
        assert_eq!(Refusal::BadArgument.status(), 400);
        assert_eq!(Refusal::UnknownCommand.status(), 400);
        assert_eq!(Refusal::Refused("x".into()).status(), 422);
        assert_eq!(Refusal::Pin.message(), "wrong or missing PIN");
    }
}
