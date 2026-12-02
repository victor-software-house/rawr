//! Bounded transcript cache and condition-variable gate for closed-session
//! scanning in `rawr daemon`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::app::facts::Reading;
use crate::memory;

/// Maximum number of parsed transcript readings kept in memory concurrently.
pub(super) const FACTS_CAP: usize = 16;

/// Bounded least-recently-used cache of transcript readings.
#[derive(Debug, Default)]
pub(super) struct FactsCache {
    entries: HashMap<PathBuf, (u64, Reading)>,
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
            self.entries.shrink_to_fit();
            memory::reclaim();
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn contains(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
    }
}

/// Pauses `watch_closed` whenever zero full windows are connected, waking
/// immediately as soon as one joins or the last one leaves.
#[derive(Debug, Default)]
pub(super) struct ClosedGate {
    full_clients: Mutex<usize>,
    changed: Condvar,
}

impl ClosedGate {
    pub(super) fn enter_full(&self) {
        let mut count = self
            .full_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *count = count.saturating_add(1);
        self.changed.notify_all();
    }

    pub(super) fn leave_full(&self) {
        let mut count = self
            .full_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *count = count.saturating_sub(1);
        self.changed.notify_all();
    }

    /// Blocks until at least one full client is connected.
    pub(super) fn wait_until_needed(&self) {
        let mut count = self
            .full_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *count == 0 {
            count = self
                .changed
                .wait(count)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits up to `interval` while at least one full client remains
    /// connected. Returns `true` if a full client is still connected after the
    /// wait, or `false` if the last one disconnected early.
    pub(super) fn wait_interval(&self, interval: Duration) -> bool {
        let count = self
            .full_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (count, _) = self
            .changed
            .wait_timeout_while(count, interval, |active| *active > 0)
            .unwrap_or_else(PoisonError::into_inner);
        *count > 0
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{ClosedGate, FACTS_CAP, FactsCache};
    use crate::app::facts::Reading;

    #[test]
    fn facts_cache_evicts_least_recently_used_entry_past_cap() {
        let mut cache = FactsCache::default();
        for index in 0..=FACTS_CAP {
            cache.put(
                format!("/work/transcript-{index}.jsonl").into(),
                Reading::default(),
            );
        }
        assert_eq!(cache.len(), FACTS_CAP);
        assert!(!cache.contains(Path::new("/work/transcript-0.jsonl")));
        assert!(cache.contains(Path::new(&format!("/work/transcript-{FACTS_CAP}.jsonl"))));
        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn closed_gate_sleeps_without_full_clients_and_wakes_on_enter_and_leave() {
        let gate = Arc::new(ClosedGate::default());
        let waiter = Arc::clone(&gate);
        let handle = thread::spawn(move || {
            waiter.wait_until_needed();
            waiter.wait_interval(Duration::from_secs(10))
        });
        thread::sleep(Duration::from_millis(20));
        gate.enter_full();
        thread::sleep(Duration::from_millis(20));
        let left = Instant::now();
        gate.leave_full();
        let still_needed = handle.join().expect("gate waiter finishes");
        assert!(!still_needed);
        assert!(left.elapsed() < Duration::from_secs(1));
    }
}
