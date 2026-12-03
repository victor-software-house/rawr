//! `rawr status`: one row per Rex pane whose index lists a Claude session,
//! with the status word taken from the pane's program status records.

use std::path::Path;

use anyhow::Result;
use ctl_core::prelude::*;
use serde::Serialize;

use crate::index::{BlockId, Entry, PaneIndex};
use crate::rex::{Block, BlockReason, Client, Session, State, StatusRecord, session_is_gone};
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

    const fn blocked(wait: Option<BlockReason>) -> Self {
        match wait {
            Some(BlockReason::Permission) => Self::NeedsPermission,
            Some(BlockReason::Question) => Self::NeedsAnswer,
            Some(BlockReason::Auth) => Self::NeedsLogin,
            Some(BlockReason::Unspecified) | None => Self::NeedsInput,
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
            return Self::blocked(waiting.wait);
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
mod tests;
