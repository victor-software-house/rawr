use std::{collections::HashSet, path::PathBuf};

use ctl_fixture::{fixture, fixtures, suite};
use rawr_app::Mode as AppMode;
use rawr_core::{index::BlockId, session::Agent};
use rawr_rex::fake::{FakeServer, HANDSHAKE};
use rstest::rstest;

use super::{
    StderrStream, open_app_with, pane_agents_in, pane_owns_process_at, run_resume_stand_in_with,
    run_startup_with, stand_in_title, startup_rex_pane_from,
};
use crate::outcome::Outcome;

const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const BLOCK: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const CART: &str = "c47a9e05-6b2d-4f18-8e3a-1d5c7b0f9a63";

const REX_VARS: [(&str, &str); 3] = [
    ("TERM_PROGRAM", "rex"),
    ("REX_SESSION", REX_SESSION),
    ("REX_BLOCK", BLOCK),
];
const VSCODE_VARS: [(&str, &str); 4] = [
    ("TERM_PROGRAM", "rex"),
    ("REX_SESSION", REX_SESSION),
    ("REX_BLOCK", BLOCK),
    ("VSCODE_PID", "4242"),
];
const ITERM_VARS: [(&str, &str); 3] = [
    ("TERM_PROGRAM", "iTerm.app"),
    ("REX_SESSION", REX_SESSION),
    ("REX_BLOCK", BLOCK),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectOwned {
    Owned,
    Unowned,
}

fn sample_agent(title: &str, cwd: &str) -> Agent {
    Agent {
        session_id: SHOP.to_owned(),
        cwd: cwd.to_owned(),
        title: title.to_owned(),
        idle: None,
        transcript: PathBuf::from("/work/shop/session.jsonl"),
    }
}

#[test]
fn pane_agents_in_loads_resumable_sessions_and_filters_live_ones() {
    let claude = fixtures!("claude");
    let suite = suite!();
    let state = suite.scenario("pane-agents");
    let block = BlockId::try_new(BLOCK).expect("valid block id");
    let index = serde_json::json!({
        "entries": [
            {
                "session_id": SHOP,
                "cwd": "/work/shop",
                "transcript": claude.path().join(format!("projects/-work-shop/{SHOP}.jsonl")),
                "recorded_at": 2,
            },
            {
                "session_id": CART,
                "cwd": "/work/shop",
                "transcript": claude.path().join(format!("projects/-work-shop/{CART}.jsonl")),
                "recorded_at": 1,
            },
        ]
    });
    state.file(format!("{}.json", block.as_str()), index.to_string());

    let all = pane_agents_in(state.path(), &block, &HashSet::new()).expect("load pane agents");
    let ids: Vec<&str> = all.iter().map(|agent| agent.session_id.as_str()).collect();
    assert_eq!(ids, [SHOP, CART]);

    let live = HashSet::from([SHOP.to_owned()]);
    let filtered = pane_agents_in(state.path(), &block, &live).expect("filter live sessions");
    let ids: Vec<&str> = filtered
        .iter()
        .map(|agent| agent.session_id.as_str())
        .collect();
    assert_eq!(ids, [CART]);
}

#[rstest]
#[case::pipe(StderrStream::Pipe, &REX_VARS, None)]
#[case::rex_terminal(StderrStream::Terminal, &REX_VARS, Some((REX_SESSION, BLOCK)))]
#[case::vscode_terminal(StderrStream::Terminal, &VSCODE_VARS, None)]
#[case::iterm_terminal(StderrStream::Terminal, &ITERM_VARS, None)]
fn startup_rex_pane_from_requires_terminal_and_rex_environment(
    #[case] stderr: StderrStream,
    #[case] vars: &[(&str, &str)],
    #[case] expected: Option<(&str, &str)>,
) {
    let actual = startup_rex_pane_from(stderr, |key| {
        vars.iter()
            .find(|&&(name, _)| name == key)
            .map(|&(_, value)| value.to_owned())
    });
    let expected = expected.map(|(session, block)| (session.to_owned(), block.to_owned()));
    assert_eq!(actual, expected);
}

#[test]
fn run_startup_with_skips_when_outside_rex_or_without_agents_or_ownership() {
    let outside = run_startup_with(
        None,
        || panic!("load_agents should not run outside a Rex pane"),
        |_, _| panic!("owns_pane should not run outside a Rex pane"),
        |_| panic!("launch should not run outside a Rex pane"),
    )
    .expect("outside rex succeeds");
    assert!(matches!(outside, Outcome::Closed));

    let empty = run_startup_with(
        Some((REX_SESSION.to_owned(), BLOCK.to_owned())),
        || Ok(Vec::new()),
        |_, _| panic!("owns_pane should not run when there are no resumable agents"),
        |_| panic!("launch should not run when there are no resumable agents"),
    )
    .expect("empty pane succeeds");
    assert!(matches!(empty, Outcome::Closed));

    let unowned = run_startup_with(
        Some((REX_SESSION.to_owned(), BLOCK.to_owned())),
        || Ok(vec![sample_agent("Fix checkout", "/work/shop")]),
        |session, block| {
            assert_eq!(session, REX_SESSION);
            assert_eq!(block, BLOCK);
            false
        },
        |_| panic!("launch should not run when the pane does not own the process"),
    )
    .expect("unowned pane succeeds");
    assert!(matches!(unowned, Outcome::Closed));
}

#[test]
fn run_startup_with_launches_stand_in_when_pane_owns_process() {
    let mut launched: Option<(String, String)> = None;
    let outcome = run_startup_with(
        Some((REX_SESSION.to_owned(), BLOCK.to_owned())),
        || Ok(vec![sample_agent("Fix checkout", "/work/shop")]),
        |session, block| session == REX_SESSION && block == BLOCK,
        |mode| {
            let AppMode::StandIn { block, title } = mode else {
                panic!("expected StandIn mode");
            };
            launched = Some((block.clone(), title.clone()));
            Ok(Outcome::Closed)
        },
    )
    .expect("startup launch succeeds");
    assert!(matches!(outcome, Outcome::Closed));
    assert_eq!(
        launched,
        Some((BLOCK.to_owned(), "Fix checkout".to_owned()))
    );
}

#[test]
fn run_resume_stand_in_with_handles_pipe_missing_context_and_launch() {
    let piped = run_resume_stand_in_with(
        StderrStream::Pipe,
        Some(BLOCK.to_owned()),
        || panic!("load_agents should not run without a terminal"),
        |_| panic!("launch should not run without a terminal"),
    )
    .expect("pipe check succeeds");
    assert!(matches!(piped, Outcome::Nothing));

    let no_block = run_resume_stand_in_with(
        StderrStream::Terminal,
        None,
        || Ok(vec![sample_agent("Fix checkout", "/work/shop")]),
        |_| panic!("launch should not run without REX_BLOCK"),
    )
    .expect("missing block succeeds");
    assert!(matches!(no_block, Outcome::Closed));

    let no_agents = run_resume_stand_in_with(
        StderrStream::Terminal,
        Some(BLOCK.to_owned()),
        || Ok(Vec::new()),
        |_| panic!("launch should not run with no agents"),
    )
    .expect("empty agents succeeds");
    assert!(matches!(no_agents, Outcome::Closed));

    let mut launched: Option<(String, String)> = None;
    let outcome = run_resume_stand_in_with(
        StderrStream::Terminal,
        Some(BLOCK.to_owned()),
        || Ok(vec![sample_agent("", "/work/shop")]),
        |mode| {
            let AppMode::StandIn { block, title } = mode else {
                panic!("expected StandIn mode");
            };
            launched = Some((block.clone(), title.clone()));
            Ok(Outcome::Closed)
        },
    )
    .expect("resume stand-in launch succeeds");
    assert!(matches!(outcome, Outcome::Closed));
    assert_eq!(launched, Some((BLOCK.to_owned(), "shop".to_owned())));
}

#[rstest]
#[case::foreground_pid("startup-owns-fg", 41001, None, ExpectOwned::Owned)]
#[case::foreground_group("startup-owns-pgrp", 99999, Some(41001), ExpectOwned::Owned)]
#[case::ancestor_pid("startup-owns-ancestor", 40990, None, ExpectOwned::Owned)]
#[case::unrelated_pid("startup-not-owned", 99999, None, ExpectOwned::Unowned)]
fn pane_owns_process_at_checks_fake_rex_server(
    #[case] name: &str,
    #[case] pid: u32,
    #[case] foreground_group: Option<u32>,
    #[case] expected: ExpectOwned,
) {
    let script = fixture!("rex/startup-processes.jsonl").text();
    let server = FakeServer::start(name, &[HANDSHAKE, &script]);
    let owned = pane_owns_process_at(
        Some(&server.endpoint),
        REX_SESSION,
        BLOCK,
        pid,
        foreground_group,
    );
    let actual = if owned { ExpectOwned::Owned } else { ExpectOwned::Unowned };
    assert_eq!(actual, expected);
    server.finish();
}

#[test]
fn pane_owns_process_at_fails_closed_without_reachable_server() {
    assert!(!pane_owns_process_at(None, REX_SESSION, BLOCK, 41001, None));
    let missing = FakeServer::closed_endpoint("startup-missing");
    assert!(!pane_owns_process_at(
        Some(&missing),
        REX_SESSION,
        BLOCK,
        41001,
        None
    ));
}

#[test]
fn open_app_with_handles_pipe_and_closed_tui() {
    let piped = open_app_with(StderrStream::Pipe, || {
        panic!("TUI should not start when stderr is not a terminal")
    })
    .expect("pipe path succeeds");
    assert!(matches!(piped, Outcome::Nothing));

    let closed = open_app_with(StderrStream::Terminal, || Ok(None)).expect("closed TUI succeeds");
    assert!(matches!(closed, Outcome::Closed));
}

#[test]
fn stand_in_title_falls_back_to_cwd_when_path_has_no_file_name() {
    let agent = sample_agent("", "/");
    assert_eq!(stand_in_title(&agent), "/");
}
