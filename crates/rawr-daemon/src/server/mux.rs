//! Single-threaded `poll` socket multiplexer for daemon clients.

use std::io::{ErrorKind, Read};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use rawr_core::protocol::Role;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::conn::{Conn, KEPT_WRITE_BYTES, Phase};
use super::state::{Hub, hold};

/// Maximum time a freshly connected client may wait before finishing `Hello`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll interval while a handshake or refused connection awaits timeout.
const HANDSHAKE_POLL: Timespec = Timespec {
    tv_sec: 1,
    tv_nsec: 0,
};

/// Single-threaded `poll` multiplexer for all client connections.
pub(super) struct Mux {
    pub(super) hub: Arc<Hub>,
    pub(super) socket_path: PathBuf,
    listener: Option<UnixListener>,
    wake_rx: UnixStream,
    admit_rx: Receiver<UnixStream>,
    pub(super) conns: Vec<Conn>,
}

impl Mux {
    pub(super) const fn new(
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

    pub(super) fn run(&mut self) {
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

            let has_transient = self.conns.iter().any(|conn| {
                matches!(
                    conn.phase,
                    Phase::Handshake { accepted_at: _ }
                        | Phase::Refused {
                            peer_newer: _,
                            refused_at: _,
                        }
                )
            });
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
            let Phase::Admitted {
                id,
                view: _,
                here: _,
                role: _,
                asked: _,
                generation: _,
            } = conn.phase
            else {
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
                    Phase::Admitted {
                        id,
                        view: _,
                        here: _,
                        role: _,
                        asked: _,
                        generation: _,
                    }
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
                    refused_at: _,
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
            if let Phase::Admitted {
                id,
                view: _,
                here: _,
                role,
                asked: _,
                generation: _,
            } = conn.phase
            {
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
                Phase::Refused {
                    peer_newer: _,
                    refused_at,
                } if now.saturating_duration_since(refused_at) >= HANDSHAKE_TIMEOUT => {
                    conn.closed = true;
                }
                Phase::Handshake { accepted_at: _ }
                | Phase::Refused {
                    peer_newer: _,
                    refused_at: _,
                }
                | Phase::Admitted {
                    id: _,
                    view: _,
                    here: _,
                    role: _,
                    asked: _,
                    generation: _,
                } => {}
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
}
