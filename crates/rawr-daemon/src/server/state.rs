//! Shared daemon hub state, admitted client queues, and hand-off tracking.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::AtomicU64,
        mpsc::{self, Sender},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Error, Result};
use rawr_core::{
    catalog::Found,
    memory,
    protocol::{Carry, FromDaemon, Here, Pane, Reach, Role, Visibility},
    session::Agent,
};

use super::workers::{Job, spawn_shared_workers};
use crate::cache::{ClosedGate, FactsCache};

/// How many outbound messages wait for one client before the daemon drops it.
pub(super) const QUEUE: usize = 64;

/// A search catalog and the modified time of `history.jsonl` it was loaded
/// at, if the file was there.
pub(super) type Catalog = (Option<SystemTime>, Arc<[Found]>);

/// What every client shares.
pub(super) struct Hub {
    pub(super) state: Mutex<State>,
    /// Bounded LRU cache of transcript readings; cleared when no active window
    /// remains.
    pub(super) facts: Mutex<FactsCache>,
    /// The search catalog, with the modified time of `history.jsonl` it was
    /// loaded at, so a prompt typed since loads it again.
    pub(super) catalog: Mutex<Option<Catalog>>,
    /// Keeps `watch_closed` asleep while zero full windows are connected.
    pub(super) closed_gate: ClosedGate,
    /// Non-blocking write end of the mux wakeup socket pair.
    pub(super) wake: Mutex<UnixStream>,
    /// Shared worker queues (one thread each for facts, pages, and search).
    pub(super) workers: Workers,
}

impl Hub {
    pub(super) fn wake(&self) {
        let mut wake = hold(&self.wake);
        let _ = wake.write(&[1_u8]);
    }

    pub(super) fn send_to(&self, client_id: u64, message: FromDaemon) -> bool {
        let ok = hold(&self.state).enqueue(client_id, message);
        self.wake();
        ok
    }

    /// Offers an in-progress `Facts` snapshot without disconnecting a slow
    /// client: coalesces with any queued `Facts` for the same path, or skips
    /// the intermediate snapshot when the client's queue is half full.
    pub(super) fn offer_facts(&self, client_id: u64, path: &Path, message: FromDaemon) -> bool {
        let (alive, queued) = hold(&self.state).offer_facts(client_id, path, message);
        if queued {
            self.wake();
        }
        alive
    }

    pub(super) fn evict_if_idle(&self, state: &State) {
        if !state.has_active_clients() {
            hold(&self.facts).clear();
            let dropped = hold(&self.catalog).take().is_some();
            if dropped {
                memory::reclaim();
            }
        }
    }
}

pub(super) struct Workers {
    pub(super) facts: Sender<FactsJob>,
    pub(super) pages: Sender<PageJob>,
    pub(super) searches: Sender<SearchJob>,
}

pub(super) struct FactsJob {
    pub(super) client_id: u64,
    pub(super) request_id: u64,
    pub(super) latest: Arc<AtomicU64>,
    pub(super) path: PathBuf,
}

pub(super) struct PageJob {
    pub(super) client_id: u64,
    pub(super) job: Job,
}

pub(super) struct SearchJob {
    pub(super) client_id: u64,
    pub(super) id: u64,
    pub(super) latest: Arc<AtomicU64>,
    pub(super) query: String,
    pub(super) pane: Option<String>,
}

impl SearchJob {
    pub(super) const fn new(
        client_id: u64,
        id: u64,
        latest: Arc<AtomicU64>,
        query: String,
        pane: Option<String>,
    ) -> Self {
        Self {
            client_id,
            id,
            latest,
            query,
            pane,
        }
    }
}

pub(super) struct State {
    /// The open panes and then the closed ones, as full windows get them.
    pub(super) panes: Vec<Pane>,
    /// The open panes, as the feed last sent them.
    pub(super) open: Vec<Pane>,
    /// Blocks currently focused in their Rex session's active window.
    pub(super) focused: HashSet<String>,
    /// The sessions written lately whose pane was closed, newest first.
    pub(super) closed: Vec<Agent>,
    pub(super) link: (Reach, Option<String>),
    pub(super) clients: BTreeMap<u64, Client>,
    pub(super) next: u64,
    /// Hand-offs waiting for their new window to draw, by view.
    pub(super) handoffs: HashMap<u64, Handoff>,
    /// The clients with a go-to under way, which take no other until it
    /// ends, so clicks in a row start one copy, not one each.
    pub(super) going: HashSet<u64>,
}

/// One admitted client's subscription, visibility, and bounded outbound queue.
pub(super) struct Client {
    pub(super) role: Role,
    pub(super) visibility: Visibility,
    pub(super) here: Option<Here>,
    /// Last pane delivered to a `StandIn` client so unchanged updates are
    /// skipped.
    pub(super) last_pane: Option<Pane>,
    /// Whether a `StandIn` missed a change to its own pane while `Idle`.
    pub(super) pending_pane: bool,
    pub(super) outbound: VecDeque<FromDaemon>,
    /// Set when `outbound` overflows `QUEUE`; the mux closes the socket and
    /// removes the client.
    pub(super) overflowed: bool,
}

impl Client {
    pub(super) fn new(role: Role, here: Option<Here>) -> Self {
        Self {
            role,
            visibility: Visibility::Active,
            here,
            last_pane: None,
            pending_pane: false,
            outbound: VecDeque::new(),
            overflowed: false,
        }
    }

    pub(super) fn push(&mut self, message: FromDaemon) -> bool {
        if self.overflowed {
            false
        } else if self.outbound.len() >= QUEUE {
            self.overflowed = true;
            self.outbound.clear();
            false
        } else {
            self.outbound.push_back(message);
            true
        }
    }
}

impl State {
    /// A daemon that has seen no feed and no client yet. IDs start at the
    /// wall clock in microseconds, so each daemon run uses its own range.
    pub(super) fn new() -> Self {
        Self {
            panes: Vec::new(),
            open: Vec::new(),
            focused: HashSet::new(),
            closed: Vec::new(),
            link: (Reach::Stale, Some("reading Rex".to_owned())),
            clients: BTreeMap::new(),
            next: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| u64::try_from(elapsed.as_micros()).ok())
                .unwrap_or(0),
            handoffs: HashMap::new(),
            going: HashSet::new(),
        }
    }

    /// Takes the client ID of a window that sent its hello, and returns it
    /// with the window's view: the view the hello kept, or the new ID.
    pub(super) fn admit(&mut self, kept: Option<u64>) -> (u64, u64) {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        (id, kept.unwrap_or(id))
    }

    pub(super) fn focused_for(&self, block: &str) -> Option<bool> {
        (self.link.0 == Reach::Live).then(|| self.focused.contains(block))
    }

    pub(super) fn has_active_clients(&self) -> bool {
        self.clients
            .values()
            .any(|client| !client.overflowed && client.visibility == Visibility::Active)
    }

    pub(super) fn enqueue(&mut self, id: u64, message: FromDaemon) -> bool {
        self.clients
            .get_mut(&id)
            .is_some_and(|client| client.push(message))
    }

    /// Offers an in-progress `Facts` update without triggering queue-overflow
    /// disconnect. Returns `(client_alive, woke_needed)`.
    pub(super) fn offer_facts(
        &mut self,
        id: u64,
        path: &Path,
        message: FromDaemon,
    ) -> (bool, bool) {
        let Some(client) = self
            .clients
            .get_mut(&id)
            .filter(|client| !client.overflowed)
        else {
            return (false, false);
        };
        let existing = client.outbound.iter().position(
            |queued| matches!(queued, FromDaemon::Facts { path: p, facts: _ } if p == path),
        );
        match existing {
            Some(index) => {
                if let Some(slot) = client.outbound.get_mut(index) {
                    *slot = message;
                }
                (true, true)
            }
            None if client.outbound.len() >= QUEUE / 2 => (true, false),
            None => {
                client.outbound.push_back(message);
                (true, true)
            }
        }
    }

    /// Tells the newest window that runs in the pane `block` to become
    /// `agent`, and returns whether there was one to tell.
    pub(super) fn exec_in(&mut self, block: &str, agent: Agent, marker: PathBuf) -> bool {
        let target = self
            .clients
            .iter()
            .filter(|(_, client)| {
                !client.overflowed && client.here.as_ref().is_some_and(|here| here.block == block)
            })
            .max_by_key(|(id, _)| **id)
            .map(|(id, _)| *id);
        target.is_some_and(|id| {
            self.enqueue(
                id,
                FromDaemon::Exec {
                    agent,
                    marker: Some(marker),
                },
            )
        })
    }

    /// Sends updated panes according to each client's `Role` and `Visibility`.
    /// A `StandIn` receives only its own pane when it actually changed and the
    /// stand-in is `Active`.
    pub(super) fn broadcast_panes(&mut self) {
        let panes = &self.panes;
        for client in self.clients.values_mut() {
            if client.overflowed {
                continue;
            }
            match &client.role {
                Role::Full => {
                    client.push(FromDaemon::Panes {
                        panes: panes.clone(),
                    });
                }
                Role::StandIn { block } => {
                    let current = panes.iter().find(|pane| pane.block_id == *block);
                    if current == client.last_pane.as_ref() {
                        continue;
                    }
                    if client.visibility == Visibility::Idle {
                        client.pending_pane = true;
                    } else {
                        client.last_pane = current.cloned();
                        client.pending_pane = false;
                        client.push(FromDaemon::Panes {
                            panes: current.cloned().into_iter().collect(),
                        });
                    }
                }
            }
        }
    }

    pub(super) fn broadcast_all(&mut self, message: &FromDaemon) {
        for client in self.clients.values_mut() {
            client.push(message.clone());
        }
    }

    /// Updates `id`'s visibility. When a `StandIn` transitions back to `Active`
    /// with a deferred pane update, queues its current pane immediately.
    pub(super) fn set_visibility(&mut self, id: u64, visibility: Visibility) {
        let panes = &self.panes;
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        client.visibility = visibility;
        if visibility == Visibility::Active
            && client.pending_pane
            && let Role::StandIn { block } = &client.role
        {
            let current = panes.iter().find(|pane| pane.block_id == *block);
            client.last_pane = current.cloned();
            client.pending_pane = false;
            client.push(FromDaemon::Panes {
                panes: current.cloned().into_iter().collect(),
            });
        }
    }
}

/// A floating window going to a pane in another tab: the copy the daemon
/// started there opens with `carry`, then takes over from `old`.
pub(super) struct Handoff {
    pub(super) carry: Carry,
    pub(super) old: Here,
    pub(super) target: String,
    /// The client of the window it replaces.
    pub(super) from: u64,
    /// Which go-to made it, so a deadline clears only its own hand-off.
    pub(super) ticket: u64,
}

/// Ends the hand-off of `view` made under `ticket`, and the go-to of client
/// `id` with it, when the hand-off is still waiting. Returns whether it did.
pub(super) fn expire(state: &mut State, view: u64, ticket: u64, id: u64) -> bool {
    if state
        .handoffs
        .get(&view)
        .is_none_or(|handoff| handoff.ticket != ticket)
    {
        return false;
    }
    state.handoffs.remove(&view);
    state.going.remove(&id);
    true
}

pub(super) fn notice(hub: &Hub, client_id: u64, error: &Error) {
    let _ = hub.send_to(
        client_id,
        FromDaemon::Notice {
            text: format!("{error:#}"),
        },
    );
}

pub(super) fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn start_hub() -> Result<(Arc<Hub>, UnixStream)> {
    let (wake_rx, wake_tx) = UnixStream::pair().context("create daemon wakeup pair")?;
    wake_rx
        .set_nonblocking(true)
        .context("set wakeup reader non-blocking")?;
    wake_tx
        .set_nonblocking(true)
        .context("set wakeup writer non-blocking")?;
    let (facts_tx, facts_rx) = mpsc::channel::<FactsJob>();
    let (pages_tx, pages_rx) = mpsc::channel::<PageJob>();
    let (searches_tx, searches_rx) = mpsc::channel::<SearchJob>();
    let hub = Arc::new(Hub {
        state: Mutex::new(State::new()),
        facts: Mutex::new(FactsCache::default()),
        catalog: Mutex::new(None),
        closed_gate: ClosedGate::default(),
        wake: Mutex::new(wake_tx),
        workers: Workers {
            facts: facts_tx,
            pages: pages_tx,
            searches: searches_tx,
        },
    });
    spawn_shared_workers(&hub, facts_rx, pages_rx, searches_rx);
    Ok((hub, wake_rx))
}

#[cfg(test)]
mod tests;
