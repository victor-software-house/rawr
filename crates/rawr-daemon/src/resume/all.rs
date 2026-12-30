//! `rawr resume --all`: resumes the newest session of every pane that has
//! one, each in its own pane, and opens no tab.

use std::{collections::HashSet, hash::BuildHasher, path::Path};

use anyhow::Result;
use rawr_core::{
    index::{BlockId, Entry, PaneIndex},
    session::SessionId,
};
use rawr_rex::{Client, session_is_gone};
use serde::Serialize;

use crate::resume::{PaneOnlyRefused, Resumed};

/// What became of one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// The resume went into the pane.
    Resumed,
    /// Nothing was typed: the pane could not take the resume.
    Skipped,
    /// The resume failed.
    Failed,
}

impl Fate {
    /// The word `rawr resume --all` shows.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Resumed => "Resumed",
            Self::Skipped => "Skipped",
            Self::Failed => "Failed",
        }
    }
}

/// One pane, as `rawr resume --all` reports it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The pane's newest session, by ID; none when the pane's index could not
    /// be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The pane, by Rex block ID.
    pub block: String,
    /// Outcome of attempting to resume this pane.
    pub outcome: Fate,
    /// Why the pane was skipped or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Row {
    /// Whether the resume of this pane failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.outcome == Fate::Failed
    }
}

/// Resumes the newest session of each terminal block of the Rex server whose
/// pane index under `state` lists one, in the server's order, through
/// `resume`, which types into the block or asks the rawr window that runs
/// there to replace itself.
///
/// # Errors
///
/// Fails when the Rex server refuses a listing. A pane index that cannot be
/// read is a failed row, not an error.
pub fn run<S: BuildHasher>(
    client: &mut Client,
    state: &Path,
    live: &HashSet<String, S>,
    mut resume: impl FnMut(&SessionId, &BlockId) -> Result<Resumed>,
) -> Result<Vec<Row>> {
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
            let (outcome, reason) = match attempt((&block, newest), live, &mut resumed, &mut resume)
            {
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

/// What became of one pane, and why when it was not a plain resume.
type Done = (Fate, Option<String>);

fn skipped(reason: impl Into<String>) -> Done {
    (Fate::Skipped, Some(reason.into()))
}

/// Resumes `newest` in `block`, or says why it did not.
/// A session it resumes joins `resumed`, so a session that is newest in two
/// panes resumes once.
fn attempt<S: BuildHasher>(
    pane: (&BlockId, &Entry),
    live: &HashSet<String, S>,
    resumed: &mut HashSet<String>,
    resume: &mut impl FnMut(&SessionId, &BlockId) -> Result<Resumed>,
) -> Result<Done> {
    let (block, newest) = pane;
    let session: SessionId = newest.session_id.parse()?;
    let skip_reason = live
        .contains(session.as_str())
        .then(|| "a running Claude has the session open".to_owned())
        .or_else(|| {
            (!newest.cwd.is_dir()).then(|| format!("{} no longer exists", newest.cwd.display()))
        })
        .or_else(|| {
            resumed
                .contains(session.as_str())
                .then(|| "resumed in another pane by this run".to_owned())
        });
    skip_reason.map_or_else(
        || match resume(&session, block) {
            Ok(_) => {
                resumed.insert(session.to_string());
                Ok((Fate::Resumed, None))
            }
            Err(error) if error.is::<PaneOnlyRefused>() => Ok(skipped(error.to_string())),
            Err(error) => Err(error),
        },
        |reason| Ok(skipped(reason)),
    )
}

#[cfg(test)]
mod tests;
