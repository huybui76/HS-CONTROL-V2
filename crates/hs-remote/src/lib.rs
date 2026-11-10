//! `hs-remote`: the web remote.
//!
//! An iPad on the same LAN opens a single page served from the binary, sees the clock and the
//! cue list, and can drive the transport. The page is one HTML file assembled at startup from
//! the sources in `web/`: no build step, no CDN, no font fetch. Everything it needs is in the
//! binary, because a control surface that depends on the internet is not a control surface.
//!
//! # What this crate knows
//!
//! Nothing about the document. It talks to a [`Host`], which the desktop app implements over
//! its own state. That keeps the server testable with a fake host and keeps the wire format
//! free of the app's internals.
//!
//! # Wire protocol
//!
//! * `GET /api/state` — the whole UI state, the same JSON the desktop renders.
//! * `GET /api/clock` — the playback anchor: show position and the server monotonic reading
//!   it was taken at.
//! * `POST /api/cmd` — a command, PIN protected and rate limited.
//! * `GET /ws` — the clock at 10 Hz, a state push whenever the state changes, and NTP-style
//!   `ping`/`pong` so the client can align its clock with the server's.
//! * `GET /` and `GET /review` — the page; `/review` hides the controls.
//!
//! # Security
//!
//! Plain HTTP on the LAN, by design: certificates for a moving IP are a support problem, and
//! the operator is standing next to the machine. Control commands require a PIN unless the
//! project turns it off, and are rate limited per address so a stuck finger cannot flood the
//! core. The UI tells the operator the server is unencrypted.

pub mod discovery;
pub mod host;
pub mod protocol;
pub mod server;

pub use discovery::Advert;
pub use host::{ClockReading, Host, RemoteCommand};
pub use protocol::{ClockPayload, CommandRequest, CommandResponse, ServerMessage};
pub use server::{start, start_on, Config, Handle, ServerError};

/// Crate name, used by smoke tests and diagnostics.
pub const CRATE_NAME: &str = "hs-remote";

/// The page, with its styles and scripts inlined.
///
/// Assembled once: the sources stay separate files so they can be read and tested, and the
/// browser only ever sees one document.
pub fn page() -> &'static str {
    use std::sync::OnceLock;
    static PAGE: OnceLock<String> = OnceLock::new();
    PAGE.get_or_init(|| {
        include_str!("../../../apps/desktop/src/remote/index.html")
            .replace("{{STYLE}}", include_str!("../../../apps/desktop/src/remote/style.css"))
            // The two scripts are concatenated into one module: the page is a single file, so
            // there is no module graph to resolve and no separate request to fail.
            .replace(
                "{{SCRIPT}}",
                &format!(
                    "{}\n{}",
                    include_str!("../../../apps/desktop/src/remote/clock.js")
                        .replace("export ", ""),
                    include_str!("../../../apps/desktop/src/remote/app.js")
                        .replace("import { RemoteClock, formatCountdown, formatRemaining, formatTimecode } from './clock.js';", "")
                ),
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_one_document_with_everything_inlined() {
        let page = page();
        assert!(page.starts_with("<!doctype html>"));
        assert!(!page.contains("{{"), "no placeholder may survive assembly");
        // A remote that needs the network to look right is not a remote: no external
        // references of any kind.
        assert!(!page.contains("http://"), "no absolute http references");
        assert!(!page.contains("https://"), "no absolute https references");
        assert!(!page.contains("<link "), "no external stylesheets");
        assert!(
            !page.contains("src=\"/js"),
            "no script fetched from the server"
        );
        // The parts actually arrived.
        assert!(page.contains("RemoteClock"), "the clock script is inlined");
        assert!(page.contains("/ws"), "the app script is inlined");
        assert!(page.contains("--accent"), "the stylesheet is inlined");
    }

    #[test]
    fn the_review_page_uses_the_same_document() {
        // `/review` is a different route, not a different page: one document is easier to keep
        // consistent, and the script hides the controls when the path says so.
        assert!(page().contains("review"));
    }

    #[test]
    fn smoke() {
        assert_eq!(CRATE_NAME, "hs-remote");
    }
}
