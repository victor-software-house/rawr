//! `rawr status`: one row per Rex pane whose index lists a Claude session,
//! with the status word taken from the pane's program status records.

use std::path::Path;

use anyhow::Result;
use ctl_core::prelude::*;
use serde::Serialize;

use crate::index::{BlockId, Entry, PaneIndex};
use crate::rex::{Block, Client, Kind, Session, State, StatusRecord, session_is_gone};
use crate::session;

/// The program name Claude Code reports its status under.
const CLAUDE: &str = "claude-code";

/// What a pane's Claude is doing, one word for every state and kind the
/// Program Status Protocol has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    /// `blocked` with `kind=permission`: approval to do something.
    NeedsPermission,
    /// `blocked` with `kind=question`: an answer the user must type.
    NeedsAnswer,
    /// `blocked` with `kind=auth`: a login, token or credential.
    NeedsLogin,
    /// `blocked` with no kind, or one the protocol does not name.
    NeedsInput,
    /// `error`: failed and stopped.
    Failed,
    /// `done`: finished a piece of work the user has not looked at yet.
    Done,
    /// `working`, at the root or in any child record.
    Working,
    /// `idle`: at rest, waiting for the next instruction.
    Idle,
    /// No Claude reports a status in the pane, though its index lists a
    /// session.
    Stopped,
}

impl Status {
    /// The word `rawr status` shows.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::NeedsPermission => "Needs permission",
            Self::NeedsAnswer => "Needs an answer",
            Self::NeedsLogin => "Needs login",
            Self::NeedsInput => "Needs input",
            Self::Failed => "Failed",
            Self::Done => "Done",
            Self::Working => "Working",
            Self::Idle => "Idle",
            Self::Stopped => "Stopped",
        }
    }

    /// Whether the user has to act before the pane's Claude can go on.
    pub(crate) const fn needs_user(self) -> bool {
        match self {
            Self::NeedsPermission | Self::NeedsAnswer | Self::NeedsLogin | Self::NeedsInput => true,
            Self::Failed | Self::Done | Self::Working | Self::Idle | Self::Stopped => false,
        }
    }

    const fn blocked(kind: Option<Kind>) -> Self {
        match kind {
            Some(Kind::Permission) => Self::NeedsPermission,
            Some(Kind::Question) => Self::NeedsAnswer,
            Some(Kind::Auth) => Self::NeedsLogin,
            Some(Kind::Unspecified) | None => Self::NeedsInput,
        }
    }

    /// The word of a block, from its program status records.
    ///
    /// Only records of Claude Code count: a program that took the pane over
    /// after Claude exited reports its own status, and the pane's Claude has
    /// stopped. A record that waits for the user, root or child, wins, because
    /// the user has to act. Otherwise a root that is working, or any working
    /// child record (a background task), reads Working; a child that has
    /// finished counts for nothing, and the root's own state decides.
    pub(crate) fn from_records(records: &[StatusRecord]) -> Self {
        let claude = claude_records(records);
        if claude.is_empty() {
            return Self::Stopped;
        }
        if let Some(waiting) = deciding(&claude).filter(|record| record.state == State::Blocked) {
            return Self::blocked(waiting.kind);
        }
        if claude.iter().any(|record| record.state == State::Working) {
            return Self::Working;
        }
        // No record waits or works here, so the root rests, finished or failed.
        match claude
            .iter()
            .find(|record| record.id.is_empty())
            .map(|record| record.state)
        {
            Some(State::Error) => Self::Failed,
            Some(State::Done) => Self::Done,
            Some(State::Idle | State::Working | State::Blocked) | None => Self::Idle,
        }
    }

    /// The progress and the line of the record that decides the word: the
    /// one waiting for the user, else a working one, else the root.
    pub(crate) fn detail(records: &[StatusRecord]) -> (Option<u8>, Option<String>) {
        let claude = claude_records(records);
        deciding(&claude).map_or((None, None), |record| (record.progress, record.msg.clone()))
    }

    /// The role of the word, which tells whether the pane needs someone.
    const fn role(self) -> Role {
        match self {
            Self::NeedsPermission | Self::NeedsAnswer | Self::NeedsLogin | Self::NeedsInput => {
                Role::Warning
            }
            Self::Failed => Role::Error,
            Self::Done => Role::Value,
            Self::Working => Role::Success,
            Self::Idle | Self::Stopped => Role::Muted,
        }
    }
}

/// The records Claude Code reported.
fn claude_records(records: &[StatusRecord]) -> Vec<&StatusRecord> {
    records
        .iter()
        .filter(|record| record.effective_app.as_deref().or(record.app.as_deref()) == Some(CLAUDE))
        .collect()
}

/// The record that decides a pane's word: one waiting for the user, root
/// first; else a working one, root first; else the root.
fn deciding<'a>(claude: &[&'a StatusRecord]) -> Option<&'a StatusRecord> {
    let first = |state: State| {
        claude
            .iter()
            .filter(|record| record.state == state)
            .min_by_key(|record| !record.id.is_empty())
            .copied()
    };
    first(State::Blocked)
        .or_else(|| first(State::Working))
        .or_else(|| claude.iter().find(|record| record.id.is_empty()).copied())
}

/// One pane, as `rawr status` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    /// The session's label and the block's label, each its short ID when it
    /// has no label.
    pub(crate) pane: String,
    /// The title of the pane's newest session.
    pub(crate) title: String,
    /// The folder the pane's newest session started in.
    pub(crate) folder: String,
    pub(crate) status: Status,
    /// The pane's newest session, by ID, which `rawr resume` takes.
    pub(crate) session: String,
    /// The pane, by Rex block ID.
    pub(crate) block: String,
}

impl Row {
    fn new(session: &Session, block: &Block, newest: &Entry, status: Status) -> Self {
        Self {
            pane: format!(
                "{}/{}",
                name(&session.label, &session.id),
                name(&block.label, &block.id)
            ),
            title: session::transcript_title(&newest.transcript).map_or_else(
                || session::UNTITLED.to_owned(),
                |title| session::sanitize(&title),
            ),
            folder: newest.cwd.display().to_string(),
            status,
            session: newest.session_id.clone(),
            block: block.id.clone(),
        }
    }
}

/// `label`, or the first 8 characters of `id` after its `kind:` prefix.
pub(crate) fn name(label: &str, id: &str) -> String {
    if !label.is_empty() {
        return label.to_owned();
    }
    let bare = id.split_once(':').map_or(id, |(_, bare)| bare);
    bare.chars().take(8).collect()
}

/// The cells of a row. The status word takes the role of its status, and the
/// placeholder for an untitled session is muted.
fn cells(row: &Row) -> [Text; 4] {
    let title = if row.title == session::UNTITLED {
        Text::new().muted(row.title.as_str())
    } else {
        Text::plain(row.title.as_str())
    };
    [
        Text::plain(row.pane.as_str()),
        title,
        session::path_text(&row.folder),
        Text::new().span(row.status.role(), row.status.word()),
    ]
}

/// The table of rows, which `rawr status` prints.
pub(crate) fn table(rows: &[Row]) -> Table {
    rows.iter().fold(
        Table::new(["Pane", "Title", "Folder", "Status"]),
        |table, row| table.row(cells(row)),
    )
}

/// One row for each terminal block of the Rex server whose pane index under
/// `dir` lists a session, in the server's order.
///
/// # Errors
///
/// Fails when any call to the Rex server is refused or an index file cannot be
/// read.
pub(crate) fn rows(client: &mut Client, dir: &Path) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for session in client.sessions()? {
        // A session that closed since the listing has no rows.
        let blocks = match client.blocks(&session) {
            Ok(blocks) => blocks,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        for block in blocks {
            if !block.is_terminal() {
                continue;
            }
            let pane = PaneIndex::load(dir, &BlockId::try_new(&block.id)?)?;
            let Some(newest) = pane.entries().first() else {
                continue;
            };
            // A block or session that closed since the listing has no row.
            let Some(records) = client.program_status(&session, &block)? else {
                continue;
            };
            rows.push(Row::new(
                &session,
                &block,
                newest,
                Status::from_records(&records),
            ));
        }
    }
    Ok(rows)
}

pub(crate) mod sessions;

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use super::*;
    use crate::rex::fake::FakeServer;

    const HANDSHAKE: &str = include_str!("../testdata/rex/handshake.jsonl");
    const STATUS: &str = include_str!("../testdata/rex/status.jsonl");

    fn record(id: &str, state: State, app: &str) -> StatusRecord {
        StatusRecord {
            id: id.to_owned(),
            state,
            app: Some(app.to_owned()),
            effective_app: Some(app.to_owned()),
            kind: None,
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
}
