use std::{
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use rawr_core::facts::Reading;

use super::{ClosedGate, FACTS_CAP, FactsCache};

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
    assert!(!cache.contains_key(Path::new("/work/transcript-0.jsonl")));
    assert!(cache.contains_key(Path::new(&format!("/work/transcript-{FACTS_CAP}.jsonl"))));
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
