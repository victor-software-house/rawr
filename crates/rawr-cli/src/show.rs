//! `rawr show <session>`: what the app's session panel shows, with no window.
//!
//! The facts come from the code the daemon serves them with: a transcript read
//! from its newest line back until every line is read, with the task list
//! Claude Code keeps for the session winning over the one the calls give.

use std::{path::Path, result::Result as StdResult};

use anyhow::{Context, Result};
use ctl_core::prelude::{Document, Fields, Text, doc, text};
use rawr_core::{
    facts::{self, Facts, Reading},
    session::{self, SessionId},
};
use serde::{Serialize, Serializer, ser::SerializeStruct};

use crate::present::{path_text, url_text};

/// A file a session changed or read, with how often.
#[derive(Debug, Serialize)]
struct Touched<'a> {
    path: &'a str,
    count: usize,
}

/// What `rawr show` reports: session identity paired with its parsed transcript
/// [`Facts`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Panel {
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) folder: String,
    pub(crate) transcript: String,
    pub(crate) facts: Facts,
}

fn touched(files: &[(String, usize)]) -> Vec<Touched<'_>> {
    files
        .iter()
        .map(|(path, count)| Touched {
            path: path.as_str(),
            count: *count,
        })
        .collect()
}

impl Serialize for Panel {
    fn serialize<S: Serializer>(&self, serializer: S) -> StdResult<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Panel", 17)?;
        state.serialize_field("session", &self.session)?;
        state.serialize_field("title", &self.title)?;
        state.serialize_field("folder", &self.folder)?;
        state.serialize_field("model", &self.facts.model)?;
        state.serialize_field("branch", &self.facts.branch)?;
        state.serialize_field("prs", &self.facts.prs)?;
        state.serialize_field("started", &self.facts.started)?;
        state.serialize_field("last_activity", &self.facts.last)?;
        state.serialize_field("prompts", &self.facts.prompts)?;
        state.serialize_field("replies", &self.facts.replies)?;
        state.serialize_field("output_tokens", &self.facts.output_tokens)?;
        state.serialize_field("sub_agents", &self.facts.agents)?;
        state.serialize_field("tasks", &self.facts.tasks)?;
        state.serialize_field("last_prompt", &self.facts.last_prompt)?;
        state.serialize_field("files_changed", &touched(&self.facts.files))?;
        state.serialize_field("files_read", &touched(&self.facts.read))?;
        state.serialize_field("transcript", &self.transcript)?;
        state.end()
    }
}

/// The panel of `session`, found in the pane indexes under `state`, else
/// among the transcripts under `claude`.
///
/// # Errors
///
/// Fails when the session is not found, or its transcript cannot be read.
pub(crate) fn run(state: &Path, claude: &Path, session: &SessionId) -> Result<Panel> {
    let recorded = session::locate(state, claude, session)?;
    let facts = read(&recorded.transcript)?;
    Ok(Panel {
        session: session.to_string(),
        title: session::transcript_title(&recorded.transcript).map_or_else(
            || session::UNTITLED.to_owned(),
            |title| session::sanitize(&title),
        ),
        folder: recorded.cwd.display().to_string(),
        transcript: recorded.transcript.display().to_string(),
        facts,
    })
}

/// The facts of the transcript at `path`, every line of it read.
fn read(path: &Path) -> Result<Facts> {
    let unreadable = || format!("could not read the transcript {}", path.display());
    let mut reading = Reading::default();
    reading.catch_up(path).with_context(unreadable)?;
    while !reading.whole() {
        reading.step_back(path).with_context(unreadable)?;
    }
    let mut facts = reading.facts();
    if let Some(tasks) = facts::stored_tasks(path) {
        facts.tasks = tasks;
    }
    Ok(facts)
}

impl Panel {
    /// What `rawr show` prints, grouped as the app's session panel groups it:
    /// the overview, the tasks, the pull requests and the last prompt, then the
    /// files tab's two lists.
    pub(crate) fn document(&self) -> Document {
        // A file the session changed shows once, with the changes, as in the
        // panel's files tab.
        let read: Vec<(&str, usize)> = self
            .facts
            .read
            .iter()
            .filter(|(path, _)| !self.facts.files.iter().any(|(changed, _)| changed == path))
            .map(|(path, count)| (path.as_str(), *count))
            .collect();
        let changed: Vec<(&str, usize)> = self
            .facts
            .files
            .iter()
            .map(|(path, count)| (path.as_str(), *count))
            .collect();
        doc! {
            h { (self.title.as_str()) }
            fields {
                "Session" => self.session.as_str(),
                "Folder" => path_text(&self.folder),
                "Transcript" => path_text(&self.transcript),
            }
            p { (self.counts()) }
            @if let (Some(started), Some(last)) = (&self.facts.started, &self.facts.last) {
                p { muted { "started " #(started) " · last activity " #(last) } }
            }
            @if !self.facts.tasks.is_empty() {
                (self.task_list())
            }
            @if !self.facts.prs.is_empty() {
                section("Pull requests") {
                    (self.pr_fields())
                }
            }
            @if let Some(prompt) = &self.facts.last_prompt {
                section("Last prompt") {
                    p { (prompt.as_str()) }
                }
            }
            (files_section("Changed files", &changed))
            (files_section("Read files", &read))
        }
    }

    /// The panel's first line: the model, the branch and the counts.
    fn counts(&self) -> Text {
        text! {
            plain {
                @if let Some(model) = &self.facts.model {
                    (model.trim_prefix("claude-")) " · "
                }
                @if let Some(branch) = &self.facts.branch {
                    "on " (branch.as_str()) " · "
                }
                #(self.facts.prompts) " prompts · " #(self.facts.replies) " replies"
                @if self.facts.output_tokens > 0 {
                    " · " #(self.facts.output_tokens) " tokens out"
                }
                @if self.facts.agents > 0 {
                    " · " #(self.facts.agents) " sub-agents"
                }
            }
        }
    }

    /// The tasks, each with a mark for its status, under a count of the
    /// finished ones.
    fn task_list(&self) -> Document {
        let done = self
            .facts
            .tasks
            .iter()
            .filter(|task| task.status == "completed")
            .count();
        let tasks = self.facts.tasks.iter().fold(Fields::new(), |tasks, task| {
            let mark = text! {
                @match task.status.as_str() {
                    "completed" => { success("✔") }
                    "in_progress" => { warning("●") }
                    _ => { muted("○") }
                }
            };
            tasks.text_row(mark, task.subject.as_str())
        });
        doc! {
            section { plain { "Tasks  " #(done) " of " #(self.facts.tasks.len()) } } {
                (tasks)
            }
        }
    }

    /// The pull requests, each keyed by its `owner/repo#number` identifier.
    fn pr_fields(&self) -> Fields {
        self.facts.prs.iter().fold(Fields::new(), |prs, pr| {
            prs.text_row(
                text! { id { #(pr.repo) "#" #(pr.number) } },
                url_text(&pr.url),
            )
        })
    }
}

/// A titled section holding a table of changed or read files and their counts.
fn files_section(title: &str, files: &[(&str, usize)]) -> Document {
    doc! {
        @if !files.is_empty() {
            section { plain { (title) "  " #(files.len()) } } {
                table {
                    head { "File", numeric("Times") }
                    @for (path, count) in files.iter().copied() {
                        row { path_text(path), { #(count) } }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
