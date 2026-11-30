//! `rawr resume --all`: resumes the newest session of every pane that has
//! one, each in its own pane, and opens no tab.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use ctl_core::prelude::*;
use serde::Serialize;

use crate::index::{BlockId, Entry, PaneIndex};
use crate::resume::{PaneOnlyRefused, Resumed, SessionId, command_line, shell_at};
use crate::rex::{Client, Session, session_is_gone};

/// What became of one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fate {
    /// The resume went into the pane.
    Resumed,
    /// Nothing was typed: the pane could not take the resume.
    Skipped,
    /// The resume failed.
    Failed,
}

impl Fate {
    /// The word `rawr resume --all` shows.
    const fn word(self) -> &'static str {
        match self {
            Self::Resumed => "Resumed",
            Self::Skipped => "Skipped",
            Self::Failed => "Failed",
        }
    }
}

/// One pane, as `rawr resume --all` reports it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    /// The pane's newest session, by ID; none when the pane's index could not
    /// be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) session: Option<String>,
    /// The pane, by Rex block ID.
    pub(crate) block: String,
    pub(crate) outcome: Fate,
    /// Why the pane was skipped or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
}

impl Row {
    /// Whether the resume of this pane failed.
    pub(crate) fn failed(&self) -> bool {
        self.outcome == Fate::Failed
    }
}

/// The table of rows, which `rawr resume --all` prints.
pub(crate) fn table(rows: &[Row]) -> Table {
    rows.iter().fold(
        Table::new(["Session", "Block", "Outcome", "Reason"]),
        |table, row| {
            table.row([
                Text::plain(row.session.as_deref().unwrap_or_default()),
                Text::plain(row.block.as_str()),
                Text::plain(row.outcome.word()),
                Text::plain(row.reason.as_deref().unwrap_or_default()),
            ])
        },
    )
}

/// Resumes the newest session of each terminal block of the Rex server whose
/// pane index under `state` lists one, in the server's order, through
/// `resume`, which types into the block.
///
/// A pane is skipped, and nothing is typed, when a running Claude has the
/// session open (`live`), the session's folder is gone, the binary at `exe` has
/// no path rawr can paste, or the pane's own shell is not in the foreground.
/// A pane whose shell leaves its prompt while `resume` types is skipped too,
/// since `resume` opens no tab. A pane whose resume fails is reported, and
/// the others go on.
///
/// # Errors
///
/// Fails when the Rex server refuses a listing. A pane index that cannot be
/// read is a failed row, not an error.
pub(crate) fn run(
    client: &mut Client,
    state: &Path,
    live: &HashSet<String>,
    exe: &Path,
    mut resume: impl FnMut(&SessionId, &BlockId) -> Result<Resumed>,
) -> Result<Vec<Row>> {
    let checks = Checks { live, exe };
    let mut resumed = HashSet::new();
    let mut rows = Vec::new();
    for home in client.sessions()? {
        // A session that closed since the listing has no rows.
        let blocks = match client.blocks(&home) {
            Ok(blocks) => blocks,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        for listed in blocks.iter().filter(|block| block.is_terminal()) {
            // A block with no index file has no sessions, and one whose ID is
            // no block ID cannot have one.
            let Ok(block) = BlockId::try_new(&listed.id) else {
                continue;
            };
            let pane = match PaneIndex::load(state, &block) {
                Ok(pane) => pane,
                Err(error) => {
                    rows.push(Row {
                        session: None,
                        block: block.rex_id(),
                        outcome: Fate::Failed,
                        reason: Some(format!("{error:#}")),
                    });
                    continue;
                }
            };
            let Some(newest) = pane.entries().first() else {
                continue;
            };
            let (outcome, reason) = match attempt(
                client,
                (&home, &block, newest),
                &checks,
                &mut resumed,
                &mut resume,
            ) {
                Ok(done) => done,
                Err(error) => (Fate::Failed, Some(format!("{error:#}"))),
            };
            rows.push(Row {
                session: Some(newest.session_id.clone()),
                block: block.rex_id(),
                outcome,
                reason,
            });
        }
    }
    Ok(rows)
}

/// What every pane is checked against before rawr types into it.
#[derive(Debug)]
struct Checks<'a> {
    /// The sessions a running Claude has open.
    live: &'a HashSet<String>,
    /// The rawr binary, whose path goes into the pane.
    exe: &'a Path,
}

/// What became of one pane, and why when it was not a plain resume.
type Done = (Fate, Option<String>);

fn skipped(reason: impl Into<String>) -> Done {
    (Fate::Skipped, Some(reason.into()))
}

/// Resumes `newest` in `block`, a pane of `home`, or says why it did not.
/// A session it resumes joins `resumed`, so a session that is newest in two
/// panes resumes once.
fn attempt(
    client: &mut Client,
    pane: (&Session, &BlockId, &Entry),
    checks: &Checks<'_>,
    resumed: &mut HashSet<String>,
    resume: &mut impl FnMut(&SessionId, &BlockId) -> Result<Resumed>,
) -> Result<Done> {
    let (home, block, newest) = pane;
    let Checks { live, exe } = checks;
    let session: SessionId = newest.session_id.parse()?;
    if live.contains(session.as_str()) {
        return Ok(skipped("a running Claude has the session open"));
    }
    if !newest.cwd.is_dir() {
        return Ok(skipped(format!(
            "{} no longer exists",
            newest.cwd.display()
        )));
    }
    if command_line(exe, &session).is_none() {
        return Ok(skipped(format!(
            "{} has a character a shell could read as syntax, so rawr cannot type its path",
            exe.display()
        )));
    }
    if shell_at(client, &home.id, &block.rex_id())?.is_none() {
        return Ok(skipped("the pane's own shell is not at its prompt"));
    }
    if resumed.contains(session.as_str()) {
        return Ok(skipped("resumed in another pane by this run"));
    }
    match resume(&session, block) {
        Ok(_) => {
            resumed.insert(session.to_string());
            Ok((Fate::Resumed, None))
        }
        // The pane's shell left its prompt after the check above.
        Err(error) if error.is::<PaneOnlyRefused>() => Ok(skipped(error.to_string())),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
