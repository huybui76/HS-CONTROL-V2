//! Downloading the show from the main.
//!
//! A backup whose project hash differs fetches the bundle over the LAN and replaces its own
//! copy. Two rules make that safe:
//!
//! * Only when the transport is stopped. Replacing the cue list under a running show is how a
//!   show jumps.
//! * Never automatically while the backup is the one sending. A backup that took over is, for
//!   the moment, the main; downloading its project from a machine that is standing by would
//!   undo the takeover.
//!
//! The transfer is a plain HTTP/1.1 GET over a socket with a deadline, not a general HTTP client:
//! the URL is one of ours on the LAN, there is no TLS to negotiate and no redirect to follow, and
//! pulling a full client into the application for this would be the tail wagging the dog.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// How long a project download may take before it is abandoned. A bundle on a show LAN is
/// instantaneous; anything slower is a broken network, and a backup must not hang on it.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest bundle that will be accepted. A project with an hour of audio is tens of
/// megabytes; a hundred is a mistake or an attack.
pub const MAX_BUNDLE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("cannot reach {addr}: {source}")]
    Connect {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
    #[error("the download failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("the server answered {0}")]
    Status(u16),
    #[error("the answer is not an HTTP response")]
    NotHttp,
    #[error("the bundle is larger than {MAX_BUNDLE_BYTES} bytes")]
    TooLarge,
    #[error("the response ended before the body did")]
    Truncated,
}

/// Fetch the bundle from `addr`, path `/api/project`.
pub fn download_project(addr: SocketAddr) -> Result<Vec<u8>, SyncError> {
    let mut stream = TcpStream::connect_timeout(&addr, DOWNLOAD_TIMEOUT)
        .map_err(|source| SyncError::Connect { addr, source })?;
    stream.set_read_timeout(Some(DOWNLOAD_TIMEOUT))?;
    stream.set_write_timeout(Some(DOWNLOAD_TIMEOUT))?;

    let request = format!(
        "GET /api/project HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: */*\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;

    let mut response = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                response.extend_from_slice(&buffer[..n]);
                if response.len() > MAX_BUNDLE_BYTES {
                    return Err(SyncError::TooLarge);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(SyncError::Io(error)),
        }
    }
    parse_response(&response)
}

/// Split an HTTP/1.1 response and return the body.
fn parse_response(bytes: &[u8]) -> Result<Vec<u8>, SyncError> {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or(SyncError::NotHttp)?;
    let head = std::str::from_utf8(&bytes[..split]).map_err(|_| SyncError::NotHttp)?;
    let body = bytes[split + 4..].to_vec();

    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or(SyncError::NotHttp)?;
    let mut parts = status_line.split_whitespace();
    let _version = parts.next().ok_or(SyncError::NotHttp)?;
    let status: u16 = parts
        .next()
        .and_then(|code| code.parse().ok())
        .ok_or(SyncError::NotHttp)?;
    if !(200..300).contains(&status) {
        return Err(SyncError::Status(status));
    }

    // A Content-Length is honoured when present; without one the body is whatever arrived
    // before the connection closed, which is what `Connection: close` promises.
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        let length: usize = value.trim().parse().map_err(|_| SyncError::NotHttp)?;
        if length > MAX_BUNDLE_BYTES {
            return Err(SyncError::TooLarge);
        }
        if body.len() < length {
            return Err(SyncError::Truncated);
        }
        return Ok(body[..length].to_vec());
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    /// A server that answers one request with `response`, then closes.
    fn serve_once(response: &'static [u8]) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut scratch = [0u8; 1024];
                let _ = stream.read(&mut scratch);
                let _ = stream.write_all(response);
            }
        });
        addr
    }

    #[test]
    fn a_normal_response_yields_the_body() {
        let addr = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: application/octet-stream\r\n\r\nshowdata",
        );
        let body = download_project(addr).unwrap();
        assert_eq!(body, b"showdata");
    }

    #[test]
    fn the_body_is_cut_to_the_declared_length() {
        let addr = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nabcdefgh");
        assert_eq!(download_project(addr).unwrap(), b"abcd");
    }

    #[test]
    fn a_truncated_body_is_an_error_not_a_short_bundle() {
        let addr = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\nshort");
        assert!(matches!(download_project(addr), Err(SyncError::Truncated)));
    }

    #[test]
    fn a_refusal_is_reported_with_its_status() {
        let addr = serve_once(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        assert!(matches!(
            download_project(addr),
            Err(SyncError::Status(404))
        ));
    }

    #[test]
    fn something_that_is_not_http_is_refused() {
        assert!(matches!(
            parse_response(b"hello there"),
            Err(SyncError::NotHttp)
        ));
        assert!(matches!(
            parse_response(b"garbage\r\n\r\nbody"),
            Err(SyncError::NotHttp)
        ));
    }

    #[test]
    fn a_response_without_content_length_uses_the_whole_connection() {
        let addr = serve_once(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nwhole body here");
        assert_eq!(download_project(addr).unwrap(), b"whole body here");
    }

    #[test]
    fn a_closed_port_is_a_connect_error() {
        // Bind, learn the port, then close: the port is almost certainly free and refusing.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        assert!(matches!(
            download_project(addr),
            Err(SyncError::Connect { .. }) | Err(SyncError::Io(_))
        ));
    }
}
