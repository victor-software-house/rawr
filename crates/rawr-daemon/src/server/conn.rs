//! Non-blocking per-connection line framing and write buffering.

use std::{
    io::{ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, atomic::AtomicU64},
    time::Instant,
};

use rawr_core::protocol::{FromDaemon, Here, Role};

/// Maximum serialized request line accepted from a client before dropping it.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Maximum per-connection write buffer kept allocated between flushes.
pub(super) const KEPT_WRITE_BYTES: usize = 32 * 1024;

/// Lifecycle phase of a multiplexed client socket.
pub(super) enum Phase {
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

pub(super) struct Conn {
    pub(super) stream: UnixStream,
    read_buf: Vec<u8>,
    pub(super) write_buf: Vec<u8>,
    write_pos: usize,
    pub(super) phase: Phase,
    pub(super) closed: bool,
}

impl Conn {
    pub(super) fn new(stream: UnixStream) -> Self {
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

    pub(super) const fn has_pending_write(&self) -> bool {
        self.write_pos < self.write_buf.len()
    }

    pub(super) fn queue_message(&mut self, message: &FromDaemon) {
        if serde_json::to_writer(&mut self.write_buf, message).is_ok() {
            self.write_buf.push(b'\n');
        }
    }

    pub(super) fn flush_writes(&mut self) {
        while let Some(pending) = self
            .write_buf
            .get(self.write_pos..)
            .filter(|slice| !slice.is_empty())
        {
            match self.stream.write(pending) {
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

    pub(super) fn read_lines(&mut self) -> Vec<Vec<u8>> {
        let mut lines = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(read) => {
                    if let Some(bytes) = chunk.get(..read) {
                        self.read_buf.extend_from_slice(bytes);
                    }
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
