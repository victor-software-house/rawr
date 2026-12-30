#![expect(
    clippy::unwrap_used,
    reason = "in-process fake Rex WebSocket server used only by test suites"
)]

//! A fake Rex server that replays a scripted control exchange for tests.
//!
//! A script is newline-delimited JSON steps: a message the client must send
//! next, a message the server sends, or a close.

use std::{
    collections::VecDeque,
    env, fs,
    io::ErrorKind,
    os::unix::net::UnixListener,
    path::PathBuf,
    process,
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use tungstenite::{
    Error as WsError, Message,
    handshake::server::{ErrorResponse, Request, Response},
    http::{HeaderValue, StatusCode, header::SEC_WEBSOCKET_PROTOCOL},
    protocol::{CloseFrame, frame::coding::CloseCode},
};

use crate::{Endpoint, assets};

/// Standard Rex revision-13 control WebSocket handshake script shared across
/// integration tests.
pub const HANDSHAKE: &str = assets::HANDSHAKE;

/// How long the fake server waits for the client before it fails the test.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// The next message the client sends.
    Expect(Value),
    /// A message the server sends.
    Send(Value),
    /// The server closes the connection with this status.
    Close { code: u16, reason: String },
}

fn script(parts: &[&str]) -> Vec<Step> {
    parts
        .iter()
        .flat_map(|part| part.lines())
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// A server on a Unix socket in a folder of its own, running a script on a
/// thread.
#[derive(Debug)]
pub struct FakeServer {
    dir: PathBuf,
    /// Socket endpoint clients connect to.
    pub endpoint: Endpoint,
    thread: JoinHandle<Result<()>>,
}

impl FakeServer {
    /// Starts a server that plays the lines of `parts`, in order.
    ///
    /// # Panics
    ///
    /// Panics if a script line is not valid JSON or if the temporary test
    /// directory or Unix socket cannot be created.
    #[must_use]
    pub fn start(name: &str, parts: &[&str]) -> Self {
        let steps = script(parts);
        let dir = env::temp_dir().join(format!("rawr-rex-{name}-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let thread = thread::spawn(move || serve(&listener, steps));
        Self {
            dir,
            endpoint: Endpoint::at(socket),
            thread,
        }
    }

    /// Returns an [`Endpoint`] pointing at an unbound socket path for testing
    /// unreachable-server fail-closed behavior.
    #[must_use]
    pub fn closed_endpoint(name: &str) -> Endpoint {
        Endpoint::at(
            env::temp_dir().join(format!("rawr-rex-{name}-{}-missing.sock", process::id())),
        )
    }

    /// Waits for the script to end, and fails if the client broke it. Drop the
    /// client first: the server waits for it to hang up.
    ///
    /// # Panics
    ///
    /// Panics if the fake server thread panicked, failed to match an expected
    /// message, or if the temporary socket directory cannot be removed.
    pub fn finish(self) {
        let outcome = self.thread.join().unwrap();
        fs::remove_dir_all(&self.dir).unwrap();
        outcome.unwrap();
    }
}

/// Accepts only `GET /api/control` that offers `rex.control.v1`, and answers
/// with that subprotocol.
fn accept_control(request: &Request, mut response: Response) -> Result<Response, ErrorResponse> {
    let offered = request
        .headers()
        .get(SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|name| name.trim() == "rex.control.v1"));
    if request.uri().path() != "/api/control" || !offered {
        let mut refusal = ErrorResponse::new(Some(
            "expected GET /api/control with rex.control.v1".to_owned(),
        ));
        *refusal.status_mut() = StatusCode::BAD_REQUEST;
        return Err(refusal);
    }
    response.headers_mut().insert(
        SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static("rex.control.v1"),
    );
    Ok(response)
}

/// Whether a failed write says the peer is gone.
fn hung_up(error: &WsError) -> bool {
    matches!(error, WsError::ConnectionClosed | WsError::AlreadyClosed)
        || matches!(
            error,
            WsError::Io(io) if matches!(io.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset)
        )
}

/// Ends the exchange after the client hung up. That is fine while only sends
/// and closes are left, since the client has stopped reading; a message the
/// script still expects from the client was never sent, and fails the test.
fn hung_up_with(left: impl IntoIterator<Item = Step>) -> Result<()> {
    let due: Vec<String> = left
        .into_iter()
        .filter_map(|step| match step {
            Step::Expect(message) => Some(message.to_string()),
            Step::Send(_) | Step::Close { code: _, reason: _ } => None,
        })
        .collect();
    ensure!(
        due.is_empty(),
        "the client hung up with {} expected message(s) unplayed: {}",
        due.len(),
        due.join(", ")
    );
    Ok(())
}

/// The outcome of a client that hangs up before the end of `parts`, which
/// start with the step it hung up on.
#[cfg(test)]
pub(super) fn after_hang_up(parts: &[&str]) -> Result<()> {
    hung_up_with(script(parts))
}

fn serve(listener: &UnixListener, steps: Vec<Step>) -> Result<()> {
    let mut steps = VecDeque::from(steps);
    let (stream, _) = listener.accept()?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let mut socket = tungstenite::accept_hdr(stream, accept_control)
        .map_err(|error| anyhow!("the fake server's handshake failed: {error}"))?;
    while let Some(step) = steps.pop_front() {
        match step {
            Step::Expect(expected) => {
                let message = socket.read()?;
                let Message::Text(text) = message else {
                    bail!("expected a text message from the client, got {message:?}");
                };
                let actual: Value = serde_json::from_str(text.as_str())?;
                ensure!(
                    actual == expected,
                    "the client sent {actual}, the script expected {expected}"
                );
            }
            Step::Send(message) => match socket.send(Message::text(message.to_string())) {
                Ok(()) => {}
                Err(error) if hung_up(&error) => return hung_up_with(steps),
                Err(error) => return Err(error.into()),
            },
            Step::Close { code, reason } => socket.close(Some(CloseFrame {
                code: CloseCode::from(code),
                reason: reason.into(),
            }))?,
        }
    }
    while socket.read().is_ok() {}
    Ok(())
}
