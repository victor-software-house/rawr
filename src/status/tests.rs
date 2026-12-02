use std::{env, fs, process};

use super::*;
use crate::rex::fake::FakeServer;

const HANDSHAKE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/handshake.jsonl"
));
const STATUS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/status.jsonl"
));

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
    let status = Status::from_records(&[record("", State::Blocked, "claude-code")]);
    assert_eq!(status, Status::NeedsInput);
    assert_eq!(status.word(), "Needs input");
}

#[test]
fn a_finished_turn_with_a_background_task_still_running() {
    let status = Status::from_records(&[
        record("", State::Done, "claude-code"),
        record("agent-1", State::Working, "claude-code"),
    ]);
    assert_eq!(status, Status::Working);
}

#[test]
fn a_pane_whose_claude_has_exited() {
    assert_eq!(Status::from_records(&[]), Status::Stopped);
}

#[test]
fn the_other_root_states_have_their_words() {
    let root = |state| Status::from_records(&[record("", state, "claude-code")]);
    assert_eq!(root(State::Working), Status::Working);
    assert_eq!(root(State::Done), Status::Done);
    assert_eq!(root(State::Idle), Status::Idle);
    assert_eq!(root(State::Error), Status::Failed);
}

#[test]
fn a_working_child_makes_an_idle_or_failed_pane_working() {
    let child = record("agent-1", State::Working, "claude-code");
    for state in [State::Error, State::Idle, State::Done] {
        let status = Status::from_records(&[record("", state, "claude-code"), child.clone()]);
        assert_eq!(status, Status::Working);
    }
}

#[test]
fn a_pane_waiting_for_the_user_needs_input_while_a_child_runs() {
    let status = Status::from_records(&[
        record("", State::Blocked, "claude-code"),
        record("agent-1", State::Working, "claude-code"),
    ]);
    assert_eq!(status, Status::NeedsInput);
}

#[test]
fn a_finished_child_does_not_make_the_pane_working() {
    for child in [State::Done, State::Idle, State::Error] {
        let finished = record("agent-1", child, "claude-code");
        let root = |state| record("", state, "claude-code");
        let word = |state| Status::from_records(&[root(state), finished.clone()]);
        assert_eq!(word(State::Blocked), Status::NeedsInput);
        assert_eq!(word(State::Done), Status::Done);
        assert_eq!(word(State::Error), Status::Failed);
    }
}

#[test]
fn a_program_that_is_not_claude_is_not_a_running_claude() {
    let status = Status::from_records(&[record("", State::Working, "cargo")]);
    assert_eq!(status, Status::Stopped);
}

#[test]
fn a_long_title_wraps_at_80_columns_and_keeps_every_word() {
    let title =
        "Move the checkout service onto the new payments queue and retire the old worker pool";
    let rows = [Row {
        pane: "work/shell".to_owned(),
        title: title.to_owned(),
        folder: "/work/shop".to_owned(),
        status: Status::Working,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    }];
    let text = Document::new()
        .table(table(&rows))
        .render(RenderOptions::new(ColorMode::Never).width(80));
    assert!(
        text.lines().all(|line| line.chars().count() <= 80),
        "{text}"
    );
    assert!(!text.contains('…'), "{text}");
    let words: Vec<&str> = text.split_whitespace().collect();
    for word in title.split_whitespace() {
        assert!(words.contains(&word), "{word} is missing from {text}");
    }
}

#[test]
fn the_folder_is_a_hyperlink_where_colour_is_forced_and_text_elsewhere() {
    let row = |folder: &str| Row {
        pane: "work/shell".to_owned(),
        title: "Fix checkout".to_owned(),
        folder: folder.to_owned(),
        status: Status::Idle,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    };
    let render = |color, folder: &str| {
        Document::new()
            .table(table(&[row(folder)]))
            .render(RenderOptions::new(color).width(200))
    };
    let linked = render(ColorMode::Always, "/work/shop");
    assert!(
        linked.contains("\u{1b}]8;;file:///work/shop\u{1b}\\/work/shop\u{1b}]8;;\u{1b}\\"),
        "{linked:?}"
    );
    let plain = render(ColorMode::Never, "/work/shop");
    assert!(
        plain.contains("/work/shop") && !plain.contains('\u{1b}'),
        "{plain:?}"
    );
    let relative = render(ColorMode::Always, "work/shop");
    assert!(!relative.contains("]8;;file"), "{relative:?}");
}

#[test]
fn the_status_and_an_untitled_session_carry_their_roles() {
    let roles = [
        (Status::Working, Role::Success),
        (Status::NeedsPermission, Role::Warning),
        (Status::NeedsAnswer, Role::Warning),
        (Status::NeedsLogin, Role::Warning),
        (Status::NeedsInput, Role::Warning),
        (Status::Failed, Role::Error),
        (Status::Done, Role::Value),
        (Status::Idle, Role::Muted),
        (Status::Stopped, Role::Muted),
    ];
    let row = |title: &str, status| Row {
        pane: "work/shell".to_owned(),
        title: title.to_owned(),
        folder: "/work/shop".to_owned(),
        status,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    };
    for (status, role) in roles {
        let made = cells(&row("Fix checkout", status));
        let [status_span] = made[3].spans() else {
            panic!("the status cell is one span");
        };
        assert_eq!(status_span.role(), role, "{status:?}");
        assert_eq!(status_span.value(), status.word());
    }
    let titled = cells(&row("Fix checkout", Status::Idle));
    assert_eq!(titled[1].spans()[0].role(), Role::Plain);
    let untitled = cells(&row(session::UNTITLED, Status::Idle));
    assert_eq!(untitled[1].spans()[0].role(), Role::Muted);
}

#[test]
fn a_pane_without_a_label_shows_its_short_id() {
    assert_eq!(name("work", "session:0190a000-0000"), "work");
    assert_eq!(name("", "block:0190f3a2-7c41-7e10"), "0190f3a2");
}

#[test]
fn a_row_for_each_terminal_whose_index_lists_a_session() {
    let dir = env::temp_dir().join(format!("rawr-status-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let transcript = dir.join("6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33.jsonl");
    fs::write(
        &transcript,
        "{\"type\":\"custom-title\",\"customTitle\":\"Fix checkout\"}\n",
    )
    .unwrap();
    let missing = dir.join("no-transcript.jsonl");
    for (block, transcript) in [
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08", &transcript),
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09", &missing),
        ("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0c", &missing),
    ] {
        let index = serde_json::json!({
            "entries": [{
                "session_id": "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33",
                "cwd": "/work/shop",
                "transcript": transcript,
            }]
        });
        fs::write(dir.join(format!("{block}.json")), index.to_string()).unwrap();
    }

    let server = FakeServer::start("status", &[HANDSHAKE, STATUS]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let found = rows(&mut client, &dir).unwrap();
    drop(client);
    server.finish();
    fs::remove_dir_all(&dir).unwrap();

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
