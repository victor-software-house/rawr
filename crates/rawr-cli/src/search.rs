//! `rawr search <words>…`: what the app's search box finds, with no window.
//!
//! It calls the catalog functions the daemon's search thread calls, in the
//! same order: the pane's own sessions first, then every match in the
//! prompts, titles and folders, then the sessions whose transcript has the
//! words.

use std::{collections::HashSet, path::Path, result::Result as StdResult};

use anyhow::Result;
use ctl_core::prelude::{Document, doc};
use rawr_core::{
    catalog::{self, Hit},
    index::{BlockId, PaneIndex},
    session::{self, Titles},
};
use serde::{Serialize, Serializer, ser::SerializeStruct};

use crate::present::title_text;

/// One session the search found, serialized in the CLI's JSON shape.
#[derive(Debug)]
pub(crate) struct Match(pub(crate) Hit);

#[cfg(test)]
impl Match {
    pub(crate) fn session(&self) -> &str {
        &self.0.agent.session_id
    }

    pub(crate) fn title(&self) -> &str {
        &self.0.agent.title
    }

    pub(crate) fn line(&self) -> Option<&str> {
        self.0.snippet.as_deref()
    }

    pub(crate) const fn prompts(&self) -> usize {
        self.0.prompts
    }
}

impl Serialize for Match {
    fn serialize<S: Serializer>(&self, serializer: S) -> StdResult<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Match", 5)?;
        state.serialize_field("session", &self.0.agent.session_id)?;
        state.serialize_field("title", &self.0.agent.title)?;
        state.serialize_field("folder", &self.0.agent.cwd)?;
        state.serialize_field("line", &self.0.snippet)?;
        state.serialize_field("prompts", &self.0.prompts)?;
        state.end()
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
    Ok(hits.into_iter().map(Match).collect())
}

/// The table of matches, which `rawr search` prints.
pub(crate) fn document(matches: &[Match]) -> Document {
    doc! {
        @if !matches.is_empty() {
            table {
                head { "Title", "Folder", ellipsis("Match"), "Session" }
                @for found in matches {
                    row {
                        title_text(&found.0.agent.title),
                        found.0.agent.cwd.as_str(),
                        found.0.snippet.as_deref().unwrap_or_default(),
                        found.0.agent.session_id.as_str(),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
