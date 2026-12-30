use ctl_fixture::{fixture, suite};
use rawr_core::{session, status::Status};
use rstest::rstest;
use serde_json::json;

use super::{Row, from_records, name, rows};
use crate::{
    Client, State, StatusRecord,
    fake::{FakeServer, HANDSHAKE},
};

fn record(id: &str, state: State, app: &str) -> StatusRecord {
    StatusRecord {
        id: id.to_owned(),
        state,
        app: Some(app.to_owned()),
        effective_app: Some(app.to_owned()),
        wait: None,
        progress: None,
        msg: None,
    }
}

#[test]
fn a_session_waits_on_a_permission_prompt() {
    let status = from_records(&[record("", State::Blocked, "claude-code")]);
    assert_eq!(status, Status::NeedsInput);
    assert_eq!(status.word(), "Needs input");
}

#[test]
fn a_finished_turn_with_a_background_task_still_running() {
    let status = from_records(&[
        record("", State::Done, "claude-code"),
        record("agent-1", State::Working, "claude-code"),
    ]);
    assert_eq!(status, Status::Working);
}

#[test]
fn a_pane_whose_claude_has_exited() {
    assert_eq!(from_records(&[]), Status::Stopped);
}

#[test]
fn the_other_root_states_have_their_words() {
    let root = |state| from_records(&[record("", state, "claude-code")]);
    assert_eq!(root(State::Working), Status::Working);
    assert_eq!(root(State::Done), Status::Done);
    assert_eq!(root(State::Idle), Status::Idle);
    assert_eq!(root(State::Error), Status::Failed);
}

#[rstest]
#[case::error(State::Error)]
#[case::idle(State::Idle)]
#[case::done(State::Done)]
fn a_working_child_makes_an_idle_or_failed_pane_working(#[case] state: State) {
    let child = record("agent-1", State::Working, "claude-code");
    let status = from_records(&[record("", state, "claude-code"), child]);
    assert_eq!(status, Status::Working);
}

#[test]
fn a_pane_waiting_for_the_user_needs_input_while_a_child_runs() {
    let status = from_records(&[
        record("", State::Blocked, "claude-code"),
        record("agent-1", State::Working, "claude-code"),
    ]);
    assert_eq!(status, Status::NeedsInput);
}

#[rstest]
#[case::done(State::Done)]
#[case::idle(State::Idle)]
#[case::error(State::Error)]
fn a_finished_child_does_not_make_the_pane_working(#[case] child: State) {
    let finished = record("agent-1", child, "claude-code");
    let root = |state| record("", state, "claude-code");
    let word = |state| from_records(&[root(state), finished.clone()]);
    assert_eq!(word(State::Blocked), Status::NeedsInput);
    assert_eq!(word(State::Done), Status::Done);
    assert_eq!(word(State::Error), Status::Failed);
}

#[test]
fn a_program_that_is_not_claude_is_not_a_running_claude() {
    let status = from_records(&[record("", State::Working, "cargo")]);
    assert_eq!(status, Status::Stopped);
}

#[test]
fn a_pane_without_a_label_shows_its_short_id() {
    assert_eq!(name("work", "session:0190a000-0000"), "work");
    assert_eq!(name("", "block:0190f3a2-7c41-7e10"), "0190f3a2");
}

#[test]
fn a_row_for_each_terminal_whose_index_lists_a_session() {
    let suite = suite!();
    let root = suite.scenario("rows");
    let transcript = root.file(
        "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33.jsonl",
        r#"{"type":"custom-title","customTitle":"Fix checkout"}"#,
    );
    let missing = root.join("no-transcript.jsonl");
    for (block, transcript) in [
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08", &transcript),
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09", &missing),
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0c", &missing),
    ] {
        let index = json!({
            "entries": [{
                "session_id": "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33",
                "cwd": "/work/shop",
                "transcript": transcript,
            }]
        });
        root.file(format!("{block}.json"), index.to_string());
    }

    let status_script = fixture!("rex/status.jsonl").text();
    let server = FakeServer::start("status", &[HANDSHAKE, status_script.as_str()]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let found = rows(&mut client, root.path()).unwrap();
    drop(client);
    server.finish();

    let row = |pane: &str, title: &str, status, block: &str| Row {
        pane: pane.to_owned(),
        title: title.to_owned(),
        folder: "/work/shop".to_owned(),
        status,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: format!("block:{block}"),
    };
    assert_eq!(
        found,
        [
            row(
                "work/shell",
                "Fix checkout",
                Status::NeedsPermission,
                "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08"
            ),
            row(
                "work/0190f3a2",
                session::UNTITLED,
                Status::Stopped,
                "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09"
            ),
        ]
    );
}
