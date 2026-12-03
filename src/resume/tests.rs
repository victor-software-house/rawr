//! `rawr resume` against recorded process results under
//! `testdata/process/` and a fake Rex server.

use std::env;

use super::*;
use crate::rex::fake::FakeServer;

const HANDSHAKE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/handshake.jsonl"
));
const PANE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-pane.jsonl"
));
const CHANGED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-changed.jsonl"
));
const WINDOW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-window.jsonl"
));
const OTHER_PROGRAM: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-other-program.jsonl"
));
const PLACE_SHELL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-place-shell.jsonl"
));
const TAB_NEAR: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-tab-near.jsonl"
));

const SESSION: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const NEAR_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000b";
const BLOCK: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";

fn session() -> SessionId {
    SESSION.parse().unwrap()
}

fn block(raw: &str) -> BlockId {
    BlockId::try_new(raw).unwrap()
}

fn processes(name: &str) -> Processes {
    let path = format!(
        "{}/testdata/process/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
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

/// An empty folder of its own.
fn folder(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-resume-{name}-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_session_id_is_a_canonical_uuid() {
    assert_eq!(session().as_str(), SESSION);
    let upper: SessionId = SESSION.to_uppercase().parse().unwrap();
    assert_eq!(upper, session());
    for bad in [
        "",
        "not-a-uuid",
        "0f3c2a9e1d4b4c8e9a715b6d2e8f4c10",
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c1",
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c100",
        "0f3c2a9g-1d4b-4c8e-9a71-5b6d2e8f4c10",
        "{0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10}",
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10;ls",
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d-2e8f4c10",
    ] {
        assert_eq!(bad.parse::<SessionId>(), Err(ParseSessionIdError), "{bad}");
    }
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
    let _ =
        refuse_live(&session(), &live, None).expect_err("live session without block is refused");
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
    for path in [
        "/Users/dev/My Tools/rawr",
        "/opt/rawr's/rawr",
        "/opt/$HOME/rawr",
        "/opt/rawr;ls",
        "/opt/r\u{e9}sum\u{e9}/rawr",
        "/opt/`id`/rawr",
        "",
    ] {
        assert_eq!(command_line(Path::new(path), &session()), None, "{path}");
    }
}

#[test]
fn only_the_panes_own_shell_takes_typing() {
    assert_eq!(own_shell(&processes("shell")), Some(41000));
    assert_eq!(own_shell(&processes("login-shell")), Some(41001));
    for name in [
        "script-shell",
        "script-first",
        "nested-shell",
        "vim",
        "claude",
    ] {
        assert_eq!(own_shell(&processes(name)), None, "{name}");
    }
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
    let state = folder("lock");
    let first = lock_session(&state, &session()).unwrap();
    let error = lock_session(&state, &session()).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("a resume of session {SESSION} is already running; rawr started nothing")
    );
    let other: SessionId = "7c2e5a10-4b8d-4f61-9a3e-2d5b8c1f6e04".parse().unwrap();
    let _other = lock_session(&state, &other).unwrap();
    drop(first);
    let _again = lock_session(&state, &session()).unwrap();
    fs::remove_dir_all(&state).unwrap();
}

#[test]
fn the_marker_is_written_whole_and_read_back() {
    let state = folder("marker");
    let marker = marker_path(&state, &session(), &block(BLOCK));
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
    fs::remove_dir_all(&state).unwrap();
}

#[test]
fn the_newest_index_entry_wins_over_older_ones_and_the_transcript() {
    let state = folder("state");
    let claude = folder("claude");
    for (block, cwd, at) in [
        ("01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e", "/work/shop", 200),
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08", "/work/old", 100),
    ] {
        let index = serde_json::json!({ "entries": [{
            "session_id": SESSION, "cwd": cwd, "transcript": "/work/t.jsonl", "recorded_at": at,
        }] });
        fs::write(state.join(format!("{block}.json")), index.to_string()).unwrap();
    }
    let found = locate(&state, &claude, &session()).unwrap();
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert_eq!(found.block, Some(block(BLOCK)));
    fs::remove_dir_all(&state).unwrap();

    let error = locate(&state, &claude, &session()).unwrap_err();
    assert!(error.to_string().contains(SESSION), "{error}");
    let project = claude.join("projects/-work-shop");
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join(format!("{SESSION}.jsonl")),
        "{\"type\":\"user\",\"cwd\":\"/work/shop\"}\n",
    )
    .unwrap();
    let found = locate(&state, &claude, &session()).unwrap();
    fs::remove_dir_all(&claude).unwrap();
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert_eq!(found.block, None);
}

/// A fixture under `testdata/`. The index entries that name an existing
/// transcript give its path from the package root, where `cargo test` runs.
fn fixture_dir(folder: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(folder)
}

/// Recorded in `testdata/claude/`, and in the panes of `testdata/locate/`.
const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";

#[test]
fn the_newest_entry_whose_transcript_exists_wins() {
    let found = locate(
        &fixture_dir("locate/missing-newest"),
        &fixture_dir("claude"),
        &SHOP.parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        found.block,
        Some(block("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f12"))
    );
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert!(found.transcript.exists(), "{}", found.transcript.display());
}

#[test]
fn no_entry_with_a_transcript_takes_the_catalog_folder_and_the_newest_block() {
    let claude = fixture_dir("claude");
    let found = locate(
        &fixture_dir("locate/none-exist"),
        &claude,
        &SHOP.parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        found.block,
        Some(block("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f21"))
    );
    // The entry names /work/elsewhere; the catalog transcript names /work/shop.
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert_eq!(
        found.transcript,
        claude.join("projects/-work-shop/5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21.jsonl")
    );
}

#[test]
fn an_entry_whose_transcript_nothing_has_is_still_found() {
    let found = locate(&fixture_dir("state"), &fixture_dir("claude"), &session()).unwrap();
    assert_eq!(
        found.block,
        Some(block("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01"))
    );
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
}

#[test]
fn a_shell_at_its_prompt_gets_the_line_and_return_and_the_agent_starts() {
    let server = FakeServer::start("resume-pane", &[HANDSHAKE, PANE]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let line = command_line(Path::new("/opt/rawr/bin/rawr"), &session()).unwrap();
    let typed = type_into(&mut client, REX_SESSION, BLOCK, &line).unwrap();
    assert_eq!(typed, Typed::Sent);
    let state = folder("pane");
    let marker = marker_path(&state, &session(), &block(BLOCK));
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    fs::write(&marker, "41600").unwrap();
    let rawr = Path::new("/opt/rawr/bin/rawr");
    wait_for_agent(&mut client, REX_SESSION, BLOCK, &marker, rawr, Via::Typed).unwrap();
    assert!(!marker.exists(), "the marker is removed after it is read");
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
}

#[test]
fn a_foreground_that_changes_midway_sends_nothing_more() {
    let server = FakeServer::start("resume-changed", &[HANDSHAKE, CHANGED]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let line = command_line(Path::new("/opt/rawr/bin/rawr"), &session()).unwrap();
    let typed = type_into(&mut client, REX_SESSION, BLOCK, &line).unwrap();
    drop(client);
    server.finish();
    assert_eq!(typed, Typed::Declined);
}

#[test]
fn a_pane_whose_shell_leaves_its_prompt_while_rawr_types_is_refused_with_a_reason() {
    let server = FakeServer::start("resume-pane-only", &[HANDSHAKE, CHANGED]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let home = Session {
        id: REX_SESSION.to_owned(),
        label: "work".to_owned(),
    };
    let state = folder("pane-only");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_pane(
        &mut client,
        &home,
        &block(BLOCK),
        &session(),
        &state,
        (rawr, rawr),
    );
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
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
    let state = folder("pane-only-path");
    let exe = Path::new("/Users/dev/My Tools/rawr");
    let tried = try_pane(
        &mut client,
        &home,
        &block(BLOCK),
        &session(),
        &state,
        (exe, exe),
    );
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
    assert!(matches!(tried.unwrap(), Tried::Refused(_)));
}

#[test]
fn a_pane_that_shows_a_rawr_window_is_resumed_by_that_window_and_opens_no_tab() {
    let server = FakeServer::start("resume-window", &[HANDSHAKE, WINDOW]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let state = folder("window");
    let cwd = folder("window-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let marker = marker_path(&state, &session(), &block(BLOCK));
    let mut asked = Vec::new();
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(&cwd)),
        &state,
        (rawr, rawr),
        |agent, at| {
            asked.push((agent.clone(), at.to_path_buf()));
            // The window leaves its pid before it replaces itself.
            fs::create_dir_all(at.parent().unwrap())?;
            fs::write(at, "41600")?;
            Ok(true)
        },
    );
    drop(client);
    server.finish();
    let marker_left = marker.exists();
    fs::remove_dir_all(&state).unwrap();
    fs::remove_dir_all(&cwd).unwrap();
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
    assert_eq!(asked[0].0.cwd, cwd.to_str().unwrap());
    assert_eq!(asked[0].1, marker);
    assert!(!marker_left, "the marker is removed after it is read");
}

#[test]
fn a_pane_that_shows_a_rawr_window_is_resumed_even_when_the_binary_path_cannot_be_pasted() {
    let server = FakeServer::start("resume-window-path", &[HANDSHAKE, WINDOW]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let state = folder("window-path");
    let cwd = folder("window-path-cwd");
    // Rex reports the binary by this path; the shell would run it by one that
    // a line typed into a pane could not carry.
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let exe = Path::new("/Users/dev/My Tools/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(&cwd)),
        &state,
        (exe, rawr),
        |_, at| {
            fs::create_dir_all(at.parent().unwrap())?;
            fs::write(at, "41600")?;
            Ok(true)
        },
    );
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
    fs::remove_dir_all(&cwd).unwrap();
    assert!(matches!(tried.unwrap(), Tried::Resumed(_)));
}

#[test]
fn a_fallback_tab_opens_in_the_given_session_and_shows_in_the_app_near_it() {
    let server = FakeServer::start("resume-tab-near", &[HANDSHAKE, TAB_NEAR]);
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
    let server = FakeServer::start("resume-other-program", &[HANDSHAKE, OTHER_PROGRAM]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let state = folder("other-program");
    let cwd = folder("other-program-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(&cwd)),
        &state,
        (rawr, rawr),
        |_, _| Ok(false),
    );
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
    fs::remove_dir_all(&cwd).unwrap();
    assert_eq!(
        tried.unwrap(),
        Tried::Refused("the pane runs a program that is neither its own shell nor a rawr window")
    );
}

#[test]
fn a_shell_at_its_prompt_is_typed_into_and_no_window_is_asked() {
    let server = FakeServer::start("resume-place-shell", &[HANDSHAKE, PLACE_SHELL]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let state = folder("place-shell");
    let cwd = folder("place-shell-cwd");
    let rawr = Path::new("/opt/rawr/bin/rawr");
    let tried = try_place(
        &mut client,
        (&home(), &block(BLOCK)),
        (&session(), &recorded(&cwd)),
        &state,
        (rawr, rawr),
        |_, _| bail!("no window is asked"),
    );
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();
    fs::remove_dir_all(&cwd).unwrap();
    // The shell leaves its prompt after the first key, as in the changed
    // foreground above; the answer is the typing's, not a window's.
    assert_eq!(
        tried.unwrap(),
        Tried::Refused("the pane's own shell left its prompt while rawr typed")
    );
}

#[test]
fn a_refused_pane_only_resume_is_an_error_a_caller_can_tell_apart() {
    let error: anyhow::Error = PaneOnlyRefused("no prompt".to_owned()).into();
    assert!(error.is::<PaneOnlyRefused>());
    assert_eq!(error.to_string(), "no prompt");
    assert!(!anyhow!("claude could not start").is::<PaneOnlyRefused>());
}
