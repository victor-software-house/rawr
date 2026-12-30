//! `rawr resume` against recorded process results under
//! `tests/fixtures/process/` and a fake Rex server.

use std::{path::PathBuf, process};

use anyhow::{Error, anyhow};
use ctl_fixture::{fixtures, suite};
use rawr_rex::{
    Processes,
    fake::{FakeServer, HANDSHAKE},
};
use rstest::rstest;

use super::*;

const SESSION: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const NEAR_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000b";
const BLOCK: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";

fn rex_script(name: &str) -> String {
    fixtures!("rex").read(format!("{name}.jsonl"))
}

fn session() -> SessionId {
    SESSION.parse().unwrap()
}

fn block(raw: &str) -> BlockId {
    BlockId::try_new(raw).unwrap()
}

fn processes(name: &str) -> Processes {
    serde_json::from_str(&fixtures!("process").read(format!("{name}.json"))).unwrap()
}

fn home() -> Session {
    Session {
        id: REX_SESSION.to_owned(),
        label: "work".to_owned(),
    }
}

fn recorded(cwd: &Path) -> Recorded {
    Recorded {
        cwd: cwd.to_path_buf(),
        transcript: cwd.join("t.jsonl"),
        block: Some(block(BLOCK)),
    }
}

#[test]
fn a_session_id_is_a_canonical_uuid() {
    assert_eq!(session().as_str(), SESSION);
    let upper: SessionId = SESSION.to_uppercase().parse().unwrap();
    assert_eq!(upper, session());
}

#[rstest]
#[case::empty("")]
#[case::non_uuid("not-a-uuid")]
#[case::no_hyphens("0f3c2a9e1d4b4c8e9a715b6d2e8f4c10")]
#[case::too_short("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c1")]
#[case::too_long("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c100")]
#[case::non_hex("0f3c2a9g-1d4b-4c8e-9a71-5b6d2e8f4c10")]
#[case::braced("{0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10}")]
#[case::trailing_shell("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10;ls")]
#[case::extra_hyphen("0f3c2a9e-1d4b-4c8e-9a71-5b6d-2e8f4c10")]
fn invalid_session_id_is_rejected(#[case] bad: &str) {
    assert_eq!(bad.parse::<SessionId>(), Err(ParseSessionIdError), "{bad}");
}

#[test]
fn the_target_is_the_named_pane_else_the_recorded_one_unless_a_tab_is_asked() {
    let recorded = block(BLOCK);
    let named = block("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08");
    assert_eq!(
        target(&Asked::Recorded, Some(&recorded)),
        Some(recorded.clone())
    );
    assert_eq!(target(&Asked::Recorded, None), None);
    assert_eq!(
        target(&Asked::Pane(named.clone()), Some(&recorded)),
        Some(named.clone())
    );
    assert_eq!(target(&Asked::Tab, Some(&recorded)), None);
    assert_eq!(
        target(&Asked::PaneOnly(named.clone()), Some(&recorded)),
        Some(named)
    );
}

#[test]
fn a_live_session_is_refused_and_names_its_block() {
    let live = HashSet::from([SESSION.to_owned()]);
    let error = refuse_live(&session(), &live, Some(&block(BLOCK))).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("session {SESSION} already runs, in block {BLOCK}; rawr started nothing")
    );
    let error =
        refuse_live(&session(), &live, None).expect_err("live session without block is refused");
    assert_eq!(
        error.to_string(),
        format!("session {SESSION} already runs; rawr started nothing")
    );
    refuse_live(&session(), &HashSet::new(), Some(&block(BLOCK)))
        .expect("non-live session is accepted");
}

#[test]
fn only_a_plain_binary_path_is_pasted() {
    let line = command_line(Path::new("/opt/homebrew/bin/rawr"), &session());
    assert_eq!(
        line.as_deref(),
        Some(format!("/opt/homebrew/bin/rawr resume --exec {SESSION}").as_str())
    );
    assert!(command_line(Path::new("/home/dev/.cargo/bin/rawr_0.1+x-y"), &session()).is_some());
}

#[rstest]
#[case::space("/Users/dev/My Tools/rawr")]
#[case::single_quote("/opt/rawr's/rawr")]
#[case::dollar("/opt/$HOME/rawr")]
#[case::semicolon("/opt/rawr;ls")]
#[case::non_ascii("/opt/r\u{e9}sum\u{e9}/rawr")]
#[case::backtick("/opt/`id`/rawr")]
#[case::empty("")]
fn binary_path_with_shell_syntax_is_not_pasted(#[case] path: &str) {
    assert_eq!(command_line(Path::new(path), &session()), None, "{path}");
}

#[rstest]
#[case::shell("shell", Some(41000))]
#[case::login_shell("login-shell", Some(41001))]
#[case::script_shell("script-shell", None)]
#[case::script_first("script-first", None)]
#[case::nested_shell("nested-shell", None)]
#[case::vim("vim", None)]
#[case::claude("claude", None)]
fn only_the_panes_own_shell_takes_typing(#[case] name: &str, #[case] expected: Option<u32>) {
    assert_eq!(own_shell(&processes(name)), expected, "{name}");
}

#[test]
fn only_the_marked_pid_after_its_exec_counts_as_the_agent() {
    let rawr = Path::new("/opt/rawr/bin/rawr");
    assert!(!confirmed(None, &processes("forked-shell"), rawr));
    assert!(!confirmed(None, &processes("agent"), rawr));
    assert!(!confirmed(Some(41600), &processes("rawr-exec"), rawr));
    assert!(confirmed(Some(41600), &processes("agent"), rawr));
    assert!(confirmed(Some(41600), &processes("zsh-launcher"), rawr));
    assert!(!confirmed(Some(41599), &processes("agent"), rawr));
    // A failed exec ends the marked process and gives the shell back.
    assert!(!confirmed(Some(41600), &processes("login-shell"), rawr));
}

#[test]
fn a_second_resume_of_a_session_is_refused_while_the_first_holds_it() {
    let suite = suite!();
    let state = suite.scenario("lock");
    let first = lock_session(state.path(), &session()).unwrap();
    let error = lock_session(state.path(), &session()).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("a resume of session {SESSION} is already running; rawr started nothing")
    );
    let other: SessionId = "7c2e5a10-4b8d-4f61-9a3e-2d5b8c1f6e04".parse().unwrap();
    let _other = lock_session(state.path(), &other).unwrap();
    drop(first);
    let _again = lock_session(state.path(), &session()).unwrap();
}

#[test]
fn the_marker_is_written_whole_and_read_back() {
    let suite = suite!();
    let state = suite.scenario("marker");
    let marker = marker_path(state.path(), &session(), &block(BLOCK));
    assert_eq!(
        marker,
        state.join(format!(
            "resume/{SESSION}.01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e.pid"
        ))
    );
    assert_eq!(read_marker(&marker).unwrap(), None);
    write_marker(&marker).unwrap();
    assert_eq!(read_marker(&marker).unwrap(), Some(process::id()));
    remove_marker(&marker).unwrap();
    remove_marker(&marker).unwrap();
    assert_eq!(read_marker(&marker).unwrap(), None);
}

#[test]
fn the_newest_index_entry_wins_over_older_ones_and_the_transcript() {
    let suite = suite!();
    let state = suite.seed("state", fixtures!("locate/state"));
    let claude = suite.scenario("claude");
    let found = locate(state.path(), claude.path(), &session()).unwrap();
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert_eq!(found.block, Some(block(BLOCK)));

    let missing_state = suite.root().join("missing-state");
    let error = locate(&missing_state, claude.path(), &session()).unwrap_err();
    assert!(error.to_string().contains(SESSION), "{error}");

    let claude = claude.seed(fixtures!("locate/claude"));
    let found = locate(&missing_state, claude.path(), &session()).unwrap();
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert_eq!(found.block, None);
}

#[test]
fn a_shell_at_its_prompt_gets_the_line_and_return_and_the_agent_starts() {
    let script = rex_script("resume-pane");
    let server = FakeServer::start("resume-pane", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let line = command_line(Path::new("/opt/rawr/bin/rawr"), &session()).unwrap();
    let typed = type_into(&mut client, REX_SESSION, BLOCK, &line).unwrap();
    assert_eq!(typed, Typed::Sent);
    let suite = suite!();
    let state = suite.scenario("pane");
    let marker_rel = format!("resume/{SESSION}.01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e.pid");
    let marker = state.file(&marker_rel, "41600");
    assert_eq!(marker, marker_path(state.path(), &session(), &block(BLOCK)));
    let rawr = Path::new("/opt/rawr/bin/rawr");
    wait_for_agent(&mut client, REX_SESSION, BLOCK, &marker, rawr, Via::Typed).unwrap();
    assert!(
        !state.exists(&marker_rel),
        "the marker is removed after it is read"
    );
    drop(client);
    server.finish();
}

#[test]
fn a_foreground_that_changes_midway_sends_nothing_more() {
    let script = rex_script("resume-changed");
    let server = FakeServer::start("resume-changed", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let line = command_line(Path::new("/opt/rawr/bin/rawr"), &session()).unwrap();
    let typed = type_into(&mut client, REX_SESSION, BLOCK, &line).unwrap();
    drop(client);
    server.finish();
    assert_eq!(typed, Typed::Declined);
}

#[test]
fn a_pane_whose_shell_leaves_its_prompt_while_rawr_types_is_refused_with_a_reason() {
    let script = rex_script("resume-changed");
    let server = FakeServer::start("resume-pane-only", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let home = Session {
        id: REX_SESSION.to_owned(),
        label: "work".to_owned(),
    };
    let suite = suite!();
    let state = suite.scenario("pane-only");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_pane(
        &mut client,
        &home,
        &block(BLOCK),
        &session(),
        state.path(),
        (rawr, rawr),
    );
    drop(client);
    server.finish();
    assert_eq!(
        tried.unwrap(),
        Tried::Refused("the pane's own shell left its prompt while rawr typed")
    );
}

#[test]
fn a_binary_path_rawr_cannot_paste_is_refused_before_anything_is_typed() {
    let server = FakeServer::start("resume-pane-only-path", &[HANDSHAKE]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let home = Session {
        id: REX_SESSION.to_owned(),
        label: "work".to_owned(),
    };
    let suite = suite!();
    let state = suite.scenario("pane-only-path");
    let exe = Path::new("/Users/dev/My Tools/rawr");
    let tried = try_pane(
        &mut client,
        &home,
        &block(BLOCK),
        &session(),
        state.path(),
        (exe, exe),
    );
    drop(client);
    server.finish();
    assert!(matches!(tried.unwrap(), Tried::Refused(_)));
}

#[test]
fn a_pane_that_shows_a_rawr_window_is_resumed_by_that_window_and_opens_no_tab() {
    let script = rex_script("resume-window");
    let server = FakeServer::start("resume-window", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let suite = suite!();
    let state = suite.scenario("window");
    let cwd = suite.scenario("window-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let marker = marker_path(state.path(), &session(), &block(BLOCK));
    let mut asked = Vec::new();
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(cwd.path())),
        state.path(),
        (rawr, rawr),
        |agent, at| {
            asked.push((agent.clone(), at.to_path_buf()));
            // The window leaves its pid before it replaces itself.
            state.file(at.strip_prefix(state.path())?, "41600");
            Ok(true)
        },
    );
    drop(client);
    server.finish();
    let marker_left = marker.exists();
    assert_eq!(
        tried.unwrap(),
        Tried::Resumed(Resumed {
            session: SESSION.to_owned(),
            rex_session: REX_SESSION.to_owned(),
            block: BLOCK.to_owned(),
            into: Place::Pane,
        })
    );
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0.session_id, SESSION);
    assert_eq!(asked[0].0.cwd, cwd.path().to_str().unwrap());
    assert_eq!(asked[0].1, marker);
    assert!(!marker_left, "the marker is removed after it is read");
}

#[test]
fn a_pane_that_shows_a_rawr_window_is_resumed_even_when_the_binary_path_cannot_be_pasted() {
    let script = rex_script("resume-window");
    let server = FakeServer::start("resume-window-path", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let suite = suite!();
    let state = suite.scenario("window-path");
    let cwd = suite.scenario("window-path-cwd");
    // Rex reports the binary by this path; the shell would run it by one that
    // a line typed into a pane could not carry.
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let exe = Path::new("/Users/dev/My Tools/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(cwd.path())),
        state.path(),
        (exe, rawr),
        |_, at| {
            state.file(at.strip_prefix(state.path())?, "41600");
            Ok(true)
        },
    );
    drop(client);
    server.finish();
    assert!(matches!(tried.unwrap(), Tried::Resumed(_)));
}

#[test]
fn a_fallback_tab_opens_in_the_given_session_and_shows_in_the_app_near_it() {
    let script = rex_script("resume-tab-near");
    let server = FakeServer::start("resume-tab-near", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let recorded = Recorded {
        cwd: PathBuf::from("/work/shop"),
        transcript: PathBuf::from("/work/t.jsonl"),
        block: None,
    };
    // The tab belongs to the Rex session of the pane, while the app that
    // shows it is the one connected to the asking window's session.
    let resumed = open_tab(
        &mut client,
        &session(),
        &recorded,
        REX_SESSION,
        (Focus::Show, Some(NEAR_SESSION)),
    );
    drop(client);
    server.finish();
    assert_eq!(
        resumed.unwrap(),
        Resumed {
            session: SESSION.to_owned(),
            rex_session: REX_SESSION.to_owned(),
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c2a02".to_owned(),
            into: Place::Tab,
        }
    );
}

#[test]
fn a_fallback_tab_opens_in_the_panes_session_else_the_callers_and_never_a_guess() {
    assert_eq!(
        tab_session(Some(home()), Some(NEAR_SESSION)).unwrap(),
        REX_SESSION
    );
    assert_eq!(tab_session(None, Some(NEAR_SESSION)).unwrap(), NEAR_SESSION);
    let error = tab_session(None, None).unwrap_err();
    assert_eq!(
        error.to_string(),
        "no pane of the Rex server has the session and no Rex session is known to open a tab in"
    );
}

#[test]
fn a_pane_that_runs_another_program_is_refused_when_no_window_runs_in_it() {
    let script = rex_script("resume-other-program");
    let server = FakeServer::start("resume-other-program", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let suite = suite!();
    let state = suite.scenario("other-program");
    let cwd = suite.scenario("other-program-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(cwd.path())),
        state.path(),
        (rawr, rawr),
        |_, _| Ok(false),
    );
    drop(client);
    server.finish();
    assert_eq!(
        tried.unwrap(),
        Tried::Refused("the pane runs a program that is neither its own shell nor a rawr window")
    );
}

#[test]
fn a_shell_at_its_prompt_is_typed_into_and_no_window_is_asked() {
    let script = rex_script("resume-place-shell");
    let server = FakeServer::start("resume-place-shell", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let suite = suite!();
    let state = suite.scenario("place-shell");
    let cwd = suite.scenario("place-shell-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(cwd.path())),
        state.path(),
        (rawr, rawr),
        |_, _| bail!("no window is asked"),
    );
    drop(client);
    server.finish();
    // The shell leaves its prompt after the first key, as in the changed
    // foreground above; the answer is the typing's, not a window's.
    assert_eq!(
        tried.unwrap(),
        Tried::Refused("the pane's own shell left its prompt while rawr typed")
    );
}

#[test]
fn a_refused_pane_only_resume_is_an_error_a_caller_can_tell_apart() {
    let error: Error = PaneOnlyRefused("no prompt".to_owned()).into();
    assert!(error.is::<PaneOnlyRefused>());
    assert_eq!(error.to_string(), "no prompt");
    assert!(!anyhow!("claude could not start").is::<PaneOnlyRefused>());
}
