//! `rawr show <session>`: what the app's session panel shows, with no window.
//!
//! The facts come from the code the daemon serves them with: a transcript read
//! from its newest line back until every line is read, with the task list
//! Claude Code keeps for the session winning over the one the calls give.

use std::path::Path;

use anyhow::{Context, Result};
use ctl_core::prelude::*;
use serde::Serialize;

use crate::app::facts::{self, Facts, Pr, Reading, Task};
use crate::resume::{self, SessionId};
use crate::session;

/// A file a session changed or read, with how often.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Touched {
    pub(crate) path: String,
    pub(crate) count: usize,
}

/// What `rawr show` reports.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Panel {
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) folder: String,
    pub(crate) model: Option<String>,
    pub(crate) branch: Option<String>,
    /// The pull requests the session opened, in that order.
    pub(crate) prs: Vec<Pr>,
    /// The first and last timestamps, as the transcript writes them.
    pub(crate) started: Option<String>,
    pub(crate) last_activity: Option<String>,
    pub(crate) prompts: usize,
    pub(crate) replies: usize,
    pub(crate) output_tokens: u64,
    pub(crate) sub_agents: usize,
    pub(crate) tasks: Vec<Task>,
    pub(crate) last_prompt: Option<String>,
    /// The files it changed, the most recent last.
    pub(crate) files_changed: Vec<Touched>,
    /// The files it read, the most recent last. A file it also changed is
    /// here too, with its reads.
    pub(crate) files_read: Vec<Touched>,
    pub(crate) transcript: String,
}

fn touched(files: Vec<(String, usize)>) -> Vec<Touched> {
    files
        .into_iter()
        .map(|(path, count)| Touched { path, count })
        .collect()
}

/// The panel of `session`, found in the pane indexes under `state`, else
/// among the transcripts under `claude`.
///
/// # Errors
///
/// Fails when the session is not found, or its transcript cannot be read.
pub(crate) fn run(state: &Path, claude: &Path, session: &SessionId) -> Result<Panel> {
    let recorded = resume::locate(state, claude, session)?;
    let facts = read(&recorded.transcript)?;
    Ok(Panel {
        session: session.to_string(),
        title: session::transcript_title(&recorded.transcript).map_or_else(
            || session::UNTITLED.to_owned(),
            |title| session::sanitize(&title),
        ),
        folder: recorded.cwd.display().to_string(),
        model: facts.model,
        branch: facts.branch,
        prs: facts.prs,
        started: facts.started,
        last_activity: facts.last,
        prompts: facts.prompts,
        replies: facts.replies,
        output_tokens: facts.output_tokens,
        sub_agents: facts.agents,
        tasks: facts.tasks,
        last_prompt: facts.last_prompt,
        files_changed: touched(facts.files),
        files_read: touched(facts.read),
        transcript: recorded.transcript.display().to_string(),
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
        let mut document = Document::new()
            .heading(self.title.as_str())
            .fields(
                Fields::new()
                    .row("Session", Text::plain(self.session.as_str()))
                    .row("Folder", Text::plain(self.folder.as_str()))
                    .row("Transcript", Text::plain(self.transcript.as_str())),
            )
            .paragraph(self.counts());
        if let (Some(started), Some(last)) = (&self.started, &self.last_activity) {
            document = document
                .paragraph(Text::new().muted(format!("started {started} · last activity {last}")));
        }
        if !self.tasks.is_empty() {
            document = document.section(self.task_list());
        }
        if !self.prs.is_empty() {
            let prs = self.prs.iter().fold(Fields::new(), |prs, pr| {
                prs.text_row(
                    Text::new().id(format!("{}#{}", pr.repo, pr.number)),
                    Text::plain(pr.url.as_str()),
                )
            });
            document = document.section(Section::new("Pull requests", Document::new().fields(prs)));
        }
        if let Some(prompt) = &self.last_prompt {
            document = document.section(Section::new(
                "Last prompt",
                Document::new().paragraph(prompt.as_str()),
            ));
        }
        // A file the session changed shows once, with the changes, as in the
        // panel's files tab.
        let read: Vec<&Touched> = self
            .files_read
            .iter()
            .filter(|file| {
                !self
                    .files_changed
                    .iter()
                    .any(|changed| changed.path == file.path)
            })
            .collect();
        let changed: Vec<&Touched> = self.files_changed.iter().collect();
        for (title, files) in [("Changed files", changed), ("Read files", read)] {
            if !files.is_empty() {
                document = document.section(Section::new(
                    format!("{title}  {}", files.len()),
                    Document::new().table(files_table(&files)),
                ));
            }
        }
        document
    }

    /// The panel's first line: the model, the branch and the counts.
    fn counts(&self) -> Text {
        let mut parts = Vec::new();
        if let Some(model) = &self.model {
            parts.push(model.trim_start_matches("claude-").to_owned());
        }
        if let Some(branch) = &self.branch {
            parts.push(format!("on {branch}"));
        }
        parts.push(format!("{} prompts", self.prompts));
        parts.push(format!("{} replies", self.replies));
        if self.output_tokens > 0 {
            parts.push(format!("{} tokens out", self.output_tokens));
        }
        if self.sub_agents > 0 {
            parts.push(format!("{} sub-agents", self.sub_agents));
        }
        Text::plain(parts.join(" · "))
    }

    /// The tasks, each with a mark for its status, under a count of the
    /// finished ones.
    fn task_list(&self) -> Section {
        let done = self
            .tasks
            .iter()
            .filter(|task| task.status == "completed")
            .count();
        let tasks = self.tasks.iter().fold(Fields::new(), |tasks, task| {
            let mark = match task.status.as_str() {
                "completed" => Text::new().success("✔"),
                "in_progress" => Text::new().warning("●"),
                _ => Text::new().muted("○"),
            };
            tasks.text_row(mark, Text::plain(task.subject.as_str()))
        });
        Section::new(
            format!("Tasks  {done} of {}", self.tasks.len()),
            Document::new().fields(tasks),
        )
    }
}

/// The table of files, which `rawr show` prints for each list.
fn files_table(files: &[&Touched]) -> Table {
    files.iter().fold(
        Table::new(["File", "Times"]).numeric_column(1),
        |table, file| {
            table.row([
                Text::plain(file.path.as_str()),
                Text::plain(file.count.to_string()),
            ])
        },
    )
}

#[cfg(test)]
mod tests;
