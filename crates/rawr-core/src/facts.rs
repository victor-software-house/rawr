//! What a session's transcript says about it beyond its title: the model,
//! the branch, the pull requests it opened, how long it ran, how many turns
//! and tokens it took, and the last thing the user asked.
//!
//! The daemon reads a transcript from its newest line back, a part at a
//! time, so the newest facts show at once and the older lines fill in the
//! counts behind them. It keeps each reading by path, so moving the
//! selection back goes on where the reading stopped.

mod paging;
mod records;
mod stretch;
mod tools;

use std::borrow::Cow;
use std::path::Path;
use std::{fs, mem};

#[cfg(test)]
use paging::{AHEAD, LINE_MOST};
pub use paging::{around, page};
#[cfg(test)]
use records::{RESULT_CHARS, TEXT_CHARS, clean, results, said_as};
use serde::Deserialize;
pub use stretch::stored_tasks;
use stretch::{Stretch, last_line_end, read_at, read_forward, read_lines, tasks};

/// How many prompts and tool calls the facts keep.
pub const KEEP: usize = 300;

/// How much of a transcript one step back reads: a few milliseconds of
/// parsing, so a newer request waits no longer than that.
const PART: u64 = 1 << 18;

/// Parsed facts and recent entries extracted from a Claude Code transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Facts {
    /// Model identifier reported by the transcript, if known.
    pub model: Option<String>,
    /// Git branch reported by the transcript, if known.
    pub branch: Option<String>,
    /// The pull requests the session opened, in that order.
    pub prs: Vec<Pr>,
    /// Earliest timestamp recorded in the transcript.
    pub started: Option<String>,
    /// Latest timestamp recorded in the transcript.
    pub last: Option<String>,
    /// Count of typed user prompts.
    pub prompts: usize,
    /// Count of assistant replies.
    pub replies: usize,
    /// Total output tokens across assistant turns.
    pub output_tokens: u64,
    /// The last prompt the user typed, on one line.
    pub last_prompt: Option<String>,
    /// How many sub-agents the session started.
    pub agents: usize,
    /// The session's task list as it stands, from its task and to-do calls.
    pub tasks: Vec<Task>,
    /// The files it changed, through its edit tools or a shell command
    /// that plainly writes them, the most recent last, with how often.
    pub files: Vec<(String, usize)>,
    /// The files it read, the most recent last, with how often.
    #[serde(default)]
    pub read: Vec<(String, usize)>,
    /// The conversation, oldest first, the last [`KEEP`] of it: what the
    /// user typed, what the session was sent, and Claude's replies.
    pub log: Vec<Said>,
    /// The tools Claude called, oldest first, the last [`KEEP`] of them.
    pub activity: Vec<Said>,
    /// How many entries the conversation has in the lines read so far, past
    /// the [`KEEP`] it keeps.
    pub log_total: usize,
    /// How many tool calls the lines read so far hold.
    pub activity_total: usize,
    /// Whether every line of the transcript is read. The daemon reads from
    /// the newest line back, so until then the counts, the start and the
    /// task list cover only the newest part.
    #[serde(default)]
    pub whole: bool,
}

/// One of the two lists of entries a transcript gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    /// The conversation: what the user typed and Claude's replies.
    Log,
    /// The tools Claude called.
    Activity,
}

impl List {
    /// Both lists, in the order a window keeps them.
    pub const BOTH: [Self; 2] = [Self::Log, Self::Activity];

    /// This list's place in an array of both.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Log => 0,
            Self::Activity => 1,
        }
    }
}

impl Facts {
    /// The entries of `list` the facts keep, to change.
    #[must_use]
    pub const fn entries_mut(&mut self, list: List) -> &mut Vec<Said> {
        match list {
            List::Log => &mut self.log,
            List::Activity => &mut self.activity,
        }
    }

    /// The entries of `list` the facts keep.
    #[must_use]
    pub fn entries(&self, list: List) -> &[Said] {
        match list {
            List::Log => &self.log,
            List::Activity => &self.activity,
        }
    }

    /// How many entries `list` has in the lines read so far.
    #[must_use]
    pub const fn total(&self, list: List) -> usize {
        match list {
            List::Log => self.log_total,
            List::Activity => self.activity_total,
        }
    }

    /// How many files the session changed or read.
    #[must_use]
    pub fn touched(&self) -> usize {
        self.files.len()
            + self
                .read
                .iter()
                .filter(|(path, _)| !self.files.iter().any(|(file, _)| file == path))
                .count()
    }

    /// Whether `list` may have entries older than the ones kept: the lines
    /// are not all read, or they gave more than were kept.
    #[must_use]
    pub fn older(&self, list: List) -> bool {
        !self.whole || self.total(list) > self.entries(list).len()
    }
}

/// One task of a session's list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Task {
    /// Task identifier.
    pub id: String,
    /// Short task subject.
    pub subject: String,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// An entry of the conversation with when it was written: something the
/// user typed or the session was sent, or a tool call. `text` is what
/// Claude Code shows after the entry's mark, on one line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Said {
    /// Where the entry sits in its transcript; the same entry has the same id
    /// however its line is read.
    pub id: EntryId,
    /// RFC 3339 timestamp when the entry was recorded, if present.
    pub at: Option<String>,
    /// Single-line summary shown beside the entry mark.
    pub text: String,
    /// Kind of transcript entry, determining its visual mark.
    #[serde(rename = "kind", default)]
    pub role: EntryRole,
    /// The longer text the entry opens to, when it has one: a message's
    /// body, a sub-agent's prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<String>,
    /// A tool call's ID, which its result names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// What a tool call gave back, once its result is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Outcome>,
}

/// Where an entry sits in its transcript: the byte offset of its line, and its
/// place among the entries that line gives. It is unique within one
/// transcript, so a view keeps its place by it as the entries around it change.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, Deserialize,
)]
pub struct EntryId {
    /// Byte offset of the JSONL line in the transcript file.
    pub line: u64,
    /// Zero-based index of the entry within that line.
    pub index: u16,
}

/// What a tool call gave back: its text, cut to `RESULT_CHARS`, and
/// whether the tool reported an error.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Outcome {
    /// Truncated tool output text.
    pub text: String,
    /// Whether the tool marked the result as an error.
    #[serde(default)]
    pub error: bool,
}

/// What an entry is, which sets the mark Claude Code draws before it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
// ast-grep-ignore: serde-buffered-input (daemon JSONL wire protocol)
pub enum EntryRole {
    /// A prompt: `❯ text`.
    #[default]
    Prompt,
    /// A slash command as typed: `❯ /name args`, or `❯ Skill(name)`.
    Command,
    /// A shell command the user ran with `!`.
    Shell,
    /// A note for memory, typed after `#`.
    Memory,
    /// A background task's end: `⏺ summary`, coloured by its status.
    Ended {
        /// Task completion status string.
        status: String,
    },
    /// A message from a teammate or another session: `Message from @name`.
    Message {
        /// Sender name.
        from: String,
    },
    /// A teammate gone idle: `⏺ @name finished`, coloured by how.
    Idle {
        /// Teammate name.
        from: String,
        /// Idle reason string.
        how: String,
    },
    /// A message relayed from a channel: `← source: text`.
    Relayed {
        /// Channel source label.
        from: String,
    },
    /// The user stopped Claude mid-turn.
    Interrupted,
    /// What Claude wrote back: `⏺ text`.
    Reply,
    /// A tool call: `Name(text)`, the name as Claude Code shows it.
    Tool {
        /// Tool name.
        name: String,
    },
}

impl EntryRole {
    /// Whether the user typed the entry, so it counts as a prompt.
    #[must_use]
    pub fn typed(&self) -> bool {
        matches!(
            self,
            Self::Prompt | Self::Command | Self::Shell | Self::Memory
        )
    }
}

impl Said {
    /// What a filter matches the entry on.
    #[must_use]
    pub fn searched(&self) -> Cow<'_, str> {
        match &self.role {
            EntryRole::Tool { name }
            | EntryRole::Message { from: name }
            | EntryRole::Idle { from: name, how: _ }
            | EntryRole::Relayed { from: name } => Cow::Owned(format!("{name} {}", self.text)),
            EntryRole::Prompt
            | EntryRole::Command
            | EntryRole::Shell
            | EntryRole::Memory
            | EntryRole::Ended { status: _ }
            | EntryRole::Interrupted
            | EntryRole::Reply => Cow::Borrowed(&self.text),
        }
    }
}

/// A pull request a session opened.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Pr {
    /// `owner/repo`.
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// Pull request URL.
    pub url: String,
}

/// Which way a page reads from the entry it starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// The entries just before it.
    Older,
    /// The entries just after it.
    Newer,
}

/// Some entries of one list, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Returned entries, oldest first.
    pub entries: Vec<Said>,
    /// Whether the transcript has more entries of the list beyond the page, in
    /// the way it was read. It is `false` for an older page only once the first
    /// line is read.
    pub more: bool,
}

/// Some entries of one list around a place in the transcript, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Around {
    /// Returned entries, oldest first.
    pub entries: Vec<Said>,
    /// Whether the transcript has entries of the list before the first one.
    pub older: bool,
    /// Whether the transcript has entries of the list after the last one.
    pub newer: bool,
    /// The entry nearest the place: the first at or after its line.
    pub place: Option<EntryId>,
}

/// A transcript being read from its newest line back to its first, and
/// forward as it grows. Every step leaves facts to show: the newest lines
/// come first, and the older ones fill in the counts behind them.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    /// The file's length when it was last looked at.
    len: u64,
    /// Where the unread older part ends: every whole line from here on is
    /// read.
    back: u64,
    /// The offset after the last whole line read.
    end: u64,
    /// Whether the reading has found its first end.
    started: bool,
    stretch: Stretch,
}

impl Reading {
    pub(super) const fn from_stretch(len: u64, boundary: u64, stretch: Stretch) -> Self {
        Self {
            len,
            back: boundary,
            end: boundary,
            started: true,
            stretch,
        }
    }

    pub(super) const fn back(&self) -> u64 {
        self.back
    }

    pub(super) const fn stretch_mut(&mut self) -> &mut Stretch {
        &mut self.stretch
    }

    /// Catches up with lines written since the last look. Returns `None`
    /// when the file cannot be read, and whether anything changed.
    pub fn catch_up(&mut self, path: &Path) -> Option<bool> {
        let len = fs::metadata(path).ok()?.len();
        // A transcript only grows at its end; one that shrank was written
        // again, and is read again.
        if len < self.len {
            *self = Self::default();
        }
        if self.started && len == self.len {
            return Some(false);
        }
        let mut file = fs::File::open(path).ok()?;
        if self.started {
            let (newer, end) = read_forward(&mut file, self.end)?;
            self.stretch.then(newer);
            self.end = end;
        } else {
            self.end = last_line_end(&mut file, len)?;
            self.back = self.end;
            self.started = true;
        }
        self.len = len;
        Some(true)
    }

    /// Reads the part of the transcript just before what is read. Returns
    /// `None` when the file cannot be read.
    pub fn step_back(&mut self, path: &Path) -> Option<()> {
        let mut file = fs::File::open(path).ok()?;
        let mut size = PART;
        loop {
            let from = self.back.saturating_sub(size);
            let bytes = read_at(&mut file, from, self.back)?;
            // The part's first bytes end a line that starts before it; a
            // line longer than the part takes a larger one.
            let start = if from == 0 {
                0
            } else if let Some(at) = bytes
                .get(..bytes.len().saturating_sub(1))
                .and_then(|head| head.iter().position(|byte| *byte == b'\n'))
            {
                at + 1
            } else {
                size = size.saturating_mul(2);
                continue;
            };
            let mut older = read_lines(
                bytes.get(start..).unwrap_or_default(),
                from + u64::try_from(start).ok()?,
            );
            older.then(mem::take(&mut self.stretch));
            self.stretch = older;
            self.back = from + u64::try_from(start).ok()?;
            return Some(());
        }
    }

    /// Whether any line is read.
    #[must_use]
    pub fn begun(&self) -> bool {
        self.back < self.end
    }

    /// Whether every line is read.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.started && self.back == 0
    }

    /// The facts the lines read so far give.
    #[must_use]
    pub fn facts(&self) -> Facts {
        let mut facts = self.stretch.facts.clone();
        facts.tasks = tasks(&self.stretch.ops);
        facts.whole = self.whole();
        facts
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod entries;
