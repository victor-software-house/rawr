//! The daemon's side: the lock, the socket, the Rex feed shared by every
//! client, a single `poll` socket multiplexer, and a constant set of shared
//! workers regardless of how many windows are connected.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{process, thread};

use anyhow::{Context, Error, Result, anyhow, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::setsid;

use super::cache::{ClosedGate, FactsCache};
use super::{
    Build, FromDaemon, Here, PROTOCOL, Reach, Role, ToDaemon, Visibility, actions, folder, socket,
};
use crate::app::facts::{self, EntryId, List, Way};
use crate::app::feed::{self, Pane, Update};
use crate::app::state::Carry;
use crate::catalog::{self, Found};
use crate::memory;
use crate::resume::{self, Asked, Focus, Resumed, SessionId};
use crate::session::{self, Agent};

/// How many outbound messages wait for one client before the daemon drops it.
const QUEUE: usize = 64;

/// Maximum serialized request line accepted from a client before dropping it.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Maximum per-connection write buffer kept allocated between flushes.
const KEPT_WRITE_BYTES: usize = 32 * 1024;

/// Maximum time a freshly connected client may wait before finishing `Hello`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll interval while a handshake or refused connection awaits timeout.
const HANDSHAKE_POLL: Timespec = Timespec {
    tv_sec: 1,
    tv_nsec: 0,
};

/// How long the daemon waits before following Rex again after the feed ends.
const RETRY: Duration = Duration::from_secs(2);

/// How long a go-to waits for the copy it started to take over before the
/// daemon gives up on the hand-off.
const HANDOFF_WAIT: Duration = Duration::from_secs(10);

/// How often a transcript being read sends what it has found so far.
const SEND_EVERY: Duration = Duration::from_millis(50);

/// Shared worker counts (constant regardless of how many windows connect).
const FACTS_WORKERS: usize = 2;
const SEARCH_WORKERS: usize = 2;

/// A search catalog and the modified time of `history.jsonl` it was loaded
/// at, if the file was there.
type Catalog = (Option<SystemTime>, Arc<[Found]>);

/// What every client shares.
struct Hub {
    build: Build,
    state: Mutex<State>,
    /// Bounded LRU cache of transcript readings; cleared when no active window
    /// remains.
    facts: Mutex<FactsCache>,
    /// The search catalog, with the modified time of `history.jsonl` it was
    /// loaded at, so a prompt typed since loads it again.
    catalog: Mutex<Option<Catalog>>,
    /// Keeps `watch_closed` asleep while zero full windows are connected.
    closed_gate: ClosedGate,
    /// Non-blocking write end of the mux wakeup socket pair.
    wake: Mutex<UnixStream>,
    /// Shared worker queues (one thread each for facts, pages, and search).
    workers: Workers,
}

impl Hub {
    fn wake(&self) {
        let mut wake = hold(&self.wake);
        let _ = wake.write(&[1_u8]);
    }

    fn send_to(&self, client_id: u64, message: FromDaemon) -> bool {
        let ok = hold(&self.state).enqueue(client_id, message);
        self.wake();
        ok
    }

    /// Offers an in-progress `Facts` snapshot without disconnecting a slow
    /// client: coalesces with any queued `Facts` for the same path, or skips
    /// the intermediate snapshot when the client's queue is half full.
    fn offer_facts(&self, client_id: u64, path: &Path, message: FromDaemon) -> bool {
        let (alive, queued) = hold(&self.state).offer_facts(client_id, path, message);
        if queued {
            self.wake();
        }
        alive
    }

    fn evict_if_idle(&self, state: &State) {
        if !state.has_active_clients() {
            hold(&self.facts).clear();
            let mut catalog = hold(&self.catalog);
            if catalog.take().is_some() {
                memory::reclaim();
            }
        }
    }
}

struct Workers {
    facts: Sender<FactsJob>,
    pages: Sender<PageJob>,
    searches: Sender<SearchJob>,
}

struct FactsJob {
    client_id: u64,
    request_id: u64,
    latest: Arc<AtomicU64>,
    path: PathBuf,
}

struct PageJob {
    client_id: u64,
    job: Job,
}

struct SearchJob {
    client_id: u64,
    id: u64,
    latest: Arc<AtomicU64>,
    query: String,
    pane: Option<String>,
}

struct State {
    /// The open panes and then the closed ones, as full windows get them.
    panes: Vec<Pane>,
    /// The open panes, as the feed last sent them.
    open: Vec<Pane>,
    /// Blocks currently focused in their Rex session's active window.
    focused: HashSet<String>,
    /// The sessions written lately whose pane was closed, newest first.
    closed: Vec<Agent>,
    link: (Reach, Option<String>),
    clients: HashMap<u64, Client>,
    next: u64,
    /// Hand-offs waiting for their new window to draw, by view.
    handoffs: HashMap<u64, Handoff>,
    /// The clients with a go-to under way, which take no other until it
    /// ends, so clicks in a row start one copy, not one each.
    going: HashSet<u64>,
}

/// One admitted client's subscription, visibility, and bounded outbound queue.
struct Client {
    role: Role,
    visibility: Visibility,
    here: Option<Here>,
    /// Last pane delivered to a `StandIn` client so unchanged updates are
    /// skipped.
    last_pane: Option<Pane>,
    /// Whether a `StandIn` missed a change to its own pane while `Idle`.
    pending_pane: bool,
    outbound: VecDeque<FromDaemon>,
    /// Set when `outbound` overflows `QUEUE`; the mux closes the socket and
    /// removes the client.
    overflowed: bool,
}

impl Client {
    fn new(role: Role, here: Option<Here>) -> Self {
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

    fn push(&mut self, message: FromDaemon) -> bool {
        if self.overflowed {
            return false;
        }
        if self.outbound.len() >= QUEUE {
            self.overflowed = true;
            self.outbound.clear();
            return false;
        }
        self.outbound.push_back(message);
        true
    }
}

impl State {
    /// A daemon that has seen no feed and no client yet. IDs start at the
    /// wall clock in microseconds, so each daemon run uses its own range.
    fn new() -> Self {
        Self {
            panes: Vec::new(),
            open: Vec::new(),
            focused: HashSet::new(),
            closed: Vec::new(),
            link: (Reach::Stale, Some("reading Rex".to_owned())),
            clients: HashMap::new(),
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
    fn admit(&mut self, kept: Option<u64>) -> (u64, u64) {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        (id, kept.unwrap_or(id))
    }

    fn focused_for(&self, block: &str) -> Option<bool> {
        (self.link.0 == Reach::Live).then(|| self.focused.contains(block))
    }

    fn has_active_clients(&self) -> bool {
        self.clients
            .values()
            .any(|client| !client.overflowed && client.visibility == Visibility::Active)
    }

    fn enqueue(&mut self, id: u64, message: FromDaemon) -> bool {
        self.clients
            .get_mut(&id)
            .is_some_and(|client| client.push(message))
    }

    /// Offers an in-progress `Facts` update without triggering queue-overflow
    /// disconnect. Returns `(client_alive, woke_needed)`.
    fn offer_facts(&mut self, id: u64, path: &Path, message: FromDaemon) -> (bool, bool) {
        let Some(client) = self.clients.get_mut(&id) else {
            return (false, false);
        };
        if client.overflowed {
            return (false, false);
        }
        if let Some(existing) = client
            .outbound
            .iter_mut()
            .find(|queued| matches!(queued, FromDaemon::Facts { path: p, .. } if p == path))
        {
            *existing = message;
            return (true, true);
        }
        if client.outbound.len() >= QUEUE / 2 {
            return (true, false);
        }
        client.outbound.push_back(message);
        (true, true)
    }

    /// Tells the newest window that runs in the pane `block` to become
    /// `agent`, and returns whether there was one to tell.
    fn exec_in(&mut self, block: &str, agent: Agent, marker: PathBuf) -> bool {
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
    fn broadcast_panes(&mut self) {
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

    fn broadcast_all(&mut self, message: &FromDaemon) {
        for client in self.clients.values_mut() {
            client.push(message.clone());
        }
    }

    /// Updates `id`'s visibility. When a `StandIn` transitions back to `Active`
    /// with a deferred pane update, queues its current pane immediately.
    fn set_visibility(&mut self, id: u64, visibility: Visibility) {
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
struct Handoff {
    carry: Carry,
    old: Here,
    target: String,
    /// The client of the window it replaces.
    from: u64,
    /// Which go-to made it, so a deadline clears only its own hand-off.
    ticket: u64,
}

/// Ends the hand-off of `view` made under `ticket`, and the go-to of client
/// `id` with it, when the hand-off is still waiting. Returns whether it did.
fn expire(state: &mut State, view: u64, ticket: u64, id: u64) -> bool {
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

fn notice(hub: &Hub, client_id: u64, error: &anyhow::Error) {
    let _ = hub.send_to(
        client_id,
        FromDaemon::Notice {
            text: format!("{error:#}"),
        },
    );
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start_hub(build: Build) -> Result<(Arc<Hub>, UnixStream)> {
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
        build,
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

fn spawn_shared_workers(
    hub: &Arc<Hub>,
    facts_rx: Receiver<FactsJob>,
    pages_rx: Receiver<PageJob>,
    searches_rx: Receiver<SearchJob>,
) {
    let facts_rx = Arc::new(Mutex::new(facts_rx));
    for _ in 0..FACTS_WORKERS {
        let hub = Arc::clone(hub);
        let rx = Arc::clone(&facts_rx);
        thread::spawn(move || {
            loop {
                let Ok(job) = hold(&rx).recv() else {
                    break;
                };
                if job.latest.load(Ordering::Acquire) != job.request_id {
                    continue;
                }
                read_facts(&hub, job.client_id, &job.latest, (job.request_id, job.path));
            }
        });
    }
    {
        let hub = Arc::clone(hub);
        thread::spawn(move || {
            for job in pages_rx {
                let answer = answer_page(job.job);
                let _ = hub.send_to(job.client_id, answer);
            }
        });
    }
    let searches_rx = Arc::new(Mutex::new(searches_rx));
    for _ in 0..SEARCH_WORKERS {
        let hub = Arc::clone(hub);
        let rx = Arc::clone(&searches_rx);
        thread::spawn(move || {
            loop {
                let Ok(job) = hold(&rx).recv() else {
                    break;
                };
                if job.latest.load(Ordering::Acquire) != job.id {
                    continue;
                }
                search(
                    &hub,
                    job.client_id,
                    &job.latest,
                    (job.id, job.query, job.pane),
                );
            }
        });
    }
}

/// Runs the daemon until a client asks it to shut down.
///
/// # Errors
///
/// Fails when another daemon holds the lock, or the socket cannot be bound.
pub(crate) fn run() -> Result<()> {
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
    let (hub, wake_rx) = start_hub(Build::current()?)?;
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

/// Lifecycle phase of a multiplexed client socket.
enum Phase {
    Handshake {
        accepted_at: Instant,
    },
    Refused {
        peer_newer: bool,
        refused_at: Instant,
    },
    Admitted {
        id: u64,
        view: u64,
        here: Option<Here>,
        role: Role,
        asked: Arc<AtomicU64>,
        generation: Arc<AtomicU64>,
    },
}

struct Conn {
    stream: UnixStream,
    read_buf: Vec<u8>,
    write_buf: Vec<u8>,
    write_pos: usize,
    phase: Phase,
    closed: bool,
}

impl Conn {
    fn new(stream: UnixStream) -> Self {
        Self {
            stream,
            read_buf: Vec::new(),
            write_buf: Vec::new(),
            write_pos: 0,
            phase: Phase::Handshake {
                accepted_at: Instant::now(),
            },
            closed: false,
        }
    }

    const fn has_pending_write(&self) -> bool {
        self.write_pos < self.write_buf.len()
    }

    fn queue_message(&mut self, message: &FromDaemon) {
        if serde_json::to_writer(&mut self.write_buf, message).is_ok() {
            self.write_buf.push(b'\n');
        }
    }

    fn flush_writes(&mut self) {
        while self.write_pos < self.write_buf.len() {
            match self.stream.write(&self.write_buf[self.write_pos..]) {
                Ok(0) => {
                    self.closed = true;
                    return;
                }
                Ok(written) => self.write_pos += written,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.closed = true;
                    return;
                }
            }
        }
        if self.write_pos == self.write_buf.len() {
            self.write_pos = 0;
            if self.write_buf.capacity() > KEPT_WRITE_BYTES {
                self.write_buf = Vec::new();
            } else {
                self.write_buf.clear();
            }
        }
    }

    fn read_lines(&mut self) -> Vec<Vec<u8>> {
        let mut lines = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(read) => {
                    self.read_buf.extend_from_slice(&chunk[..read]);
                    while let Some(newline) = self.read_buf.iter().position(|&byte| byte == b'\n') {
                        let line: Vec<u8> = self.read_buf.drain(..=newline).collect();
                        lines.push(line);
                    }
                    if self.read_buf.len() > MAX_LINE_BYTES {
                        self.closed = true;
                        break;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.closed = true;
                    break;
                }
            }
        }
        if self.read_buf.is_empty() && self.read_buf.capacity() > KEPT_WRITE_BYTES {
            self.read_buf = Vec::new();
        }
        lines
    }
}

/// Single-threaded `poll` multiplexer for all client connections.
struct Mux {
    hub: Arc<Hub>,
    socket_path: PathBuf,
    listener: Option<UnixListener>,
    wake_rx: UnixStream,
    admit_rx: Receiver<UnixStream>,
    conns: Vec<Conn>,
}

impl Mux {
    const fn new(
        hub: Arc<Hub>,
        socket_path: PathBuf,
        listener: Option<UnixListener>,
        wake_rx: UnixStream,
        admit_rx: Receiver<UnixStream>,
    ) -> Self {
        Self {
            hub,
            socket_path,
            listener,
            wake_rx,
            admit_rx,
            conns: Vec::new(),
        }
    }

    fn run(&mut self) {
        loop {
            self.drain_wake();
            self.accept_injected();
            loop {
                let more_queued = self.drain_outbound();
                self.flush_and_prune();
                if !more_queued || !self.any_ready_for_more_outbound() {
                    break;
                }
            }

            let has_transient = self
                .conns
                .iter()
                .any(|conn| matches!(conn.phase, Phase::Handshake { .. } | Phase::Refused { .. }));
            let timeout = has_transient.then_some(HANDSHAKE_POLL);
            let (ready_listener, events) = self.poll_once(timeout.as_ref());
            if ready_listener {
                self.accept_listener();
            }
            for (index, revents) in events.into_iter().enumerate() {
                if index >= self.conns.len() {
                    break;
                }
                if revents.contains(PollFlags::OUT) {
                    self.conns[index].flush_writes();
                }
                if revents.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                    let lines = self.conns[index].read_lines();
                    for line in lines {
                        self.handle_line(index, &line);
                        if self.conns[index].closed {
                            break;
                        }
                    }
                }
                if revents.intersects(PollFlags::ERR | PollFlags::NVAL) {
                    self.conns[index].closed = true;
                }
            }
            self.expire_transients();
        }
    }

    fn drain_wake(&mut self) {
        let mut scratch = [0_u8; 64];
        loop {
            match self.wake_rx.read(&mut scratch) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock
                        || error.kind() == ErrorKind::Interrupted =>
                {
                    break;
                }
                Err(_) => break,
            }
        }
    }

    fn accept_injected(&mut self) {
        while let Ok(stream) = self.admit_rx.try_recv() {
            if stream.set_nonblocking(true).is_ok() {
                self.conns.push(Conn::new(stream));
            }
        }
    }

    fn accept_listener(&mut self) {
        let Some(listener) = &self.listener else {
            return;
        };
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if stream.set_nonblocking(true).is_ok() {
                        self.conns.push(Conn::new(stream));
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }

    fn drain_outbound(&mut self) -> bool {
        let mut state = hold(&self.hub.state);
        let mut more_queued = false;
        for conn in &mut self.conns {
            let Phase::Admitted { id, .. } = conn.phase else {
                continue;
            };
            let Some(client) = state.clients.get_mut(&id) else {
                conn.closed = true;
                continue;
            };
            if client.overflowed {
                conn.closed = true;
                continue;
            }
            while conn.write_buf.len() < KEPT_WRITE_BYTES
                && let Some(message) = client.outbound.pop_front()
            {
                conn.queue_message(&message);
            }
            if !client.outbound.is_empty() {
                more_queued = true;
            }
        }
        more_queued
    }

    fn any_ready_for_more_outbound(&self) -> bool {
        let state = hold(&self.hub.state);
        self.conns.iter().any(|conn| {
            !conn.closed
                && !conn.has_pending_write()
                && matches!(
                    conn.phase,
                    Phase::Admitted { id, .. }
                        if state
                            .clients
                            .get(&id)
                            .is_some_and(|client| !client.overflowed && !client.outbound.is_empty())
                )
        })
    }

    fn flush_and_prune(&mut self) {
        let mut dropped = Vec::new();
        for (index, conn) in self.conns.iter_mut().enumerate() {
            if !conn.closed {
                conn.flush_writes();
            }
            if matches!(
                conn.phase,
                Phase::Refused {
                    peer_newer: false,
                    ..
                }
            ) && !conn.has_pending_write()
            {
                conn.closed = true;
            }
            if conn.closed {
                dropped.push(index);
            }
        }
        if dropped.is_empty() {
            return;
        }
        for index in dropped.into_iter().rev() {
            let conn = self.conns.swap_remove(index);
            let _ = conn.stream.shutdown(Shutdown::Both);
            if let Phase::Admitted { id, role, .. } = conn.phase {
                let mut state = hold(&self.hub.state);
                state.clients.remove(&id);
                state.going.remove(&id);
                if matches!(role, Role::Full) {
                    self.hub.closed_gate.leave_full();
                }
                self.hub.evict_if_idle(&state);
            }
        }
    }

    fn expire_transients(&mut self) {
        let now = Instant::now();
        for conn in &mut self.conns {
            match conn.phase {
                Phase::Handshake { accepted_at }
                    if now.saturating_duration_since(accepted_at) >= HANDSHAKE_TIMEOUT =>
                {
                    conn.closed = true;
                }
                Phase::Refused { refused_at, .. }
                    if now.saturating_duration_since(refused_at) >= HANDSHAKE_TIMEOUT =>
                {
                    conn.closed = true;
                }
                Phase::Handshake { .. } | Phase::Refused { .. } | Phase::Admitted { .. } => {}
            }
        }
    }

    fn poll_once(&self, timeout: Option<&Timespec>) -> (bool, Vec<PollFlags>) {
        let listener_offset = usize::from(self.listener.is_some());
        let mut fds = Vec::with_capacity(1 + listener_offset + self.conns.len());
        fds.push(PollFd::new(&self.wake_rx, PollFlags::IN));
        if let Some(listener) = &self.listener {
            fds.push(PollFd::new(listener, PollFlags::IN));
        }
        for conn in &self.conns {
            let mut flags = PollFlags::IN;
            if conn.has_pending_write() {
                flags |= PollFlags::OUT;
            }
            fds.push(PollFd::new(&conn.stream, flags));
        }
        loop {
            match poll(&mut fds, timeout) {
                Ok(_) => break,
                Err(Errno::INTR) => {}
                Err(_) => return (false, Vec::new()),
            }
        }
        let ready_listener = self
            .listener
            .as_ref()
            .is_some_and(|_| fds[1].revents().contains(PollFlags::IN));
        let conn_events = fds
            .into_iter()
            .skip(1 + listener_offset)
            .map(|fd| fd.revents())
            .collect();
        (ready_listener, conn_events)
    }

    fn handle_line(&mut self, index: usize, line: &[u8]) {
        let Ok(request) = serde_json::from_slice::<ToDaemon>(line) else {
            self.conns[index].closed = true;
            return;
        };
        match &self.conns[index].phase {
            Phase::Handshake { .. } => self.handle_handshake(index, request),
            Phase::Refused { peer_newer, .. } => {
                if *peer_newer && matches!(request, ToDaemon::Shutdown) {
                    shut_down(&self.socket_path);
                }
                self.conns[index].closed = true;
            }
            Phase::Admitted {
                id,
                view,
                here,
                asked,
                generation,
                ..
            } => {
                let id = *id;
                let view = *view;
                let here = here.clone();
                let asked = Arc::clone(asked);
                let generation = Arc::clone(generation);
                self.handle_request(id, view, here, &asked, &generation, request);
            }
        }
    }

    fn handle_handshake(&mut self, index: usize, request: ToDaemon) {
        let ToDaemon::Hello {
            protocol,
            view,
            here,
            role,
            ..
        } = request
        else {
            self.conns[index].closed = true;
            return;
        };
        if protocol != PROTOCOL {
            self.conns[index].queue_message(&FromDaemon::Refused {
                build: self.hub.build.clone(),
                protocol: PROTOCOL,
            });
            self.conns[index].phase = Phase::Refused {
                peer_newer: protocol > PROTOCOL,
                refused_at: Instant::now(),
            };
            return;
        }
        let (id, view) = {
            let mut state = hold(&self.hub.state);
            let (id, view) = state.admit(view);
            let carry = state
                .handoffs
                .get(&view)
                .map(|handoff| handoff.carry.clone());
            let focused = here
                .as_ref()
                .and_then(|location| state.focused_for(&location.block));
            let (reach, reason) = state.link.clone();
            let mut client = Client::new(role.clone(), here.clone());
            client.push(FromDaemon::Welcome {
                view,
                carry,
                focused,
            });
            if reach == Reach::Live {
                match &role {
                    Role::Full => {
                        client.push(FromDaemon::Panes {
                            panes: state.panes.clone(),
                        });
                    }
                    Role::StandIn { block } => {
                        let own = state.panes.iter().find(|pane| pane.block_id == *block);
                        client.last_pane = own.cloned();
                        client.push(FromDaemon::Panes {
                            panes: own.cloned().into_iter().collect(),
                        });
                    }
                }
            }
            client.push(FromDaemon::Link {
                state: reach,
                reason,
            });
            state.clients.insert(id, client);
            (id, view)
        };
        if matches!(role, Role::Full) {
            self.hub.closed_gate.enter_full();
        }
        self.conns[index].phase = Phase::Admitted {
            id,
            view,
            here,
            role,
            asked: Arc::new(AtomicU64::new(0)),
            generation: Arc::new(AtomicU64::new(0)),
        };
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatch table with one arm per ToDaemon request variant"
    )]
    fn handle_request(
        &self,
        id: u64,
        view: u64,
        here: Option<Here>,
        asked: &Arc<AtomicU64>,
        generation: &Arc<AtomicU64>,
        request: ToDaemon,
    ) {
        match request {
            ToDaemon::Hello { .. } => {}
            ToDaemon::Visibility { visibility } => {
                let mut state = hold(&self.hub.state);
                state.set_visibility(id, visibility);
                self.hub.evict_if_idle(&state);
                drop(state);
                if visibility == Visibility::Active {
                    self.hub.wake();
                }
            }
            ToDaemon::Facts { path } => {
                let request_id = asked.fetch_add(1, Ordering::AcqRel) + 1;
                let _ = self.hub.workers.facts.send(FactsJob {
                    client_id: id,
                    request_id,
                    latest: Arc::clone(asked),
                    path,
                });
            }
            ToDaemon::Older {
                path,
                list,
                before,
                count,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::Page {
                        path,
                        way: Way::Older,
                        list,
                        at: before,
                        count,
                    },
                });
            }
            ToDaemon::Newer {
                path,
                list,
                after,
                count,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::Page {
                        path,
                        way: Way::Newer,
                        list,
                        at: after,
                        count,
                    },
                });
            }
            ToDaemon::Around {
                path,
                list,
                at,
                count,
                ask,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::Around {
                        path,
                        list,
                        at,
                        count,
                        ask,
                    },
                });
            }
            ToDaemon::Search {
                id: search_id,
                query,
                pane,
            } => {
                generation.store(search_id, Ordering::Release);
                let _ = self.hub.workers.searches.send(SearchJob {
                    client_id: id,
                    id: search_id,
                    latest: Arc::clone(generation),
                    query,
                    pane,
                });
            }
            ToDaemon::Drawn => {
                let handoff = hold(&self.hub.state).handoffs.remove(&view);
                if let (Some(handoff), Some(new)) = (handoff, here) {
                    let hub = Arc::clone(&self.hub);
                    thread::spawn(move || {
                        if let Err(error) = actions::take_over(&new, &handoff.target, &handoff.old)
                        {
                            notice(&hub, id, &error);
                        }
                        hold(&hub.state).going.remove(&handoff.from);
                    });
                }
            }
            ToDaemon::GoTo {
                session,
                block,
                carry,
            } => {
                let ticket = {
                    let mut state = hold(&self.hub.state);
                    if !state.going.insert(id) {
                        return;
                    }
                    let ticket = state.next;
                    state.next = state.next.saturating_add(1);
                    if let Some(old) = here.clone() {
                        state.handoffs.insert(
                            view,
                            Handoff {
                                carry: actions::handed(carry, &block),
                                old,
                                target: block.clone(),
                                from: id,
                                ticket,
                            },
                        );
                    }
                    ticket
                };
                let hub = Arc::clone(&self.hub);
                thread::spawn(move || {
                    let went = actions::go_to(here.as_ref(), &session, &block, view);
                    let handed = matches!(went, Ok(actions::Went::Handed));
                    if !handed {
                        let mut state = hold(&hub.state);
                        state.handoffs.remove(&view);
                        state.going.remove(&id);
                    }
                    if let Err(error) = went {
                        notice(&hub, id, &error);
                    }
                    if handed {
                        thread::sleep(HANDOFF_WAIT);
                        if expire(&mut hold(&hub.state), view, ticket, id) {
                            notice(&hub, id, &anyhow!("the new window did not open"));
                        }
                    }
                });
            }
            ToDaemon::Resume { agent } => {
                let hub = Arc::clone(&self.hub);
                thread::spawn(move || {
                    let floating = here
                        .as_ref()
                        .filter(|here| actions::floats(here).unwrap_or(false));
                    if let Some(answer) = resume_answer(floating, agent, resume::run) {
                        let _ = hub.send_to(id, answer);
                    }
                });
            }
            ToDaemon::ExecIn {
                block,
                agent,
                marker,
            } => {
                let mut state = hold(&self.hub.state);
                let took = state.exec_in(&block, agent, marker);
                state.enqueue(id, FromDaemon::Execed { sent: took });
                drop(state);
                self.hub.wake();
            }
            ToDaemon::Shutdown => shut_down(&self.socket_path),
        }
    }
}

/// What a window hears after it asked to resume `agent`. A floating window
/// has no pane of its own to take the session, so `run` resumes it in the
/// pane that recorded it, else a new tab in the window's own Rex session,
/// which `floating` names, shown there, and the window hears only of a failure.
/// A tiled window becomes the agent itself.
fn resume_answer(
    floating: Option<&Here>,
    agent: Agent,
    run: impl FnOnce(&SessionId, &Asked, Focus, Option<&str>) -> Result<Resumed>,
) -> Option<FromDaemon> {
    let Some(window) = floating else {
        return Some(FromDaemon::Exec {
            agent,
            marker: None,
        });
    };
    agent
        .session_id
        .parse::<SessionId>()
        .map_err(Error::from)
        .and_then(|session| {
            run(
                &session,
                &Asked::Recorded,
                Focus::Show,
                Some(&window.session),
            )
        })
        .err()
        .map(|error| FromDaemon::Notice {
            text: format!("{error:#}"),
        })
}

fn shut_down(socket: &Path) -> ! {
    let _ = fs::remove_file(socket);
    process::exit(0);
}

/// One page a window asked for.
enum Job {
    /// The entries just before or after an entry.
    Page {
        path: PathBuf,
        way: Way,
        list: List,
        at: EntryId,
        count: usize,
    },
    /// The entries nearest a place in the transcript.
    Around {
        path: PathBuf,
        list: List,
        at: u64,
        count: usize,
        ask: u64,
    },
}

fn answer_page(job: Job) -> FromDaemon {
    match job {
        Job::Page {
            path,
            way,
            list,
            at,
            count,
        } => match facts::page(&path, way, list, at, count) {
            Ok(page) => FromDaemon::Page {
                list,
                way,
                at,
                entries: page.entries,
                more: page.more,
                failed: None,
                path,
            },
            Err(error) => FromDaemon::Page {
                failed: Some(unreadable(&path, &error)),
                list,
                way,
                at,
                entries: Vec::new(),
                more: true,
                path,
            },
        },
        Job::Around {
            path,
            list,
            at,
            count,
            ask,
        } => match facts::around(&path, list, at, count) {
            Ok(page) => FromDaemon::Around {
                list,
                ask,
                entries: page.entries,
                older: page.older,
                place: page.place,
                failed: None,
                path,
            },
            Err(error) => FromDaemon::Around {
                failed: Some(unreadable(&path, &error)),
                list,
                ask,
                entries: Vec::new(),
                older: true,
                place: None,
                path,
            },
        },
    }
}

/// What a window is told when a page of the transcript at `path` cannot be
/// read.
fn unreadable(path: &Path, error: &io::Error) -> String {
    format!("could not read the transcript {}: {error}", path.display())
}

/// Reads the transcript at `path` from its newest line back, sending the
/// facts after the first part and then every [`SEND_EVERY`], and stops as
/// soon as the window asks for another transcript or disconnects.
fn read_facts(hub: &Hub, client_id: u64, asked: &AtomicU64, (id, path): (u64, PathBuf)) {
    let stale = || asked.load(Ordering::Acquire) != id;
    let mut reading = hold(&hub.facts).take(&path);
    if reading.catch_up(&path).is_none() {
        return;
    }
    // The task list Claude Code keeps wins over the one the calls give.
    let tasks = facts::stored_tasks(&path);
    let mut sent_at: Option<Instant> = None;
    loop {
        let whole = reading.whole();
        let build_facts = || FromDaemon::Facts {
            path: path.clone(),
            facts: {
                let mut facts = reading.facts();
                if let Some(tasks) = &tasks {
                    facts.tasks.clone_from(tasks);
                }
                facts
            },
        };
        if whole {
            let _ = hub.send_to(client_id, build_facts());
        } else if reading.begun() && sent_at.is_none_or(|at| at.elapsed() >= SEND_EVERY) {
            if !hub.offer_facts(client_id, &path, build_facts()) {
                break;
            }
            sent_at = Some(Instant::now());
        }
        if whole || stale() || reading.step_back(&path).is_none() {
            break;
        }
    }
    let keep = hold(&hub.state).has_active_clients();
    if keep {
        hold(&hub.facts).put(path, reading);
    }
}

/// Whether a catalog loaded when `history.jsonl` was last modified at
/// `stored` still serves, with the file last modified at `now`.
fn fresh(stored: Option<SystemTime>, now: Option<SystemTime>) -> bool {
    stored == now
}

fn search(
    hub: &Hub,
    client_id: u64,
    generation: &AtomicU64,
    (id, query, pane): (u64, String, Option<String>),
) {
    let stale = || generation.load(Ordering::Acquire) != id;
    let terms = catalog::terms(&query);
    let Ok(dir) = session::claude_dir() else {
        return;
    };
    let modified = fs::metadata(dir.join("history.jsonl"))
        .and_then(|meta| meta.modified())
        .ok();
    let catalog = {
        let mut held = hold(&hub.catalog);
        match held.as_ref() {
            Some((stored, catalog)) if fresh(*stored, modified) => Arc::clone(catalog),
            Some(_) | None => {
                let Ok(found) = catalog::load(&dir, &HashSet::new()) else {
                    return;
                };
                let found: Arc<[Found]> = Arc::from(found);
                *held = Some((modified, Arc::clone(&found)));
                found
            }
        }
    };
    if terms.is_empty() || stale() {
        let _ = hub.send_to(
            client_id,
            FromDaemon::Hits {
                id,
                hits: Vec::new(),
                read: 0,
                total: 0,
            },
        );
        return;
    }
    let first: Vec<_> = pane
        .and_then(|block| {
            hold(&hub.state)
                .panes
                .iter()
                .find(|known| known.block_id == block)
                .map(|known| {
                    known
                        .sessions
                        .iter()
                        .map(|(agent, _)| agent.clone())
                        .collect()
                })
        })
        .unwrap_or_default();
    let hits = catalog::hits(&first, &catalog, &terms);
    let skip: HashSet<String> = hits
        .iter()
        .map(|hit| hit.agent.session_id.clone())
        .collect();
    let total = catalog.len();
    if !hub.send_to(
        client_id,
        FromDaemon::Hits {
            id,
            hits,
            read: 0,
            total,
        },
    ) {
        return;
    }
    let mut read = 0;
    for chunk in catalog.chunks(4) {
        if stale() {
            return;
        }
        let hits = catalog::deep(chunk, &terms, &skip, stale);
        read += chunk.len();
        if !hub.send_to(
            client_id,
            FromDaemon::Hits {
                id,
                hits,
                read,
                total,
            },
        ) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::io::{BufRead, BufReader};

    use super::*;
    use crate::app::facts::{Facts, Reading};
    use crate::app::state::App;
    use crate::app::state::fixtures::pane;
    use crate::resume::Place;
    use crate::status::Status;

    const SESSION: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
    const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
    const NEAR_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000b";
    const PANE: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
    const OTHER_PANE: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08";

    struct Harness {
        hub: Arc<Hub>,
        admit: Sender<UnixStream>,
    }

    impl Harness {
        fn new() -> Self {
            Self::of(Build::current().expect("the test binary has a build"))
        }

        fn of(build: Build) -> Self {
            let (hub, wake_rx) = start_hub(build).expect("start test hub");
            let (admit, admit_rx) = mpsc::channel();
            let socket = env::temp_dir().join(format!("rawr-serve-{}.sock", process::id()));
            let mux_hub = Arc::clone(&hub);
            thread::spawn(move || {
                let mut mux = Mux::new(mux_hub, socket, None, wake_rx, admit_rx);
                mux.run();
            });
            Self { hub, admit }
        }

        fn open(&self, hello: &ToDaemon) -> (UnixStream, BufReader<UnixStream>) {
            let (ours, theirs) = UnixStream::pair().expect("a socket pair");
            self.admit.send(theirs).expect("mux accepts test stream");
            self.hub.wake();
            ours.set_read_timeout(Some(Duration::from_secs(5)))
                .expect("a read timeout");
            let lines = BufReader::new(ours.try_clone().expect("a second handle"));
            let mut writer = ours.try_clone().expect("a third handle");
            send_request(&mut writer, hello);
            (writer, lines)
        }

        fn connect(&self, here: Option<&str>, role: Role) -> (UnixStream, BufReader<UnixStream>) {
            let build = Build::current().expect("the test binary has a build");
            let (writer, mut lines) = self.open(&hello(build, PROTOCOL, here, role));
            next_message(&mut lines, |message| {
                matches!(message, FromDaemon::Welcome { .. })
            });
            (writer, lines)
        }
    }

    fn agent() -> Agent {
        Agent {
            session_id: SESSION.to_owned(),
            cwd: "/work/shop".to_owned(),
            title: "Fix the cart".to_owned(),
            idle: None,
            transcript: PathBuf::from("/work/t.jsonl"),
        }
    }

    fn hello(build: Build, protocol: u32, here: Option<&str>, role: Role) -> ToDaemon {
        ToDaemon::Hello {
            build,
            protocol,
            view: None,
            here: here.map(|block| Here {
                session: REX_SESSION.to_owned(),
                block: block.to_owned(),
            }),
            role,
        }
    }

    /// A build of another release: its own path, size and time.
    fn other_build() -> Build {
        Build {
            path: PathBuf::from("/opt/other/bin/rawr"),
            size: 1,
            modified: None,
        }
    }

    #[test]
    fn clients_of_two_builds_and_the_daemons_protocol_are_both_admitted() {
        let harness = Harness::new();
        let current = Build::current().expect("the test binary has a build");
        let mut windows = Vec::new();
        for build in [current, other_build()] {
            let (client, mut lines) = harness.open(&hello(build, PROTOCOL, None, Role::Full));
            let first = next_message(&mut lines, |_| true);
            assert!(matches!(first, FromDaemon::Welcome { .. }), "{first:?}");
            windows.push(client);
        }
        assert_eq!(
            harness.hub.state.lock().expect("the state").clients.len(),
            windows.len()
        );
    }

    #[test]
    fn a_resume_reaches_the_window_in_a_pane_though_the_daemon_runs_another_build() {
        let harness = Harness::of(other_build());
        let (_window, mut window_lines) = harness.connect(
            Some(PANE),
            Role::StandIn {
                block: PANE.to_owned(),
            },
        );
        let (mut asker, mut answers) = harness.connect(None, Role::Full);

        send_request(&mut asker, &exec_in(PANE));
        let answer = next_message(&mut answers, |message| {
            matches!(message, FromDaemon::Execed { .. })
        });
        assert!(
            matches!(answer, FromDaemon::Execed { sent: true }),
            "{answer:?}"
        );
        let told = next_message(&mut window_lines, |message| {
            matches!(message, FromDaemon::Exec { .. })
        });
        assert!(
            matches!(&told, FromDaemon::Exec { agent: said, .. } if *said == agent()),
            "{told:?}"
        );
    }

    #[test]
    fn a_client_of_another_protocol_is_refused_with_the_daemons() {
        let harness = Harness::new();
        for protocol in [PROTOCOL + 1, 0] {
            let build = Build::current().expect("the test binary has a build");
            let (_client, mut lines) = harness.open(&hello(build, protocol, None, Role::Full));
            let first = next_message(&mut lines, |_| true);
            assert!(
                matches!(
                    first,
                    FromDaemon::Refused {
                        protocol: PROTOCOL,
                        ..
                    }
                ),
                "{first:?}"
            );
        }
        assert!(
            harness
                .hub
                .state
                .lock()
                .expect("the state")
                .clients
                .is_empty()
        );
    }

    #[test]
    fn idle_stand_in_receives_no_pane_broadcasts_until_active() {
        let harness = Harness::new();
        let (mut stand_in, mut lines) = harness.connect(
            Some(PANE),
            Role::StandIn {
                block: PANE.to_owned(),
            },
        );
        // Drain the initial Link message.
        let _ = next_message(&mut lines, |message| {
            matches!(message, FromDaemon::Link { .. })
        });

        send_request(
            &mut stand_in,
            &ToDaemon::Visibility {
                visibility: Visibility::Idle,
            },
        );
        // Wait briefly for the mux to apply Visibility::Idle, then push updates
        // for both an unrelated pane and the stand-in's own pane.
        thread::sleep(Duration::from_millis(50));
        {
            let mut state = hold(&harness.hub.state);
            state.link = (Reach::Live, None);
            state.panes = vec![
                pane(OTHER_PANE, "other/one", Status::Working, &["Other task"]),
                pane(PANE, "alpha/one", Status::Stopped, &["Fix checkout"]),
            ];
            state.broadcast_panes();
        }
        harness.hub.wake();

        lines
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(120)))
            .expect("set short read timeout");
        let mut buf = String::new();
        assert!(
            lines.read_line(&mut buf).is_err(),
            "idle stand-in should receive no broadcasts, got {buf:?}"
        );

        // Waking the stand-in delivers only its own single pane.
        lines
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("restore read timeout");
        send_request(
            &mut stand_in,
            &ToDaemon::Visibility {
                visibility: Visibility::Active,
            },
        );
        let FromDaemon::Panes { panes } = next_message(&mut lines, |message| {
            matches!(message, FromDaemon::Panes { .. })
        }) else {
            panic!("expected panes on wake");
        };
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].block_id, PANE);
    }

    #[test]
    fn offer_facts_coalesces_in_progress_updates_without_overflowing_client() {
        let mut state = State::new();
        let (id, _) = state.admit(None);
        state.clients.insert(id, Client::new(Role::Full, None));
        let path = PathBuf::from("/work/large.jsonl");
        for prompts in 1..=(QUEUE * 2) {
            let facts = Facts {
                prompts,
                ..Facts::default()
            };
            let (alive, _) = state.offer_facts(
                id,
                &path,
                FromDaemon::Facts {
                    path: path.clone(),
                    facts,
                },
            );
            assert!(alive);
        }
        let client = state.clients.get(&id).expect("client still admitted");
        assert!(!client.overflowed);
        assert_eq!(client.outbound.len(), 1);
        let Some(FromDaemon::Facts { facts, .. }) = client.outbound.front() else {
            panic!("expected coalesced Facts");
        };
        assert_eq!(facts.prompts, QUEUE * 2);
    }

    #[test]
    fn transitioning_all_clients_idle_evicts_facts_and_catalog() {
        let harness = Harness::new();
        let (mut client, _lines) = harness.connect(
            Some(PANE),
            Role::StandIn {
                block: PANE.to_owned(),
            },
        );
        hold(&harness.hub.facts).put(PathBuf::from("/work/t.jsonl"), Reading::default());
        assert_eq!(hold(&harness.hub.facts).len(), 1);
        send_request(
            &mut client,
            &ToDaemon::Visibility {
                visibility: Visibility::Idle,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && hold(&harness.hub.facts).len() > 0 {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hold(&harness.hub.facts).len(), 0);
    }

    fn send_request(stream: &mut UnixStream, request: &ToDaemon) {
        let mut line = serde_json::to_vec(request).expect("a request in JSON");
        line.push(b'\n');
        stream
            .write_all(&line)
            .expect("the daemon takes the request");
    }

    fn next_message(
        lines: &mut BufReader<UnixStream>,
        wanted: impl Fn(&FromDaemon) -> bool,
    ) -> FromDaemon {
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(
                lines.read_line(&mut line).expect("the daemon answers"),
                0,
                "the daemon closed the connection"
            );
            let message: FromDaemon = serde_json::from_str(&line).expect("a message in JSON");
            if wanted(&message) {
                return message;
            }
        }
    }

    fn exec_in(block: &str) -> ToDaemon {
        ToDaemon::ExecIn {
            block: block.to_owned(),
            agent: agent(),
            marker: PathBuf::from("/state/resume/marker.pid"),
        }
    }

    #[test]
    fn the_newest_window_in_a_pane_is_told_to_exec_and_the_asker_hears_whether_one_was() {
        let harness = Harness::new();
        let (_older, mut older_lines) = harness.connect(Some(PANE), Role::Full);
        let (_newer, mut newer_lines) = harness.connect(Some(PANE), Role::Full);
        let (_elsewhere, _elsewhere_lines) = harness.connect(Some(OTHER_PANE), Role::Full);
        let (mut asker, mut answers) = harness.connect(None, Role::Full);

        send_request(&mut asker, &exec_in(PANE));
        let answer = next_message(&mut answers, |message| {
            matches!(message, FromDaemon::Execed { .. })
        });
        assert!(
            matches!(answer, FromDaemon::Execed { sent: true }),
            "{answer:?}"
        );
        let FromDaemon::Exec {
            agent: told,
            marker,
        } = next_message(&mut newer_lines, |message| {
            matches!(message, FromDaemon::Exec { .. })
        })
        else {
            panic!("the newer window is told to exec");
        };
        assert_eq!(told, agent());
        assert_eq!(marker, Some(PathBuf::from("/state/resume/marker.pid")));
        older_lines
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("a read timeout");
        let mut line = String::new();
        while older_lines.read_line(&mut line).is_ok_and(|read| read > 0) {
            let message: FromDaemon = serde_json::from_str(&line).expect("a message in JSON");
            assert!(!matches!(message, FromDaemon::Exec { .. }), "{message:?}");
            line.clear();
        }

        send_request(
            &mut asker,
            &exec_in("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09"),
        );
        let answer = next_message(&mut answers, |message| {
            matches!(message, FromDaemon::Execed { .. })
        });
        assert!(
            matches!(answer, FromDaemon::Execed { sent: false }),
            "{answer:?}"
        );
    }

    #[test]
    fn a_floating_window_resumes_in_its_recorded_pane_and_a_tiled_one_becomes_the_agent() {
        let window = Here {
            session: NEAR_SESSION.to_owned(),
            block: OTHER_PANE.to_owned(),
        };
        let mut calls = Vec::new();
        let answer = resume_answer(Some(&window), agent(), |session, asked, focus, near| {
            calls.push((
                session.to_string(),
                asked.clone(),
                focus,
                near.map(str::to_owned),
            ));
            Ok(Resumed {
                session: session.to_string(),
                rex_session: REX_SESSION.to_owned(),
                block: PANE.to_owned(),
                into: Place::Pane,
            })
        });
        assert!(answer.is_none(), "{answer:?}");
        assert_eq!(
            calls,
            [(
                SESSION.to_owned(),
                Asked::Recorded,
                Focus::Show,
                Some(NEAR_SESSION.to_owned())
            )],
            "the daemon runs resume::run for the recorded pane, and a fallback tab \
             opens and shows in the window's own Rex session"
        );

        let answer = resume_answer(Some(&window), agent(), |_, _, _, _| {
            bail!("no Rex session can take a tab")
        });
        let Some(FromDaemon::Notice { text }) = answer else {
            panic!("a failure reaches the window as a notice: {answer:?}");
        };
        assert_eq!(text, "no Rex session can take a tab");

        let mut run = false;
        let answer = resume_answer(None, agent(), |_, _, _, _| {
            run = true;
            bail!("a tiled window resumes in place")
        });
        assert!(!run);
        assert!(
            matches!(answer, Some(FromDaemon::Exec { marker: None, .. })),
            "{answer:?}"
        );
    }

    #[test]
    fn a_full_queue_drops_the_client_and_closes_its_socket() {
        let harness = Harness::new();
        let (_client, mut lines) = harness.connect(None, Role::Full);
        let id = *hold(&harness.hub.state)
            .clients
            .keys()
            .next()
            .expect("connected client id");
        {
            let mut state = hold(&harness.hub.state);
            for index in 0..=QUEUE {
                state.enqueue(
                    id,
                    FromDaemon::Notice {
                        text: format!("msg-{index}"),
                    },
                );
            }
            assert!(
                state.clients.get(&id).expect("client entry").overflowed,
                "exceeding QUEUE marks the client overflowed"
            );
        }
        harness.hub.wake();
        let mut buf = String::new();
        while lines.read_line(&mut buf).is_ok_and(|read| read > 0) {
            buf.clear();
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !hold(&harness.hub.state).clients.is_empty() {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            hold(&harness.hub.state).clients.is_empty(),
            "overflowed client is removed and its socket closed"
        );
    }

    #[test]
    fn ids_start_from_the_clock_and_a_kept_view_leaves_them_alone() {
        let mut state = State::new();
        assert!(state.next > 1_700_000_000_000_000, "{}", state.next);
        let start = state.next;
        let (id, view) = state.admit(Some(u64::MAX));
        assert_eq!((id, view), (start, u64::MAX));
        let (other, own) = state.admit(None);
        assert_eq!((other, own), (start + 1, start + 1));
        let (third, _) = state.admit(None);
        assert_eq!(third, start + 2);
    }

    #[test]
    fn a_catalog_serves_only_while_the_history_keeps_its_modified_time() {
        let earlier = UNIX_EPOCH + Duration::from_secs(10);
        let later = UNIX_EPOCH + Duration::from_secs(20);
        assert!(fresh(Some(earlier), Some(earlier)));
        assert!(!fresh(Some(earlier), Some(later)));
        assert!(!fresh(None, Some(earlier)));
        assert!(!fresh(Some(earlier), None));
        assert!(fresh(None, None));
    }

    fn handoff(ticket: u64) -> Handoff {
        Handoff {
            carry: App::new(None).carry(),
            old: Here {
                session: "session".to_owned(),
                block: "old".to_owned(),
            },
            target: "new".to_owned(),
            from: 3,
            ticket,
        }
    }

    #[test]
    fn a_deadline_clears_only_the_hand_off_it_was_made_for() {
        let mut state = State::new();
        state.handoffs.insert(5, handoff(10));
        state.going.insert(3);
        assert!(!expire(&mut state, 5, 9, 3));
        assert!(!expire(&mut state, 6, 10, 3));
        assert!(state.handoffs.contains_key(&5));
        assert!(state.going.contains(&3));
        assert!(expire(&mut state, 5, 10, 3));
        assert!(state.handoffs.is_empty());
        assert!(state.going.is_empty());
        assert!(!expire(&mut state, 5, 10, 3));
    }

    #[test]
    fn a_transcript_that_cannot_be_read_is_answered_with_a_failure() {
        let path = env::temp_dir().join(format!("rawr-pager-gone-{}.jsonl", process::id()));
        let FromDaemon::Page {
            way,
            at,
            entries,
            failed,
            ..
        } = answer_page(Job::Page {
            path,
            way: Way::Older,
            list: List::Activity,
            at: EntryId { line: 0, index: 0 },
            count: 100,
        })
        else {
            panic!("the answer is a page");
        };
        assert_eq!((way, at), (Way::Older, EntryId { line: 0, index: 0 }));
        assert_eq!(entries.len(), 0);
        let reason = failed.clone().unwrap_or_default();
        assert!(reason.contains("No such file"), "{reason}");
        assert!(
            failed.is_some_and(|reason| reason.contains("could not read the transcript")),
            "a failure names its reason"
        );
    }
}
