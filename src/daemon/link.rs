//! A window's side: connecting to the daemon, starting it when none
//! answers or when it speaks an older protocol, and reconnecting when it
//! goes.

use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{env, thread};

use anyhow::{Context, Result, bail};

use super::{Build, FromDaemon, Here, PROTOCOL, Role, ToDaemon, folder, socket};
use crate::app::state::Carry;
use crate::session::Agent;

/// How long a client waits for a daemon it started to say `ready`.
const READY: Duration = Duration::from_secs(5);

/// The first wait before reconnecting, and the longest.
const BACKOFF: (Duration, Duration) = (Duration::from_millis(100), Duration::from_secs(2));

/// What a window shows when the daemon runs a newer protocol than its own.
/// The daemon will not admit this window, and this window must not stop it.
const OUTDATED: &str = "a newer rawr runs; quit this window and open rawr again";

/// What the link hands the window.
#[derive(Debug)]
pub(crate) enum Incoming {
    /// Connected and welcomed, at the start or again after a loss; `carry`
    /// is the view of the window a hand-off replaces, and `focused` reports
    /// whether Rex currently focuses the pane, when known.
    Connected {
        carry: Option<Carry>,
        focused: Option<bool>,
    },
    Message(FromDaemon),
    /// The connection went; the link is reconnecting.
    Lost(String),
    /// One line for the window's status bar.
    Notice(String),
}

/// What the outbound writer thread processes.
enum Outbound {
    Request(ToDaemon),
    /// Wakes the writer to exit when the reader side closes.
    Stop,
}

/// Sends requests to the daemon. A request sent while the link is down is
/// dropped; the window asks again on [`Incoming::Connected`].
#[derive(Debug, Clone)]
pub(crate) struct Link {
    requests: Sender<Outbound>,
}

impl Link {
    pub(crate) fn send(&self, request: ToDaemon) {
        let _ = self.requests.send(Outbound::Request(request));
    }
}

/// Starts the link: one thread keeps the connection, reading into `deliver`
/// and writing what [`Link::send`] queues.
pub(crate) fn start(
    view: Option<u64>,
    role: Role,
    deliver: impl Fn(Incoming) -> bool + Send + 'static,
) -> Result<Link> {
    let build = Build::current()?;
    let path = socket()?;
    let (requests, outbox) = mpsc::channel::<Outbound>();
    let stopper = requests.clone();
    thread::spawn(move || {
        keep(
            &path,
            &build,
            view,
            &role,
            &stopper,
            &Mutex::new(outbox),
            &deliver,
        );
    });
    Ok(Link { requests })
}

fn keep(
    path: &Path,
    build: &Build,
    mut view: Option<u64>,
    role: &Role,
    stopper: &Sender<Outbound>,
    outbox: &Mutex<Receiver<Outbound>>,
    deliver: &dyn Fn(Incoming) -> bool,
) {
    let mut wait = BACKOFF.0;
    loop {
        let why = match connect(path, build, view, role) {
            Ok(Connection::Welcomed(Welcomed {
                stream,
                view: id,
                carry,
                focused,
            })) => {
                wait = BACKOFF.0;
                // A reconnect asks for the same view.
                view = Some(id);
                // Requests queued while the link was down are stale. They go
                // before the window hears of the connection, so a request the
                // window sends because of it is not among them.
                drain(outbox);
                if !deliver(Incoming::Connected { carry, focused }) {
                    return;
                }
                match pump(stream, stopper, outbox, deliver) {
                    Some(why) => why,
                    None => return,
                }
            }
            // The daemon stays and so does the backoff: the window tries
            // again, in case that daemon goes.
            Ok(Connection::Outdated) => {
                if !deliver(Incoming::Notice(OUTDATED.to_owned())) {
                    return;
                }
                OUTDATED.to_owned()
            }
            Err(error) => format!("{error:#}"),
        };
        if !deliver(Incoming::Lost(why)) {
            return;
        }
        thread::sleep(wait);
        wait = (wait * 2).min(BACKOFF.1);
    }
}

/// Drops the requests waiting in `outbox`.
fn drain(outbox: &Mutex<Receiver<Outbound>>) {
    let held = outbox.lock().unwrap_or_else(PoisonError::into_inner);
    while held.try_recv().is_ok() {}
}

/// Moves messages both ways until the connection ends; `None` when the
/// window is gone.
fn pump(
    stream: UnixStream,
    stopper: &Sender<Outbound>,
    outbox: &Mutex<Receiver<Outbound>>,
    deliver: &dyn Fn(Incoming) -> bool,
) -> Option<String> {
    let Ok(mut writer) = stream.try_clone() else {
        return Some("copy the connection".to_owned());
    };
    thread::scope(|scope| {
        scope.spawn(move || {
            let outbox = outbox.lock().unwrap_or_else(PoisonError::into_inner);
            while let Ok(Outbound::Request(request)) = outbox.recv() {
                if write(&mut writer, &request).is_err() {
                    let _ = writer.shutdown(Shutdown::Both);
                    break;
                }
            }
        });
        let mut lines = BufReader::new(stream);
        let mut line = String::new();
        let why = loop {
            line.clear();
            match lines.read_line(&mut line) {
                Ok(0) => break Some("the rawr daemon closed the connection".to_owned()),
                Err(error) => break Some(format!("read from the rawr daemon: {error}")),
                Ok(_) => {}
            }
            let Ok(message) = serde_json::from_str(&line) else {
                continue;
            };
            if !deliver(Incoming::Message(message)) {
                break None;
            }
        };
        let _ = lines.get_ref().shutdown(Shutdown::Both);
        let _ = stopper.send(Outbound::Stop);
        why
    })
}

fn write(stream: &mut UnixStream, request: &ToDaemon) -> Result<()> {
    let mut line = serde_json::to_vec(request).context("write a request")?;
    line.push(b'\n');
    stream.write_all(&line).context("send a request")
}

/// Asks the running daemon to make the rawr window that runs in the pane
/// `block` replace itself with `claude --resume` for `agent`, after it
/// writes its pid to `marker`. Answers whether a window took the request.
///
/// It starts no daemon: with none running there is no window, and it answers
/// `false`, as it does for a daemon that runs another protocol, which no
/// window of this one is connected to.
///
/// # Errors
///
/// Fails when the daemon's answer does not come.
pub(crate) fn exec_in(block: &str, agent: &Agent, marker: &Path) -> Result<bool> {
    exec_in_at(&socket()?, &Build::current()?, block, agent, marker)
}

fn exec_in_at(
    path: &Path,
    build: &Build,
    block: &str,
    agent: &Agent,
    marker: &Path,
) -> Result<bool> {
    let Ok(stream) = UnixStream::connect(path) else {
        return Ok(false);
    };
    // The asker is no window: its hello names no pane, so the daemon never
    // picks it as the window of one.
    let Hello::Welcome(Welcomed {
        mut stream,
        view: _,
        carry: _,
        focused: _,
    }) = hello(stream, build, None, None, &Role::Full)?
    else {
        return Ok(false);
    };
    write(
        &mut stream,
        &ToDaemon::ExecIn {
            block: block.to_owned(),
            agent: agent.clone(),
            marker: marker.to_path_buf(),
        },
    )?;
    stream
        .set_read_timeout(Some(READY))
        .context("time the answer")?;
    // The panes and the link come first; only `execed` answers.
    for line in BufReader::new(stream).lines() {
        let line = line.context("read the answer of the rawr daemon")?;
        if let Ok(FromDaemon::Execed { sent }) = serde_json::from_str(&line) {
            return Ok(sent);
        }
    }
    bail!("the rawr daemon closed the connection before it answered")
}

/// What a try at connecting came to.
enum Connection {
    /// A connection to the running daemon, or to one this started.
    Welcomed(Welcomed),
    /// The daemon runs a newer protocol than this window and keeps running.
    Outdated,
}

fn connect(path: &Path, build: &Build, view: Option<u64>, role: &Role) -> Result<Connection> {
    let here = Here::current();
    if let Some(connection) = join(path, build, view, here.as_ref(), role)? {
        return Ok(connection);
    }
    let dir = folder()?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let lock = File::create(dir.join("start.lock")).context("open start.lock")?;
    lock.lock().context("wait for start.lock")?;
    // Another window may have started one while this one waited.
    if let Some(connection) = join(path, build, view, here.as_ref(), role)? {
        return Ok(connection);
    }
    spawn()?;
    let stream = UnixStream::connect(path).context("connect to the rawr daemon")?;
    match hello(stream, build, view, here, role)? {
        Hello::Welcome(welcomed) => Ok(Connection::Welcomed(welcomed)),
        Hello::Refused(..) => bail!("the rawr daemon it started refused this window"),
    }
}

/// Connects to the daemon that answers on `path`, if one does. An older
/// daemon that refuses this window is stopped, and the answer is `None`, as
/// it is when none answers: the caller then starts its own.
fn join(
    path: &Path,
    build: &Build,
    view: Option<u64>,
    here: Option<&Here>,
    role: &Role,
) -> Result<Option<Connection>> {
    let Ok(stream) = UnixStream::connect(path) else {
        return Ok(None);
    };
    match hello(stream, build, view, here.cloned(), role)? {
        Hello::Welcome(welcomed) => Ok(Some(Connection::Welcomed(welcomed))),
        Hello::Refused(stream, theirs) => match answer_refusal(stream, path, theirs)? {
            Refusal::Stopped => Ok(None),
            Refusal::Newer => Ok(Some(Connection::Outdated)),
        },
    }
}

/// What a refusal leaves this window to do.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    /// The daemon runs an older protocol, and has stopped.
    Stopped,
    /// The daemon runs a newer protocol, and keeps running.
    Newer,
}

/// Answers a daemon that refused this window and runs protocol `theirs`.
///
/// A daemon with an older protocol is asked to stop, and this waits for its
/// socket to go quiet. A newer one stays: this window is the old code, and
/// stopping the daemon would only start a fight with the windows that run
/// the new one.
fn answer_refusal(mut stream: UnixStream, path: &Path, theirs: u32) -> Result<Refusal> {
    match theirs.cmp(&PROTOCOL) {
        Ordering::Greater => Ok(Refusal::Newer),
        Ordering::Less => {
            write(&mut stream, &ToDaemon::Shutdown)?;
            drop(stream);
            let until = Instant::now() + READY;
            while UnixStream::connect(path).is_ok() {
                if Instant::now() > until {
                    bail!("the old rawr daemon did not stop");
                }
                thread::sleep(Duration::from_millis(50));
            }
            Ok(Refusal::Stopped)
        }
        Ordering::Equal => bail!("the rawr daemon refused a window of its own protocol"),
    }
}

/// A connection the daemon welcomed, with the window's view.
struct Welcomed {
    stream: UnixStream,
    view: u64,
    carry: Option<Carry>,
    focused: Option<bool>,
}

enum Hello {
    Welcome(Welcomed),
    /// The daemon's protocol.
    Refused(UnixStream, u32),
}

fn hello(
    mut stream: UnixStream,
    build: &Build,
    view: Option<u64>,
    here: Option<Here>,
    role: &Role,
) -> Result<Hello> {
    write(
        &mut stream,
        &ToDaemon::Hello {
            build: build.clone(),
            protocol: PROTOCOL,
            view,
            here,
            role: role.clone(),
        },
    )?;
    stream
        .set_read_timeout(Some(READY))
        .context("time the handshake")?;
    // Byte by byte: the daemon sends the panes right after the welcome, and
    // a buffered reader dropped here would take them with it.
    let mut line = Vec::new();
    let mut byte = [0_u8];
    while byte[0] != b'\n' {
        let read = Read::read(&mut stream, &mut byte).context("read the welcome")?;
        if read == 0 {
            bail!("the rawr daemon closed the connection");
        }
        line.push(byte[0]);
    }
    stream
        .set_read_timeout(None)
        .context("time the handshake")?;
    match serde_json::from_slice(&line).context("parse the welcome")? {
        FromDaemon::Welcome {
            view,
            carry,
            focused,
        } => Ok(Hello::Welcome(Welcomed {
            stream,
            view,
            carry,
            focused,
        })),
        FromDaemon::Refused { build: _, protocol } => Ok(Hello::Refused(stream, protocol)),
        FromDaemon::Exec {
            agent: _,
            marker: _,
        }
        | FromDaemon::Notice { text: _ }
        | FromDaemon::Panes { panes: _ }
        | FromDaemon::Link {
            state: _,
            reason: _,
        }
        | FromDaemon::Execed { sent: _ }
        | FromDaemon::Facts { path: _, facts: _ }
        | FromDaemon::Page {
            path: _,
            list: _,
            way: _,
            at: _,
            entries: _,
            more: _,
            failed: _,
        }
        | FromDaemon::Around {
            path: _,
            list: _,
            ask: _,
            entries: _,
            older: _,
            place: _,
            failed: _,
        }
        | FromDaemon::Hits {
            id: _,
            hits: _,
            read: _,
            total: _,
        } => bail!("the rawr daemon did not answer the hello"),
    }
}

/// Starts `rawr daemon` and waits for its `ready` line.
fn spawn() -> Result<()> {
    let exe = env::current_exe().context("find the rawr binary")?;
    let mut child = Command::new(exe)
        .arg("daemon")
        .current_dir("/")
        // The daemon serves every window, so it belongs to no pane: the pane
        // of the window that started it must not look like its own.
        .env_remove("REX_SESSION")
        .env_remove("REX_BLOCK")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("start the rawr daemon")?;
    let out = child.stdout.take().context("read the rawr daemon")?;
    let (said, heard) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(out).read_line(&mut line);
        let _ = said.send(line);
    });
    match heard.recv_timeout(READY) {
        Ok(line) if line.trim() == "ready" => Ok(()),
        Ok(_) => bail!("the rawr daemon stopped before it was ready"),
        Err(_) => bail!("the rawr daemon was not ready within 5 seconds"),
    }
}

#[cfg(test)]
mod tests;
