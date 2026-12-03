//! `rawr search <words>…`: what the app's search box finds, with no window.
//!
//! It calls the catalog functions the daemon's search thread calls, in the
//! same order: the pane's own sessions first, then every match in the
//! prompts, titles and folders, then the sessions whose transcript has the
//! words.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use ctl_core::prelude::*;
use rawr_core::catalog::{self, Hit};
use rawr_core::index::{BlockId, PaneIndex};
use rawr_core::session::{self, Titles};
use serde::Serialize;

/// One session the search found.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Match {
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) folder: String,
    /// The typed prompt, or the stretch of transcript, with the first word,
    /// cut around it; none when only the title, folder or ID matched.
    pub(crate) line: Option<String>,
    /// How many prompts the user typed in the session.
    pub(crate) prompts: usize,
}

impl From<Hit> for Match {
    fn from(hit: Hit) -> Self {
        Self {
            session: hit.agent.session_id,
            title: hit.agent.title,
            folder: hit.agent.cwd,
            line: hit.snippet,
            prompts: hit.prompts,
        }
    }
}

/// The sessions whose prompt, title, folder or ID has every word of
/// `words`, or whose transcript has them, newest first. With `pane`, the
/// sessions the pane's index lists come first, as the app ranks them for the
/// selected pane.
///
/// Words that are all blank find nothing, as in the app's search box.
///
/// # Errors
///
/// Fails when `history.jsonl` or the projects folder under `claude` exists
/// but cannot be read, or the pane's index under `state` cannot be read.
pub(crate) fn run(
    claude: &Path,
    state: &Path,
    words: &[String],
    pane: Option<&BlockId>,
) -> Result<Vec<Match>> {
    let terms = catalog::terms(&words.join(" "));
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let catalog = catalog::load(claude, &HashSet::new())?;
    let first = match pane {
        Some(block) => session::resumable(
            PaneIndex::load(state, block)?.entries(),
            &HashSet::new(),
            &mut Titles::default(),
        ),
        None => Vec::new(),
    };
    let mut hits = catalog::hits(&first, &catalog, &terms);
    let skip: HashSet<String> = hits
        .iter()
        .map(|hit| hit.agent.session_id.clone())
        .collect();
    hits.extend(catalog::deep(&catalog, &terms, &skip, || false));
    Ok(hits.into_iter().map(Match::from).collect())
}

/// The cells of a match. The placeholder for an untitled session is muted.
fn cells(found: &Match) -> [Text; 4] {
    let title = if found.title == session::UNTITLED {
        Text::new().muted(found.title.as_str())
    } else {
        Text::plain(found.title.as_str())
    };
    [
        title,
        Text::plain(found.folder.as_str()),
        Text::plain(found.line.as_deref().unwrap_or_default()),
        Text::plain(found.session.as_str()),
    ]
}

/// The table of matches, which `rawr search` prints.
pub(crate) fn table(matches: &[Match]) -> Table {
    matches.iter().fold(
        Table::new(["Title", "Folder", "Match", "Session"]).ellipsis_column(2),
        |table, found| table.row(cells(found)),
    )
}

#[cfg(test)]
mod tests;
