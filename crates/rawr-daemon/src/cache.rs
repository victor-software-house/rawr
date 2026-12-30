//! Bounded transcript cache and condition-variable gate for closed-session
//! scanning in `rawr daemon`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, PoisonError},
    time::Duration,
};

use rawr_core::{facts::Reading, memory};

/// Maximum number of parsed transcript readings kept in memory concurrently.
pub(super) const FACTS_CAP: usize = 16;

/// Bounded least-recently-used cache of transcript readings.
#[derive(Debug, Default)]
pub(super) struct FactsCache {
    entries: BTreeMap<PathBuf, (u64, Reading)>,
    tick: u64,
}

impl FactsCache {
    /// Takes the cached reading for `path`, or returns a fresh empty reading.
    pub(super) fn take(&mut self, path: &Path) -> Reading {
        self.entries
            .remove(path)
            .map_or_else(Reading::default, |(_, reading)| reading)
    }

    /// Stores `reading` for `path`, evicting the least-recently-used entry if
    /// the cache exceeds [`FACTS_CAP`].
    pub(super) fn put(&mut self, path: PathBuf, reading: Reading) {
        self.tick = self.tick.saturating_add(1);
        self.entries.insert(path, (self.tick, reading));
        while self.entries.len() > FACTS_CAP {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (stamp, _))| *stamp)
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest {
                self.entries.remove(&key);
            } else {
                break;
            }
        }
    }

    /// Drops every cached reading and asks the allocator to release freed
    /// pages back to the operating system.
    pub(super) fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            memory::reclaim();
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn contains_key(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
    }
}

#[derive(Debug, Default)]
struct FullClientCount(usize);

/// Pauses `watch_closed` whenever zero full windows are connected, waking
/// immediately as soon as one joins or the last one leaves.
#[derive(Debug, Default)]
pub(super) struct ClosedGate {
    full_clients: Mutex<FullClientCount>,
    changed: Condvar,
}

impl ClosedGate {
    pub(super) fn enter_full(&self) {
        {
            let mut count = self
                .full_clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            count.0 = count.0.saturating_add(1);
        }
        self.changed.notify_all();
    }

    pub(super) fn leave_full(&self) {
        {
            let mut count = self
                .full_clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            count.0 = count.0.saturating_sub(1);
        }
        self.changed.notify_all();
    }

    /// Blocks until at least one full client is connected.
    pub(super) fn wait_until_needed(&self) {
        let mut count = self
            .full_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while count.0 == 0 {
            count = self
                .changed
                .wait(count)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(count);
    }

    /// Waits up to `interval` while at least one full client remains
    /// connected. Returns `true` if a full client is still connected after the
    /// wait, or `false` if the last one disconnected early.
    pub(super) fn wait_interval(&self, interval: Duration) -> bool {
        let (count, _) = self
            .changed
            .wait_timeout_while(
                self.full_clients
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                interval,
                |active| active.0 > 0,
            )
            .unwrap_or_else(PoisonError::into_inner);
        let active = count.0 > 0;
        drop(count);
        active
    }
}

#[cfg(test)]
mod tests;
