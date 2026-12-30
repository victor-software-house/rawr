use std::{
    collections::HashSet,
    fs::File,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

use ctl_fixture::{fixtures, suite};
use rawr_core::{
    catalog,
    facts::{EntryId, List, Way},
    protocol::{FromDaemon, Pane, Role},
    session::Agent,
    status::Status,
};
use rstest::rstest;

use super::{Job, answer_page, load_catalog_from, search_in, stream_search};
use crate::{
    cache::{ClosedGate, FactsCache},
    server::state::{Client, Hub, QUEUE, State, Workers, hold},
};

const SESSION_1: &str = "11111111-1111-4111-8111-111111111111";
const SESSION_2: &str = "22222222-2222-4222-8222-222222222222";
const SESSION_5: &str = "55555555-5555-4555-8555-555555555555";

fn test_hub() -> (Arc<Hub>, UnixStream) {
    let (wake_rx, wake_tx) = UnixStream::pair().expect("create test wakeup pair");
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

fn admit_client(hub: &Hub) -> u64 {
    let mut state = hold(&hub.state);
    let (id, _) = state.admit(None);
    state.clients.insert(id, Client::new(Role::Full, None));
    id
}

#[rstest]
#[case::older(Way::Older, 135, 1)]
#[case::newer(Way::Newer, 0, 1)]
fn answer_page_reads_entries_from_valid_transcript(
    #[case] way: Way,
    #[case] line: u64,
    #[case] expected_len: usize,
) {
    let transcript =
        fixtures!("workers/claude/projects/-work-shop").file(format!("{SESSION_1}.jsonl"));
    let FromDaemon::Page {
        path,
        list,
        way: got_way,
        at,
        entries,
        more,
        failed,
    } = answer_page(Job::page(
        transcript.path().to_path_buf(),
        way,
        List::Log,
        EntryId { line, index: 0 },
        10,
    ))
    else {
        panic!("expected FromDaemon::Page");
    };
    assert_eq!(path, transcript.path());
    assert_eq!(
        (list, got_way, at, entries.len(), more, failed),
        (
            List::Log,
            way,
            EntryId { line, index: 0 },
            expected_len,
            false,
            None,
        )
    );
}

#[test]
fn answer_page_around_reads_entries_and_reports_missing_file() {
    let transcript =
        fixtures!("workers/claude/projects/-work-shop").file(format!("{SESSION_1}.jsonl"));
    let FromDaemon::Around {
        path,
        list,
        ask,
        entries,
        older,
        place,
        failed,
    } = answer_page(Job::around(
        transcript.path().to_path_buf(),
        List::Log,
        0,
        10,
        7,
    ))
    else {
        panic!("expected FromDaemon::Around");
    };
    assert_eq!(path, transcript.path());
    assert_eq!(
        (list, ask, entries.len(), older, place, failed),
        (
            List::Log,
            7,
            2,
            false,
            Some(EntryId { line: 0, index: 0 }),
            None,
        )
    );

    let suite = suite!();
    let missing = suite.scenario("missing").join("gone.jsonl");
    let io_error = File::open(&missing).unwrap_err();
    let FromDaemon::Around {
        path,
        list,
        ask,
        entries,
        older,
        place,
        failed,
    } = answer_page(Job::around(missing.clone(), List::Log, 0, 10, 9))
    else {
        panic!("expected FromDaemon::Around");
    };
    assert_eq!(path, missing);
    assert_eq!(
        (list, ask, entries.len(), older, place),
        (List::Log, 9, 0, true, None)
    );
    assert_eq!(
        failed.as_deref(),
        Some(
            format!(
                "could not read the transcript {}: {io_error}",
                missing.display()
            )
            .as_str()
        )
    );
}

#[test]
fn load_catalog_populates_and_reuses_fresh_entry() {
    let (hub, _wake_rx) = test_hub();
    let claude = fixtures!("workers/claude");
    let first = load_catalog_from(&hub, claude.path()).expect("initial catalog load");
    let second = load_catalog_from(&hub, claude.path()).expect("cached catalog load");
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn search_answers_blank_and_non_empty_queries() {
    let (hub, _wake_rx) = test_hub();
    let claude = fixtures!("workers/claude");
    let client_id = admit_client(&hub);
    let generation = AtomicU64::new(1);

    search_in(
        &hub,
        claude.path(),
        client_id,
        &generation,
        (1, "   ".to_owned(), None),
    );
    let blank = hold(&hub.state)
        .clients
        .get_mut(&client_id)
        .expect("admitted client")
        .outbound
        .pop_front()
        .expect("blank hits reply");
    assert!(
        matches!(
            blank,
            FromDaemon::Hits {
                id: 1,
                ref hits,
                read: 0,
                total: 0,
            } if hits.is_empty()
        ),
        "{blank:?}"
    );

    generation.store(2, Ordering::Release);
    search_in(
        &hub,
        claude.path(),
        client_id,
        &generation,
        (2, "checkout".to_owned(), None),
    );
    let queued = hold(&hub.state)
        .clients
        .get_mut(&client_id)
        .expect("admitted client")
        .outbound
        .pop_front()
        .expect("initial hits reply");
    assert!(
        matches!(
            queued,
            FromDaemon::Hits {
                id: 2,
                hits: _,
                read: 0,
                total: _,
            }
        ),
        "{queued:?}"
    );
}

#[test]
fn stream_search_ranks_pane_sessions_and_streams_deep_chunks() {
    let (hub, _wake_rx) = test_hub();
    let client_id = admit_client(&hub);
    let claude = fixtures!("workers/claude");
    let catalog = catalog::load(claude.path(), &HashSet::new()).unwrap();
    assert_eq!(catalog.len(), 5);

    let transcript = claude.file(format!("projects/-work-shop/{SESSION_1}.jsonl"));
    hold(&hub.state).panes.push(Pane {
        session_id: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
        block_id: "block-shop".to_owned(),
        name: "work".to_owned(),
        status: Status::Idle,
        tab: "tab 1".to_owned(),
        progress: None,
        msg: None,
        sessions: vec![(
            Agent {
                session_id: SESSION_1.to_owned(),
                cwd: "/work/shop".to_owned(),
                title: "Fix the checkout total".to_owned(),
                idle: None,
                transcript: transcript.path().to_path_buf(),
            },
            false,
        )],
        closed: false,
        opened: false,
    });

    stream_search(
        &hub,
        (client_id, 42),
        &catalog,
        &catalog::terms("checkout"),
        Some("block-shop"),
        || false,
    );

    let messages: Vec<FromDaemon> = hold(&hub.state)
        .clients
        .get_mut(&client_id)
        .expect("admitted client")
        .outbound
        .drain(..)
        .collect();
    assert_eq!(messages.len(), 3);

    let mut progress = Vec::new();
    let mut initial_ids = Vec::new();
    let mut deep_ids = Vec::new();
    for message in messages {
        let FromDaemon::Hits {
            id,
            hits,
            read,
            total,
        } = message
        else {
            panic!("expected Hits, got {message:?}");
        };
        assert_eq!((id, total), (42, 5));
        progress.push(read);
        let ids: Vec<String> = hits.into_iter().map(|hit| hit.agent.session_id).collect();
        if read == 0 {
            initial_ids.extend(ids);
        } else {
            deep_ids.extend(ids);
        }
    }
    assert_eq!(progress, [0, 4, 5]);
    assert_eq!(initial_ids, [SESSION_1]);
    assert_eq!(deep_ids.len(), 2);
    assert!(deep_ids.iter().any(|id| id == SESSION_2));
    assert!(deep_ids.iter().any(|id| id == SESSION_5));
}

#[test]
fn stream_search_stops_on_stale_missing_or_overflowed_client() {
    let (hub, _wake_rx) = test_hub();
    let claude = fixtures!("workers/claude");
    let catalog = catalog::load(claude.path(), &HashSet::new()).unwrap();
    let terms = catalog::terms("checkout");

    // 1. Unknown client returns immediately without panicking.
    stream_search(&hub, (999, 1), &catalog, &terms, None, || false);

    // 2. Stale search stops before scanning deep chunks.
    let stale_client = admit_client(&hub);
    let is_stale = AtomicBool::new(true);
    stream_search(&hub, (stale_client, 2), &catalog, &terms, None, || {
        is_stale.load(Ordering::Acquire)
    });
    let stale_count = hold(&hub.state)
        .clients
        .get(&stale_client)
        .expect("stale client")
        .outbound
        .len();
    assert_eq!(stale_count, 1);

    // 3. Overflowing client queue during chunk 1 stops chunk 2.
    let full_client = admit_client(&hub);
    {
        let mut state = hold(&hub.state);
        for index in 0..(QUEUE - 1) {
            state.enqueue(
                full_client,
                FromDaemon::Notice {
                    text: format!("fill-{index}"),
                },
            );
        }
        drop(state);
    }
    stream_search(&hub, (full_client, 3), &catalog, &terms, None, || false);
    assert!(
        hold(&hub.state)
            .clients
            .get(&full_client)
            .expect("full client")
            .overflowed
    );
}
