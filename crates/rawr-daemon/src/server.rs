//! The daemon's side: the lock, the socket, the Rex feed shared by every
//! client, a single `poll` socket multiplexer, and a constant set of shared
//! workers regardless of how many windows are connected.

mod conn;
mod dispatch;
mod mux;
mod state;
pub(crate) mod suspend;
mod workers;

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
#[cfg(test)]
use dispatch::resume_answer;
use mux::Mux;
use rawr_core::config::Config;
use rawr_core::protocol::{FromDaemon, Reach, folder, socket};
use rustix::process::setsid;
#[cfg(test)]
use state::{Client, Handoff, QUEUE, State, expire};
use state::{Hub, hold, start_hub};
#[cfg(test)]
use workers::{Job, answer_page, fresh};

use crate::feed::{self, Update};

/// How long the daemon waits before following Rex again after the feed ends.
const RETRY: Duration = Duration::from_secs(2);

/// Runs the daemon until a client asks it to shut down.
///
/// # Errors
///
/// Fails when another daemon holds the lock, or the socket cannot be bound.
pub fn run() -> Result<()> {
    // Out of the terminal's session, so closing the pane that started it
    // does not end it.
    let _ = setsid();
    let dir = folder()?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("restrict {}", dir.display()))?;
    let lock = File::create(dir.join("daemon.lock")).context("open daemon.lock")?;
    if lock.try_lock().is_err() {
        bail!("a rawr daemon already runs");
    }
    let path = socket()?;
    // The lock is held, so a socket file left behind belongs to no daemon.
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {}", path.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("restrict {}", path.display()))?;
    listener
        .set_nonblocking(true)
        .context("set daemon listener non-blocking")?;
    let (hub, wake_rx) = start_hub()?;
    {
        let hub = Arc::clone(&hub);
        thread::spawn(move || follow(&hub));
    }
    {
        // Closed sessions are scanned only while at least one full window is
        // connected; stand-ins never display closed sessions.
        let hub = Arc::clone(&hub);
        thread::spawn(move || watch_closed(&hub));
    }
    if let Ok(config) = Config::load()
        && config.suspend.after.is_some()
    {
        let hub = Arc::clone(&hub);
        let suspend_config = config.suspend;
        thread::spawn(move || suspend::run_auto_suspend(&hub, &suspend_config));
    }
    let mut out = io::stdout();
    writeln!(out, "ready").context("say ready")?;
    out.flush().context("say ready")?;
    let (_admit_tx, admit_rx) = mpsc::channel();
    let mut mux = Mux::new(hub, path, Some(listener), wake_rx, admit_rx);
    mux.run();
    drop(lock);
    Ok(())
}

/// Follows Rex for as long as the daemon runs, again after each end.
fn follow(hub: &Hub) {
    loop {
        let (send, receive) = mpsc::channel();
        let feed = thread::spawn(move || feed::run(&send));
        for update in receive {
            match update {
                Update::Panes {
                    panes: open,
                    focused,
                } => {
                    let mut state = hold(&hub.state);
                    state.open = open;
                    state.focused = focused;
                    state.panes = feed::with_closed(&state.open, &state.closed);
                    if state.link.0 != Reach::Live {
                        state.link = (Reach::Live, None);
                        state.broadcast_all(&FromDaemon::Link {
                            state: Reach::Live,
                            reason: None,
                        });
                    }
                    state.broadcast_panes();
                    drop(state);
                    hub.wake();
                }
                Update::Offline(why) => set_link(hub, Reach::Offline, why),
                Update::Stale(why) => set_link(hub, Reach::Stale, why),
            }
        }
        let _ = feed.join();
        thread::sleep(RETRY);
    }
}

/// Reads the sessions whose pane was closed every [`feed::CLOSED_EVERY`] while
/// at least one full client is connected, and sleeps indefinitely otherwise.
fn watch_closed(hub: &Hub) {
    loop {
        hub.closed_gate.wait_until_needed();
        let closed = feed::recent().unwrap_or_default();
        {
            let mut state = hold(&hub.state);
            let same = closed.len() == state.closed.len()
                && closed
                    .iter()
                    .zip(&state.closed)
                    .all(|(new, old)| new.session_id == old.session_id && new.title == old.title);
            if !same {
                state.closed = closed;
                state.panes = feed::with_closed(&state.open, &state.closed);
                if state.link.0 == Reach::Live {
                    state.broadcast_panes();
                    drop(state);
                    hub.wake();
                }
            }
        }
        let _ = hub.closed_gate.wait_interval(feed::CLOSED_EVERY);
    }
}

fn set_link(hub: &Hub, reach: Reach, why: String) {
    let mut state = hold(&hub.state);
    state.link = (reach, Some(why.clone()));
    state.broadcast_all(&FromDaemon::Link {
        state: reach,
        reason: Some(why),
    });
    drop(state);
    hub.wake();
}

#[cfg(test)]
mod tests;
