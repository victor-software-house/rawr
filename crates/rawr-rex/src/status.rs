//! `rawr status`: one row per Rex pane whose index lists a Claude session,
//! with the status word taken from the pane's program status records.

use std::path::Path;

use anyhow::Result;
use rawr_core::index::{BlockId, Entry, PaneIndex};
use rawr_core::session;
use rawr_core::status::Status;
use serde::Serialize;

use crate::{Block, BlockReason, Client, Session, State, StatusRecord, session_is_gone};

/// The program name Claude Code reports its status under.
const CLAUDE: &str = "claude-code";

const fn blocked(wait: Option<BlockReason>) -> Status {
    match wait {
        Some(BlockReason::Permission) => Status::NeedsPermission,
        Some(BlockReason::Question) => Status::NeedsAnswer,
        Some(BlockReason::Auth) => Status::NeedsLogin,
        Some(BlockReason::Unspecified) | None => Status::NeedsInput,
    }
}

/// Derives a pane's Claude Code [`Status`] from its Rex program status records.
///
/// Only records of Claude Code count: a program that took the pane over after
/// Claude exited reports its own status, and the pane's Claude has stopped. A
/// record waiting for the user (root or child) wins. Otherwise any working
/// record reads `Working`, and failing that the root record decides.
#[must_use]
pub fn from_records(records: &[StatusRecord]) -> Status {
    let claude = claude_records(records);
    if claude.is_empty() {
        return Status::Stopped;
    }
    if let Some(waiting) = deciding(&claude).filter(|record| record.state == State::Blocked) {
        return blocked(waiting.wait);
    }
    if claude.iter().any(|record| record.state == State::Working) {
        return Status::Working;
    }
    match claude
        .iter()
        .find(|record| record.id.is_empty())
        .map(|record| record.state)
    {
        Some(State::Error) => Status::Failed,
        Some(State::Done) => Status::Done,
        Some(State::Idle | State::Working | State::Blocked) | None => Status::Idle,
    }
}

/// Whether any status record on the pane currently reports `State::Working`.
#[must_use]
pub fn has_working_record(records: &[StatusRecord]) -> bool {
    records.iter().any(|record| record.state == State::Working)
}

/// The progress percentage and message line of the deciding Claude status
/// record: waiting for the user first, then working, then the root.
#[must_use]
pub fn detail(records: &[StatusRecord]) -> (Option<u8>, Option<String>) {
    let claude = claude_records(records);
    deciding(&claude).map_or((None, None), |record| (record.progress, record.msg.clone()))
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
pub struct Row {
    /// The session's label and the block's label, each its short ID when it
    /// has no label.
    pub pane: String,
    /// The title of the pane's newest session.
    pub title: String,
    /// The folder the pane's newest session started in.
    pub folder: String,
    /// Current status of Claude in this pane.
    pub status: Status,
    /// The pane's newest session, by ID, which `rawr resume` takes.
    pub session: String,
    /// The pane, by Rex block ID.
    pub block: String,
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
#[must_use]
pub fn name(label: &str, id: &str) -> String {
    if !label.is_empty() {
        return label.to_owned();
    }
    let bare = id.split_once(':').map_or(id, |(_, bare)| bare);
    bare.chars().take(8).collect()
}

/// One row for each terminal block of the Rex server whose pane index under
/// `dir` lists a session, in the server's order.
///
/// # Errors
///
/// Fails when any call to the Rex server is refused or an index file cannot be
/// read.
pub fn rows(client: &mut Client, dir: &Path) -> Result<Vec<Row>> {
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
            rows.push(Row::new(&session, &block, newest, from_records(&records)));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;
