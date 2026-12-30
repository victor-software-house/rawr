use std::sync::atomic::Ordering;

use anyhow::anyhow;
use rawr_core::facts::Facts;

use super::*;

fn test_hub() -> (Arc<Hub>, UnixStream) {
    let (wake_rx, wake_tx) = UnixStream::pair().expect("wakeup pair");
    wake_rx.set_nonblocking(true).expect("nonblocking wake_rx");
    wake_tx.set_nonblocking(true).expect("nonblocking wake_tx");
    let (facts_tx, _facts_rx) = mpsc::channel();
    let (pages_tx, _pages_rx) = mpsc::channel();
    let (searches_tx, _searches_rx) = mpsc::channel();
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
    (hub, wake_rx)
}

#[test]
fn search_job_new_stores_all_fields() {
    let latest = Arc::new(AtomicU64::new(42));
    let job = SearchJob::new(
        7,
        42,
        Arc::clone(&latest),
        "checkout".to_owned(),
        Some("block:1".to_owned()),
    );
    assert_eq!(job.client_id, 7);
    assert_eq!(job.id, 42);
    assert_eq!(job.latest.load(Ordering::Acquire), 42);
    assert_eq!(job.query, "checkout");
    assert_eq!(job.pane.as_deref(), Some("block:1"));
}

#[test]
fn client_push_returns_false_after_overflow() {
    let mut client = Client::new(Role::Full, None);
    for index in 0..QUEUE {
        assert!(client.push(FromDaemon::Notice {
            text: format!("msg-{index}"),
        }));
    }
    assert!(!client.push(FromDaemon::Notice {
        text: "overflow".to_owned(),
    }));
    assert!(client.overflowed);
    assert!(client.outbound.is_empty());
    // Subsequent pushes immediately return false without re-queuing.
    assert!(!client.push(FromDaemon::Notice {
        text: "after-overflow".to_owned(),
    }));
    assert!(client.outbound.is_empty());
}

#[test]
fn offer_facts_handles_missing_coalesced_half_full_and_overflowed_clients() {
    let mut state = State::new();
    let path_a = PathBuf::from("/work/a.jsonl");
    let path_b = PathBuf::from("/work/b.jsonl");

    // Missing client returns (false, false).
    assert_eq!(
        state.offer_facts(
            999,
            &path_a,
            FromDaemon::Facts {
                path: path_a.clone(),
                facts: Facts::default(),
            },
        ),
        (false, false)
    );

    let (id, _) = state.admit(None);
    state.clients.insert(id, Client::new(Role::Full, None));

    // First snapshot queues and requests a wakeup.
    assert_eq!(
        state.offer_facts(
            id,
            &path_a,
            FromDaemon::Facts {
                path: path_a.clone(),
                facts: Facts {
                    prompts: 1,
                    ..Facts::default()
                },
            },
        ),
        (true, true)
    );
    // Second snapshot for the same path replaces the queued entry in place.
    assert_eq!(
        state.offer_facts(
            id,
            &path_a,
            FromDaemon::Facts {
                path: path_a.clone(),
                facts: Facts {
                    prompts: 5,
                    ..Facts::default()
                },
            },
        ),
        (true, true)
    );
    let client = state.clients.get(&id).expect("client");
    assert_eq!(client.outbound.len(), 1);
    assert!(matches!(
        client.outbound.front(),
        Some(FromDaemon::Facts { path, facts }) if *path == path_a && facts.prompts == 5
    ));

    // Once the queue reaches QUEUE / 2, a new path's intermediate snapshot is
    // skipped.
    for index in 1..(QUEUE / 2) {
        state.enqueue(
            id,
            FromDaemon::Notice {
                text: format!("n-{index}"),
            },
        );
    }
    assert_eq!(
        state.offer_facts(
            id,
            &path_b,
            FromDaemon::Facts {
                path: path_b.clone(),
                facts: Facts::default(),
            },
        ),
        (true, false)
    );

    // An overflowed client reports (false, false).
    state.clients.get_mut(&id).expect("client").overflowed = true;
    assert_eq!(
        state.offer_facts(
            id,
            &path_a,
            FromDaemon::Facts {
                path: path_a.clone(),
                facts: Facts::default(),
            },
        ),
        (false, false)
    );
}

#[test]
fn notice_enqueues_error_and_evict_if_idle_drops_catalog() {
    let (hub, _wake_rx) = test_hub();
    let id = {
        let mut state = hold(&hub.state);
        let (id, _) = state.admit(None);
        state.clients.insert(id, Client::new(Role::Full, None));
        id
    };
    notice(&hub, id, &anyhow!("something broke"));
    let delivered = hold(&hub.state)
        .clients
        .get_mut(&id)
        .expect("client")
        .outbound
        .pop_front();
    assert!(
        matches!(delivered, Some(FromDaemon::Notice { ref text }) if text == "something broke"),
        "{delivered:?}"
    );

    *hold(&hub.catalog) = Some((None, Arc::from(Vec::new())));
    let mut state = hold(&hub.state);
    state.set_visibility(id, Visibility::Idle);
    hub.evict_if_idle(&state);
    drop(state);
    assert!(hold(&hub.catalog).is_none());
}
