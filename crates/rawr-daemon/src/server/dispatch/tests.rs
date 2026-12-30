use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::Ordering,
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

use ctl_fixture::suite;
use rawr_core::{
    facts::{EntryId, List, Way},
    protocol::{FromDaemon, PROTOCOL, Role, ToDaemon},
};
use rstest::rstest;

use crate::{
    cache::{ClosedGate, FactsCache},
    server::{
        conn::{Conn, Phase},
        mux::Mux,
        state::{FactsJob, Hub, PageJob, SearchJob, State, Workers, hold},
        workers::Job,
    },
    suspend::DraftPolicy,
};

struct DispatchHarness {
    mux: Mux,
    _facts_rx: Receiver<FactsJob>,
    pages_rx: Receiver<PageJob>,
    searches_rx: Receiver<SearchJob>,
    _peers: Vec<UnixStream>,
}

impl DispatchHarness {
    fn new(socket_path: PathBuf) -> Self {
        let (wake_rx, wake_tx) = UnixStream::pair().expect("wakeup pair");
        wake_rx.set_nonblocking(true).expect("nonblocking wake_rx");
        wake_tx.set_nonblocking(true).expect("nonblocking wake_tx");
        let (facts_tx, facts_rx) = mpsc::channel();
        let (pages_tx, pages_rx) = mpsc::channel();
        let (searches_tx, searches_rx) = mpsc::channel();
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
        let (_admit_tx, admit_rx) = mpsc::channel();
        let mut mux = Mux::new(hub, socket_path, None, wake_rx, admit_rx);
        let (peer, ours) = UnixStream::pair().expect("conn pair");
        mux.conns.push(Conn::new(ours));
        Self {
            mux,
            _facts_rx: facts_rx,
            pages_rx,
            searches_rx,
            _peers: vec![peer],
        }
    }

    fn send(&mut self, index: usize, request: &ToDaemon) {
        let line = serde_json::to_vec(request).expect("encode ToDaemon");
        self.mux.handle_line(index, &line);
    }

    fn admit(&mut self) -> u64 {
        self.send(
            0,
            &ToDaemon::Hello {
                protocol: PROTOCOL,
                view: None,
                here: None,
                role: Role::Full,
            },
        );
        let Phase::Admitted {
            id,
            view: _,
            here: _,
            role: _,
            asked: _,
            generation: _,
        } = self.mux.conns[0].phase
        else {
            panic!("expected conn 0 to be admitted");
        };
        id
    }
}

#[test]
fn handle_line_closes_conn_on_invalid_json_and_ignores_missing_index() {
    let suite = suite!();
    let mut harness = DispatchHarness::new(suite.scenario("invalid").join("daemon.sock"));

    // Valid JSON for a non-existent connection index is a safe no-op.
    harness.send(99, &ToDaemon::Drawn);
    assert!(!harness.mux.conns[0].closed);

    // Malformed JSON marks the connection closed.
    harness.mux.handle_line(0, b"{not json");
    assert!(harness.mux.conns[0].closed);
}

#[test]
fn handle_handshake_closes_conn_on_non_hello_request() {
    let suite = suite!();
    let mut harness = DispatchHarness::new(suite.scenario("non-hello").join("daemon.sock"));

    harness.send(0, &ToDaemon::Drawn);
    assert!(harness.mux.conns[0].closed);
}

#[derive(Clone, Copy)]
enum ShutdownExpectation {
    KeepRunning,
    ShutDown,
}

#[rstest]
#[case::older_peer(PROTOCOL - 1, ShutdownExpectation::KeepRunning)]
#[case::newer_peer(PROTOCOL + 1, ShutdownExpectation::ShutDown)]
fn refused_conn_shuts_down_only_for_newer_peer(
    #[case] peer_protocol: u32,
    #[case] expected: ShutdownExpectation,
) {
    let suite = suite!();
    let root = suite.scenario("refused");
    let socket = root.file("daemon.sock", "");
    let mut harness = DispatchHarness::new(socket);

    harness.send(
        0,
        &ToDaemon::Hello {
            protocol: peer_protocol,
            view: None,
            here: None,
            role: Role::Full,
        },
    );
    harness.send(0, &ToDaemon::Shutdown);

    let expected_shutdown = matches!(expected, ShutdownExpectation::ShutDown);
    assert!(harness.mux.conns[0].closed);
    assert_eq!(harness.mux.shutdown, expected_shutdown);
    assert_eq!(root.exists("daemon.sock"), !expected_shutdown);
}

#[test]
fn handle_request_routes_paging_search_hello_and_shutdown() {
    let suite = suite!();
    let root = suite.scenario("dispatch");
    let socket = root.file("daemon.sock", "");
    let mut harness = DispatchHarness::new(socket);
    let client_id = harness.admit();

    // Repeat Hello after admission is a no-op.
    harness.send(
        0,
        &ToDaemon::Hello {
            protocol: PROTOCOL,
            view: None,
            here: None,
            role: Role::Full,
        },
    );
    assert!(!harness.mux.conns[0].closed);

    let transcript = PathBuf::from("/work/shop/session.jsonl");
    harness.send(
        0,
        &ToDaemon::Older {
            path: transcript.clone(),
            list: List::Log,
            before: EntryId { line: 10, index: 1 },
            count: 25,
        },
    );
    let older = harness.pages_rx.try_recv().expect("older page job");
    assert_eq!(older.client_id, client_id);
    assert!(matches!(
        older.job,
        Job::Page(ref path, Way::Older, List::Log, EntryId { line: 10, index: 1 }, 25)
            if *path == transcript
    ));

    harness.send(
        0,
        &ToDaemon::Newer {
            path: transcript.clone(),
            list: List::Activity,
            after: EntryId { line: 2, index: 0 },
            count: 15,
        },
    );
    let newer = harness.pages_rx.try_recv().expect("newer page job");
    assert_eq!(newer.client_id, client_id);
    assert!(matches!(
        newer.job,
        Job::Page(ref path, Way::Newer, List::Activity, EntryId { line: 2, index: 0 }, 15)
            if *path == transcript
    ));

    harness.send(
        0,
        &ToDaemon::Around {
            path: transcript.clone(),
            list: List::Log,
            at: 512,
            count: 20,
            ask: 7,
        },
    );
    let around = harness.pages_rx.try_recv().expect("around page job");
    assert_eq!(around.client_id, client_id);
    assert!(matches!(
        around.job,
        Job::Around(ref path, List::Log, 512, 20, 7) if *path == transcript
    ));

    harness.send(
        0,
        &ToDaemon::Search {
            id: 9,
            query: "checkout".to_owned(),
            pane: Some("block:1".to_owned()),
        },
    );
    let search = harness.searches_rx.try_recv().expect("search job");
    assert_eq!(search.client_id, client_id);
    assert_eq!(search.id, 9);
    assert_eq!(search.latest.load(Ordering::Acquire), 9);
    assert_eq!(search.query, "checkout");
    assert_eq!(search.pane.as_deref(), Some("block:1"));

    harness.send(0, &ToDaemon::Shutdown);
    assert!(harness.mux.shutdown);
    assert!(!root.exists("daemon.sock"));
}

#[rstest]
#[case::skip_draft(DraftPolicy::Skip)]
#[case::force_draft(DraftPolicy::Force)]
fn handle_request_suspend_invalid_block_enqueues_notice(#[case] policy: DraftPolicy) {
    let suite = suite!();
    let mut harness = DispatchHarness::new(suite.scenario("suspend").join("daemon.sock"));
    let client_id = harness.admit();
    hold(&harness.mux.hub.state)
        .clients
        .get_mut(&client_id)
        .expect("admitted client")
        .outbound
        .clear();

    harness.send(
        0,
        &ToDaemon::Suspend {
            block: "not-a-block".to_owned(),
            force: policy == DraftPolicy::Force,
        },
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    let reply = loop {
        let next = hold(&harness.mux.hub.state)
            .clients
            .get_mut(&client_id)
            .expect("admitted client")
            .outbound
            .pop_front();
        if let Some(msg) = next {
            break msg;
        }
        assert!(Instant::now() < deadline, "timed out waiting for notice");
        thread::sleep(Duration::from_millis(5));
    };
    assert!(
        matches!(reply, FromDaemon::Notice { ref text } if !text.is_empty()),
        "{reply:?}"
    );
}
