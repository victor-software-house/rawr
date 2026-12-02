//! `rawr status --sessions`: every session the panes recorded, running or
//! stopped. A tool that prunes Claude Code's session files reads it to keep
//! them.

use std::path::Path;

use anyhow::Result;
use ctl_core::prelude::*;
use serde::Serialize;

use crate::{index, session};

/// One session a pane recorded.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Recorded {
    pub(crate) session: String,
    /// The pane that recorded the session, by Rex block ID.
    pub(crate) block: String,
    pub(crate) transcript: String,
}

/// Every session in every pane index under `state`: the panes by block ID,
/// and each pane's sessions newest first. It reads only the files, so the
/// Rex server need not run.
///
/// # Errors
///
/// Fails when `state` cannot be listed or an index file cannot be read.
pub(crate) fn recorded(state: &Path) -> Result<Vec<Recorded>> {
    let mut panes = index::panes(state)?;
    panes.sort_by_key(|(block, _)| block.as_str().to_owned());
    Ok(panes
        .iter()
        .flat_map(|(block, pane)| {
            pane.entries().iter().map(move |entry| Recorded {
                session: entry.session_id.clone(),
                block: block.rex_id(),
                transcript: entry.transcript.display().to_string(),
            })
        })
        .collect())
}

/// The table of sessions, which `rawr status --sessions` prints.
pub(crate) fn table(sessions: &[Recorded]) -> Table {
    sessions.iter().fold(
        Table::new(["Session", "Block", "Transcript"]),
        |table, session| {
            table.row([
                Text::plain(session.session.as_str()),
                Text::plain(session.block.as_str()),
                session::path_text(&session.transcript),
            ])
        },
    )
}

#[cfg(test)]
mod tests;
