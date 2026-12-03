//! What a session's transcript says about it beyond its title: the model,
//! the branch, the pull requests it opened, how long it ran, how many turns
//! and tokens it took, and the last thing the user asked.
//!
//! The daemon reads a transcript from its newest line back, a part at a
//! time, so the newest facts show at once and the older lines fill in the
//! counts behind them. It keeps each reading by path, so moving the
//! selection back goes on where the reading stopped.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::{env, fs, mem};

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::session;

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

/// How many prompts and tool calls the facts keep.
pub const KEEP: usize = 300;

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

/// The ids of the entries one transcript line gives, in order.
struct Place {
    line: u64,
    next: u16,
}

impl Place {
    fn take(&mut self) -> EntryId {
        let id = EntryId {
            line: self.line,
            index: self.next,
        };
        self.next = self.next.saturating_add(1);
        id
    }
}

/// What a tool call gave back: its text, cut to [`RESULT_CHARS`], and
/// whether the tool reported an error.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Outcome {
    /// Truncated tool output text.
    pub text: String,
    /// Whether the tool marked the result as an error.
    #[serde(default)]
    pub error: bool,
}

/// How many characters of a tool's result the facts keep.
const RESULT_CHARS: usize = 2000;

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

/// The fields of a transcript line the facts use; every other is skipped
/// without being built, and a message's content stays unparsed until the
/// line's kind needs it.
#[derive(Debug, Deserialize)]
struct Record<'line> {
    #[serde(rename = "type", borrow, default)]
    tag: Cow<'line, str>,
    #[serde(borrow, default)]
    timestamp: Option<Cow<'line, str>>,
    #[serde(rename = "gitBranch", borrow, default)]
    git_branch: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    cwd: Option<Cow<'line, str>>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    sidechain: bool,
    #[serde(rename = "isCompactSummary", default)]
    summary: bool,
    #[serde(borrow, default)]
    message: Option<Message<'line>>,
    #[serde(rename = "prRepository", default)]
    pr_repository: Option<String>,
    #[serde(rename = "prNumber", default)]
    pr_number: Option<u64>,
    #[serde(rename = "prUrl", default)]
    pr_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Message<'line> {
    #[serde(borrow, default)]
    model: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    content: Option<&'line RawValue>,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
struct Usage {
    #[serde(default)]
    output_tokens: u64,
}

/// One part of a message's content, as far as the facts look.
#[derive(Debug, Deserialize)]
struct Part<'line> {
    #[serde(rename = "type", borrow, default)]
    tag: Cow<'line, str>,
    #[serde(borrow, default)]
    text: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    name: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    input: Option<&'line RawValue>,
    /// A tool call's ID, which its result names.
    #[serde(borrow, default)]
    id: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    tool_use_id: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    content: Option<&'line RawValue>,
    #[serde(default)]
    is_error: bool,
}

/// The fields of a tool call's input that the facts read; every tool
/// fills a few of them.
#[derive(Debug, Default, Deserialize)]
struct Input<'line> {
    #[serde(borrow, default)]
    subject: Option<Cow<'line, str>>,
    #[serde(rename = "taskId", default)]
    task_id: Option<serde_json::Value>,
    #[serde(borrow, default)]
    status: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    file_path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    command: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    description: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pattern: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    skill: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    todos: Option<Vec<Todo<'line>>>,
    #[serde(borrow, default)]
    old_string: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    notebook_path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pages: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    url: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    query: Option<Cow<'line, str>>,
    #[serde(rename = "subagent_type", borrow, default)]
    subagent: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    to: Option<Cow<'line, str>>,
    #[serde(default)]
    message: Option<serde_json::Value>,
    #[serde(borrow, default)]
    prompt: Option<Cow<'line, str>>,
}

#[derive(Debug, Deserialize)]
struct Todo<'line> {
    #[serde(borrow, default)]
    content: Cow<'line, str>,
    #[serde(borrow, default)]
    status: Cow<'line, str>,
}

/// How much of a transcript one step back reads: a few milliseconds of
/// parsing, so a newer request waits no longer than that.
const PART: u64 = 1 << 18;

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

/// How far past a page's last line the daemon reads for the results of the
/// page's calls.
const AHEAD: u64 = 256 << 10;

/// How many bytes a page reads before it stops, once it holds an entry: a list
/// whose entries lie far apart gives a short page and `more`, and the next page
/// goes on from it. A page with no entry reads on until it finds one.
const PAGE_BYTES: u64 = 4 << 20;

/// The longest line read for the results of a page's calls.
const LINE_MOST: u64 = 4 << 20;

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

/// Up to `count` (at most [`KEEP`]) entries of `list` just before or after the
/// entry `at`, read from the transcript at `path` and kept nowhere. The ids are
/// those the whole transcript's reading gives the same lines. A tool call's
/// result written after the page shows, when it is within [`AHEAD`] of it.
///
/// # Errors
///
/// Returns an I/O error when the transcript cannot be opened or read.
pub fn page(path: &Path, way: Way, list: List, at: EntryId, count: usize) -> io::Result<Page> {
    let count = count.clamp(1, KEEP);
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    match way {
        Way::Older => older(&mut file, path, len, list, at, count),
        Way::Newer => newer(&mut file, len, list, at, count),
    }
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a line could not be read"))
}

/// The entries of `list` in `stretch`.
fn list_of(stretch: &mut Stretch, list: List) -> &mut Vec<Said> {
    match list {
        List::Log => &mut stretch.facts.log,
        List::Activity => &mut stretch.facts.activity,
    }
}

fn older(
    file: &mut fs::File,
    path: &Path,
    len: u64,
    list: List,
    before: EntryId,
    count: usize,
) -> Option<Page> {
    // The line `before` is in gives the entries before it on that line too. At
    // the end of the transcript, where no line starts whole, it gives none.
    let mut here = read_lines(&line_at(file, before.line).unwrap_or_default(), before.line);
    here.facts.log.retain(|said| said.id < before);
    here.facts.activity.retain(|said| said.id < before);
    here.facts.log_total = here.facts.log.len();
    here.facts.activity_total = here.facts.activity.len();
    let mut reading = Reading {
        len,
        back: before.line,
        end: before.line,
        started: true,
        stretch: here,
    };
    loop {
        let found = list_of(&mut reading.stretch, list).len();
        let read = before.line - reading.back;
        if reading.back == 0 || found >= count || (found > 0 && read >= PAGE_BYTES) {
            break;
        }
        reading.step_back(path)?;
    }
    let total = reading.stretch.facts.total(list);
    let mut entries = mem::take(list_of(&mut reading.stretch, list));
    entries.drain(..entries.len().saturating_sub(count));
    if list == List::Activity {
        reading.stretch.facts.activity = entries;
        results_after(file, before.line, len, &mut reading.stretch)?;
        entries = mem::take(&mut reading.stretch.facts.activity);
    }
    Some(Page {
        entries,
        more: reading.back > 0 || total > count,
    })
}

fn newer(file: &mut fs::File, len: u64, list: List, after: EntryId, count: usize) -> Option<Page> {
    newer_from(file, len, list, after.line, |id| id > after, count).map(|(page, _)| page)
}

/// The first `count` entries of `list` that `keep` takes, read from the line
/// that starts at byte `start`, with the offset after the last line read.
fn newer_from(
    file: &mut fs::File,
    len: u64,
    list: List,
    start: u64,
    keep: impl Fn(EntryId) -> bool,
    count: usize,
) -> Option<(Page, u64)> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 18, &mut *file);
    let mut line = Vec::new();
    let mut stretch = Stretch::default();
    let mut at = start;
    // Where the lines read so far end, and how many entries of the list are
    // kept.
    let mut end = at;
    let mut found = 0;
    while found < count && (found == 0 || end - start < PAGE_BYTES) {
        line.clear();
        let read = lines.read_until(b'\n', &mut line).ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(&line) {
            add(&mut stretch, record, at);
        }
        at += u64::try_from(read).ok()?;
        end = at;
        list_of(&mut stretch, list).retain(|said| keep(said.id));
        found = list_of(&mut stretch, list).len();
    }
    drop(lines);
    let entries = list_of(&mut stretch, list);
    let more = found > count || end < len;
    entries.truncate(count);
    if list == List::Activity {
        results_after(file, end, len, &mut stretch)?;
    }
    let page = Page {
        entries: mem::take(list_of(&mut stretch, list)),
        more,
    };
    Some((page, end))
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

/// Up to `count` (at most [`KEEP`]) entries of `list` nearest the byte `at` of
/// the transcript at `path`, half of them before it and half after, or all of
/// them on one side when the other ends in the transcript's first or last
/// line. The entries are read as a page reads them,
/// so the ids, the results across the edge and the cap on the bytes read are
/// the same.
///
/// # Errors
///
/// Returns an I/O error when the transcript cannot be opened or read.
pub fn around(path: &Path, list: List, at: u64, count: usize) -> io::Result<Around> {
    let count = count.clamp(1, KEEP);
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "a line could not be read");
    let start = complete_line_start(&mut file, at.min(len), len).ok_or_else(invalid)?;
    // No line is whole yet.
    if start == 0 && line_at(&mut file, start).is_none() {
        return Ok(Around {
            entries: Vec::new(),
            older: false,
            newer: false,
            place: None,
        });
    }
    let before = EntryId {
        line: start,
        index: 0,
    };
    let mut older_page =
        older(&mut file, path, len, list, before, count / 2).ok_or_else(invalid)?;
    let (newer_page, newer_end) = newer_from(
        &mut file,
        len,
        list,
        start,
        |_| true,
        count - older_page.entries.len(),
    )
    .ok_or_else(invalid)?;
    // The newer side read every whole line first, and the older read stopped
    // on its count and not on the cap on the bytes it reads: the older side
    // takes the rest.
    let whole = last_line_end(&mut file, len).ok_or_else(invalid)?;
    if older_page.more
        && older_page.entries.len() == count / 2
        && newer_end >= whole
        && older_page.entries.len() + newer_page.entries.len() < count
    {
        older_page = older(
            &mut file,
            path,
            len,
            list,
            before,
            count - newer_page.entries.len(),
        )
        .ok_or_else(invalid)?;
    }
    let place = newer_page
        .entries
        .first()
        .or_else(|| older_page.entries.last())
        .map(|said| said.id);
    let (older, newer) = (older_page.more, newer_page.more);
    let mut entries = older_page.entries;
    entries.extend(newer_page.entries);
    Ok(Around {
        entries,
        older,
        newer,
        place,
    })
}

/// The start of the line that holds byte `byte` of the `len` the transcript
/// has, or of the one before it when that line has no line break yet, since a
/// line is read only once it is whole. Byte 0 when no line is whole.
fn complete_line_start(file: &mut fs::File, byte: u64, len: u64) -> Option<u64> {
    let byte = byte.min(len.saturating_sub(1));
    let start = match line_start(file, byte).ok()? {
        Some(start) => start,
        // The line is longer than the most read back, so its start is not
        // found: the line after it is the one nearest.
        None => next_line_start(file, byte).ok()?,
    };
    if line_at(file, start).is_some() {
        return Some(start);
    }
    // The line is the last and not yet whole: the one before it, if any. When
    // that is longer than the most read back too, the entries before it are
    // the nearest, so the place is where the last whole line ends.
    match start.checked_sub(1) {
        Some(before) => line_start(file, before)
            .ok()?
            .or_else(|| last_line_end(file, len)),
        None => Some(0),
    }
}

/// The start of the line that holds byte `byte`: after the last line break
/// before it, read back no further than [`LINE_MOST`]. `None` when there is
/// none within that.
fn line_start(file: &mut fs::File, byte: u64) -> io::Result<Option<u64>> {
    let from = byte.saturating_sub(LINE_MOST);
    file.seek(SeekFrom::Start(from))?;
    let mut head = Vec::new();
    file.by_ref().take(byte - from).read_to_end(&mut head)?;
    Ok(match head.iter().rposition(|byte| *byte == b'\n') {
        Some(at) => u64::try_from(at).ok().map(|at| from + at + 1),
        None if from == 0 => Some(0),
        None => None,
    })
}

/// The start of the line after the one that holds byte `byte`: after the first
/// line break from it on, or the transcript's end when there is none. It reads
/// on without keeping what it reads.
fn next_line_start(file: &mut fs::File, byte: u64) -> io::Result<u64> {
    file.seek(SeekFrom::Start(byte))?;
    let mut lines = BufReader::with_capacity(1 << 18, file);
    let mut at = byte;
    loop {
        let chunk = lines.fill_buf()?;
        let read = chunk.len();
        if let Some(found) = chunk.iter().position(|byte| *byte == b'\n') {
            return Ok(at + u64::try_from(found).unwrap_or(0) + 1);
        }
        if read == 0 {
            return Ok(at);
        }
        lines.consume(read);
        at += u64::try_from(read).unwrap_or(0);
    }
}

/// The bytes of the line that starts at `at`, with its line break.
fn line_at(file: &mut fs::File, at: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line).ok()?;
    (line.last() == Some(&b'\n')).then_some(line)
}

/// Gives the calls of `stretch`'s activity the results written from byte `from`
/// on, up to [`AHEAD`] of it and up to `len`, until every call has one.
fn results_after(file: &mut fs::File, from: u64, len: u64, stretch: &mut Stretch) -> Option<()> {
    let stop = len.min(from.saturating_add(AHEAD));
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 18, file);
    let mut line = Vec::new();
    let mut at = from;
    while at < stop
        && stretch
            .facts
            .activity
            .iter()
            .any(|said| said.result.is_none())
    {
        line.clear();
        // A line longer than the most is not read whole.
        let read = lines
            .by_ref()
            .take(LINE_MOST)
            .read_until(b'\n', &mut line)
            .ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        at += u64::try_from(read).ok()?;
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(&line)
            && record.tag == "user"
            && !record.is_meta
            && !record.summary
            && !record.sidechain
            && let Some(content) = record.message.and_then(|message| message.content)
        {
            results(stretch, content);
        }
    }
    Some(())
}

/// The task list Claude Code keeps for the session whose transcript is
/// at `transcript`, one file per task under `~/.claude/tasks`: in the
/// folder of the session's team, `session-` and the first 8 characters
/// of its ID, else in the folder named by the ID, following the note a
/// cleared session leaves of the list it moved to. `None` when the
/// session keeps no list there, and its transcript's calls tell instead.
#[must_use]
pub fn stored_tasks(transcript: &Path) -> Option<Vec<Task>> {
    let id = transcript.file_stem()?.to_str()?;
    let root = session::claude_dir().ok()?.join("tasks");
    let mut folders = vec![
        root.join(format!("session-{}", id.get(..8)?)),
        root.join(id),
    ];
    // A cleared session's folder names the list it followed after.
    if let Some(note) = folders
        .iter()
        .find_map(|folder| fs::read_to_string(folder.join(".session-list")).ok())
    {
        let note: String = note.trim().chars().take(64).collect();
        let name: String = note
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if !name.is_empty() {
            folders.insert(0, root.join(name));
        }
    }
    let folder = folders.into_iter().find(|folder| folder.is_dir())?;
    let mut tasks: Vec<Task> = fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|entry| serde_json::from_slice::<Task>(&fs::read(entry.path()).ok()?).ok())
        .collect();
    tasks.sort_by_key(|task| (task.id.parse::<u64>().unwrap_or(u64::MAX), task.id.clone()));
    Some(tasks)
}

/// What a run of consecutive lines gives. The task calls stay as they
/// came: an update may name a task an older run created.
#[derive(Debug, Clone, Default)]
struct Stretch {
    facts: Facts,
    ops: Vec<TaskOp>,
    /// Results whose calls are in an older stretch, by call ID.
    results: Vec<(String, Outcome)>,
}

#[derive(Debug, Clone)]
enum TaskOp {
    Create(String),
    Update {
        id: String,
        status: Option<String>,
        subject: Option<String>,
    },
    /// The older to-do tool sends the whole list each time.
    List(Vec<Task>),
}

impl Stretch {
    /// Adds the run of lines that follows this one.
    fn then(&mut self, later: Self) {
        let (facts, newer) = (&mut self.facts, later.facts);
        facts.model = newer.model.or(facts.model.take());
        facts.branch = newer.branch.or(facts.branch.take());
        for pr in newer.prs {
            if !facts.prs.contains(&pr) {
                facts.prs.push(pr);
            }
        }
        facts.started = facts.started.take().or(newer.started);
        facts.last = newer.last.or(facts.last.take());
        facts.prompts += newer.prompts;
        facts.replies += newer.replies;
        facts.output_tokens += newer.output_tokens;
        facts.last_prompt = newer.last_prompt.or(facts.last_prompt.take());
        facts.agents += newer.agents;
        for (path, count) in newer.files {
            touch(&mut facts.files, &path, count);
        }
        for (path, count) in newer.read {
            touch(&mut facts.read, &path, count);
        }
        facts.log_total += newer.log_total;
        facts.activity_total += newer.activity_total;
        facts.log.extend(newer.log);
        trim(&mut facts.log);
        // Results that reached this stretch's calls from the newer one.
        for (call, outcome) in later.results {
            match facts
                .activity
                .iter_mut()
                .rev()
                .find(|said| said.call.as_deref() == Some(call.as_str()))
            {
                Some(said) => said.result = Some(outcome),
                None => self.results.push((call, outcome)),
            }
        }
        facts.activity.extend(newer.activity);
        trim(&mut facts.activity);
        self.ops.extend(later.ops);
    }
}

/// How many files the facts keep in each of their lists: more than the
/// entries, since a session's scratch files would push its own out.
const FILES: usize = 1000;

/// Counts `count` more uses of `path` in `list`, which moves it to the
/// end, as the most recent, keeping the last [`FILES`].
fn touch(list: &mut Vec<(String, usize)>, path: &str, count: usize) {
    let before = list
        .iter()
        .position(|(file, _)| file == path)
        .map_or(0, |index| list.remove(index).1);
    list.push((path.to_owned(), before + count));
    if list.len() > FILES {
        list.drain(..list.len() - FILES);
    }
}

/// Keeps the last [`KEEP`] of `list`.
fn trim<T>(list: &mut Vec<T>) {
    if list.len() > KEEP {
        list.drain(..list.len() - KEEP);
    }
}

/// The task list the task calls leave, oldest call first.
fn tasks(ops: &[TaskOp]) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    for op in ops {
        match op {
            TaskOp::Create(subject) => {
                let id = tasks
                    .iter()
                    .filter_map(|task| task.id.parse::<u64>().ok())
                    .max()
                    .map_or(1, |most| most + 1)
                    .to_string();
                tasks.push(Task {
                    id,
                    subject: subject.clone(),
                    status: "pending".to_owned(),
                });
            }
            TaskOp::Update {
                id,
                status,
                subject,
            } => {
                if status.as_deref() == Some("deleted") {
                    tasks.retain(|task| task.id != *id);
                } else if let Some(task) = tasks.iter_mut().find(|task| task.id == *id) {
                    if let Some(status) = status {
                        status.clone_into(&mut task.status);
                    }
                    if let Some(subject) = subject {
                        subject.clone_into(&mut task.subject);
                    }
                }
            }
            TaskOp::List(list) => list.clone_into(&mut tasks),
        }
    }
    tasks
}

/// The bytes of `file` from `from` to `to`.
fn read_at(file: &mut fs::File, from: u64, to: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = vec![0; usize::try_from(to - from).ok()?];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// The offset after the last whole line of `file`, which is `len` long; a
/// line still being written waits for the next look.
fn last_line_end(file: &mut fs::File, len: u64) -> Option<u64> {
    let mut size = PART;
    loop {
        let from = len.saturating_sub(size);
        let bytes = read_at(file, from, len)?;
        if let Some(at) = bytes.iter().rposition(|byte| *byte == b'\n') {
            return Some(from + u64::try_from(at).ok()? + 1);
        }
        if from == 0 {
            return Some(0);
        }
        size = size.saturating_mul(2);
    }
}

/// What the whole lines of `file` from `offset` on give, with the offset
/// after the last of them.
fn read_forward(file: &mut fs::File, offset: u64) -> Option<(Stretch, u64)> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 18, file);
    let mut line = Vec::new();
    let mut stretch = Stretch::default();
    let mut at = offset;
    loop {
        line.clear();
        let read = lines.read_until(b'\n', &mut line).ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        let line_at = at;
        at += u64::try_from(read).ok()?;
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(&line) {
            add(&mut stretch, record, line_at);
        }
    }
    Some((stretch, at))
}

/// What a run of whole lines gives, the first of them starting at byte `base`
/// of the transcript.
fn read_lines(bytes: &[u8], base: u64) -> Stretch {
    let mut stretch = Stretch::default();
    let mut at = base;
    for line in bytes.split(|byte| *byte == b'\n') {
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(line) {
            add(&mut stretch, record, at);
        }
        at += u64::try_from(line.len()).unwrap_or(0) + 1;
    }
    stretch
}

/// Adds what `record`, the transcript line that starts at byte `line`, gives.
fn add(stretch: &mut Stretch, record: Record<'_>, line: u64) {
    let mut place = Place { line, next: 0 };
    if record.sidechain {
        return;
    }
    let facts = &mut stretch.facts;
    if let Some(at) = record.timestamp.as_deref() {
        if facts.started.is_none() {
            facts.started = Some(at.to_owned());
        }
        facts.last = Some(at.to_owned());
    }
    if let Some(branch) = record.git_branch.filter(|branch| !branch.is_empty()) {
        facts.branch = Some(branch.into_owned());
    }
    match record.tag.as_ref() {
        "pr-link" => {
            if let (Some(repo), Some(number), Some(url)) =
                (record.pr_repository, record.pr_number, record.pr_url)
            {
                let pr = Pr { repo, number, url };
                if !facts.prs.contains(&pr) {
                    facts.prs.push(pr);
                }
            }
        }
        "assistant" => {
            let Some(message) = record.message else {
                return;
            };
            if let Some(model) = message.model.filter(|model| !model.starts_with('<')) {
                facts.model = Some(model.into_owned());
            }
            facts.output_tokens += message.usage.map_or(0, |usage| usage.output_tokens);
            facts.replies += 1;
            let at = record.timestamp.as_deref();
            if let Some(parts) = message
                .content
                .and_then(|content| serde_json::from_str::<Vec<Part<'_>>>(content.get()).ok())
            {
                let cwd = record.cwd.as_deref();
                for part in &parts {
                    match part.tag.as_ref() {
                        "tool_use" => call(stretch, at, cwd, part, &mut place),
                        // Claude's own words, as its reply rows show them.
                        "text" => {
                            let text = clean(part.text.as_deref().unwrap_or_default());
                            if !text.is_empty() && text != "(no content)" {
                                keep(
                                    &mut stretch.facts.log,
                                    &mut stretch.facts.log_total,
                                    Said {
                                        id: place.take(),
                                        at: at.map(str::to_owned),
                                        text,
                                        role: EntryRole::Reply,
                                        more: None,
                                        call: None,
                                        result: None,
                                    },
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "user" if !record.is_meta && !record.summary => {
            if let Some(content) = record.message.as_ref().and_then(|message| message.content) {
                results(stretch, content);
            }
            let facts = &mut stretch.facts;
            if let Some((kind, text, more)) = record
                .message
                .and_then(|message| message.content)
                .and_then(entry)
            {
                if kind.typed() {
                    facts.prompts += 1;
                    facts.last_prompt = Some(text.clone());
                }
                keep(
                    &mut facts.log,
                    &mut facts.log_total,
                    Said {
                        id: place.take(),
                        at: record.timestamp.as_deref().map(str::to_owned),
                        text,
                        role: kind,
                        more,
                        call: None,
                        result: None,
                    },
                );
            }
        }
        _ => {}
    }
}

/// What a user line shows, as Claude Code draws it: a prompt, a command,
/// a message the session was sent. Tool results, injected context and
/// the entries Claude Code draws nothing for give `None`.
fn entry(content: &RawValue) -> Option<Shown> {
    let text = if let Ok(text) = serde_json::from_str::<Cow<'_, str>>(content.get()) {
        text.into_owned()
    } else {
        let parts = serde_json::from_str::<Vec<Part<'_>>>(content.get()).ok()?;
        if parts.iter().any(|part| part.tag == "tool_result") {
            return None;
        }
        parts
            .iter()
            .filter_map(|part| part.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (kind, shown, more) = said_as(text.trim())?;
    let shown = clean(&shown);
    (!shown.is_empty()).then(|| {
        (
            kind,
            shown,
            more.map(|more| clean(&more))
                .filter(|more| !more.is_empty()),
        )
    })
}

/// An entry's kind, the text it shows, and the longer text it opens to.
type Shown = (EntryRole, String, Option<String>);

/// How many characters of an entry's text the facts keep.
const TEXT_CHARS: usize = 4000;

/// `text` with its line breaks, without control characters, cut to
/// `most` characters and ended with `…` when more was left.
fn cut(text: &str, most: usize) -> String {
    let mut chars = text.trim().chars().filter_map(|c| match c {
        '\t' => Some(' '),
        '\n' => Some('\n'),
        c if c.is_control() => None,
        c => Some(c),
    });
    let mut out: String = chars.by_ref().take(most).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// `text` cut to [`TEXT_CHARS`].
fn clean(text: &str) -> String {
    cut(text, TEXT_CHARS)
}

/// Puts each tool result in `content` with its call, or keeps it for a
/// call an older stretch holds.
fn results(stretch: &mut Stretch, content: &RawValue) {
    let Ok(parts) = serde_json::from_str::<Vec<Part<'_>>>(content.get()) else {
        return;
    };
    for part in parts.iter().filter(|part| part.tag == "tool_result") {
        let Some(call) = part.tool_use_id.as_deref() else {
            continue;
        };
        let text = part.content.map_or_default(result_text);
        let mut text = cut(&text, RESULT_CHARS);
        if text.is_empty() {
            "(No output)".clone_into(&mut text);
        }
        let outcome = Outcome {
            text,
            error: part.is_error,
        };
        match stretch
            .facts
            .activity
            .iter_mut()
            .rev()
            .find(|said| said.call.as_deref() == Some(call))
        {
            Some(said) => said.result = Some(outcome),
            None => stretch.results.push((call.to_owned(), outcome)),
        }
    }
}

/// A tool result's text: a string, or its text parts one after another,
/// a picture as `[Image]`.
fn result_text(content: &RawValue) -> String {
    if let Ok(text) = serde_json::from_str::<Cow<'_, str>>(content.get()) {
        return text.into_owned();
    }
    serde_json::from_str::<Vec<Part<'_>>>(content.get()).map_or_default(|parts| {
        parts
            .iter()
            .map(|part| match part.tag.as_ref() {
                "image" => "[Image]".to_owned(),
                _ => part.text.as_deref().unwrap_or_default().to_owned(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// The lead Claude Code writes before a message from another session.
const PEER_LEAD: &str = "Another Claude session sent a message";

/// The lead before a message relayed from a channel.
const RELAY_LEAD: &str = "A message arrived from ";

/// How Claude Code draws a user line's text, in its order of checks.
fn said_as(text: &str) -> Option<Shown> {
    if text.is_empty() || text == "(no content)" {
        return None;
    }
    if text == "[Request interrupted by user]"
        || text == "[Request interrupted by user for tool use]"
    {
        return Some((EntryRole::Interrupted, "Interrupted".to_owned(), None));
    }
    // A message's own lead line comes before its tag.
    let body = if text.starts_with(PEER_LEAD) || text.starts_with(RELAY_LEAD) {
        text.split_once('\n')
            .map_or("", |(_, rest)| rest.trim_start())
    } else {
        text
    };
    if body.starts_with("<teammate-message ") {
        let from = attribute(body, "teammate_id")
            .unwrap_or("teammate")
            .to_owned();
        let inner = element(body, "teammate-message").unwrap_or_default();
        if inner.starts_with('{') {
            return teammate_note(from, inner);
        }
        return Some(match attribute(body, "summary") {
            Some(summary) => (
                EntryRole::Message { from },
                summary.to_owned(),
                Some(inner.to_owned()),
            ),
            None => (EntryRole::Message { from }, inner.to_owned(), None),
        });
    }
    if body.starts_with("<cross-session-message") {
        let from = attribute(body, "from-name")
            .or_else(|| {
                attribute(body, "from").map(|from| {
                    let name = from.rsplit('/').next().unwrap_or(from);
                    name.strip_suffix(".sock").unwrap_or(name)
                })
            })
            .unwrap_or("peer");
        let what = element(body, "cross-session-message").unwrap_or_default();
        return Some((
            EntryRole::Message {
                from: from.to_owned(),
            },
            what.to_owned(),
            None,
        ));
    }
    if body.starts_with(r#"<channel source=""#) {
        let source = attribute(body, "source").unwrap_or_default();
        let server = source.rsplit(':').next().unwrap_or(source);
        let from = attribute(body, "user")
            .map_or_else(|| server.to_owned(), |user| format!("{server} · {user}"));
        let what = element(body, "channel").unwrap_or_default();
        return Some((EntryRole::Relayed { from }, what.to_owned(), None));
    }
    if text.starts_with("<command-name>") || text.starts_with("<command-message>") {
        let name = element(text, "command-name")
            .or_else(|| element(text, "command-message"))?
            .trim_start_matches('/');
        if element(text, "skill-format").is_some() {
            return Some((EntryRole::Command, format!("Skill({name})"), None));
        }
        let args = element(text, "command-args").unwrap_or_default();
        return Some((EntryRole::Command, format!("/{name} {args}"), None));
    }
    if text.starts_with("<bash-input>") {
        return Some((
            EntryRole::Shell,
            element(text, "bash-input")?.to_owned(),
            None,
        ));
    }
    if text.contains("<user-memory-input>") {
        return Some((
            EntryRole::Memory,
            element(text, "user-memory-input")?.to_owned(),
            None,
        ));
    }
    if text.contains("<task-notification") {
        // A tool call's late result shows with the call, not here.
        if element(text, "task-type") == Some("tool_call") {
            return None;
        }
        let summary = element(text, "summary")?;
        let status = element(text, "status").unwrap_or_default().to_owned();
        return Some((EntryRole::Ended { status }, summary.to_owned(), None));
    }
    // Shell output, command output, ticks, caveats, wakes and the rest of
    // what Claude Code sends as a user line draw nothing here.
    if text.starts_with('<') {
        return None;
    }
    Some((EntryRole::Prompt, text.to_owned(), None))
}

/// One of the notes Claude Code's teammates send as JSON, as Claude Code
/// draws it; `None` for the ones it draws nothing for.
fn teammate_note(from: String, json: &str) -> Option<Shown> {
    let note: serde_json::Value = serde_json::from_str(json).ok()?;
    let field = |name: &str| {
        note.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let kind = field("type").unwrap_or_default();
    Some(match kind.as_str() {
        "idle_notification" => {
            let how = match field("idleReason").as_deref() {
                Some("failed") => "failed",
                Some("interrupted") => "was interrupted",
                _ => "finished",
            };
            let result = field("result");
            let text = field("failureReason")
                .or_else(|| field("summary"))
                .or_else(|| {
                    result
                        .as_deref()
                        .and_then(|result| result.lines().next())
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            (
                EntryRole::Idle {
                    from,
                    how: how.to_owned(),
                },
                text,
                result,
            )
        }
        "task_completed" => {
            let id = note
                .get("taskId")
                .map_or_default(|id| id.as_str().map_or_else(|| id.to_string(), str::to_owned));
            let subject = field("taskSubject").map_or_default(|subject| format!(" ({subject})"));
            (
                EntryRole::Message { from },
                format!("Completed task #{id}{subject}"),
                None,
            )
        }
        "shutdown_approved" => return None,
        "shutdown_request" => (
            EntryRole::Message { from },
            format!(
                "Shutdown request{}",
                field("reason").map_or_default(|reason| format!(": {reason}"))
            ),
            None,
        ),
        "shutdown_rejected" => (
            EntryRole::Message { from },
            format!(
                "Shutdown rejected{}",
                field("reason").map_or_default(|reason| format!(": {reason}"))
            ),
            None,
        ),
        "plan_approval_request" => (
            EntryRole::Message { from },
            "Plan approval request".to_owned(),
            field("planContent"),
        ),
        "plan_approval_response" => {
            let approved = note
                .get("approved")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            (
                EntryRole::Message { from },
                if approved {
                    "✓ Plan approved"
                } else {
                    "✗ Plan rejected"
                }
                .to_owned(),
                field("feedback"),
            )
        }
        "task_assignment" => (
            EntryRole::Message { from },
            format!(
                "Task #{} assigned: {}",
                field("taskId").unwrap_or_default(),
                field("subject").unwrap_or_default()
            ),
            field("description"),
        ),
        _ => (
            EntryRole::Message { from },
            field("content")
                .or_else(|| field("summary"))
                .unwrap_or_else(|| json.to_owned()),
            None,
        ),
    })
}

/// The text inside the first `<name …>…</name>` of `text`.
fn element<'text>(text: &'text str, name: &str) -> Option<&'text str> {
    let open = format!("<{name}");
    let mut from = 0;
    let start = loop {
        let at = from + text.get(from..)?.find(&open)?;
        let after = at + open.len();
        match text.get(after..)?.chars().next() {
            Some('>' | ' ' | '\n' | '\t') => break after,
            _ => from = after,
        }
    };
    let inner = start + text.get(start..)?.find('>')? + 1;
    let end = inner + text.get(inner..)?.find(&format!("</{name}>"))?;
    Some(text.get(inner..end)?.trim())
}

/// The value of the first `name="…"` attribute in `text`.
fn attribute<'text>(text: &'text str, name: &str) -> Option<&'text str> {
    let key = format!(r#" {name}=""#);
    let start = text.find(&key)? + key.len();
    let end = start + text.get(start..)?.find('"')?;
    text.get(start..end)
}

/// Adds `item` to the end of `list`, keeping the last [`KEEP`], and counts it
/// in `total`.
fn keep(list: &mut Vec<Said>, total: &mut usize, item: Said) {
    *total += 1;
    list.push(item);
    if list.len() > KEEP {
        list.drain(..list.len() - KEEP);
    }
}

/// What one tool call adds: its line in the activity, a task change, a sub-
/// agent, or a file it changed.
fn call(
    stretch: &mut Stretch,
    at: Option<&str>,
    cwd: Option<&str>,
    part: &Part<'_>,
    place: &mut Place,
) {
    let name = part.name.as_deref().unwrap_or("tool");
    let input = part
        .input
        .and_then(|input| serde_json::from_str::<Input<'_>>(input.get()).ok())
        .unwrap_or_default();
    let facts = &mut stretch.facts;
    match name {
        "Agent" | "Task" => facts.agents += 1,
        "TaskCreate" => stretch.ops.push(TaskOp::Create(
            input.subject.as_deref().unwrap_or_default().to_owned(),
        )),
        "TaskUpdate" => stretch.ops.push(TaskOp::Update {
            id: match &input.task_id {
                Some(serde_json::Value::String(id)) => id.clone(),
                Some(serde_json::Value::Number(id)) => id.to_string(),
                _ => String::new(),
            },
            status: input.status.as_deref().map(str::to_owned),
            subject: input.subject.as_deref().map(str::to_owned),
        }),
        "TodoWrite" => {
            if let Some(todos) = &input.todos {
                stretch.ops.push(TaskOp::List(
                    todos
                        .iter()
                        .enumerate()
                        .map(|(index, todo)| Task {
                            id: (index + 1).to_string(),
                            subject: todo.content.as_ref().to_owned(),
                            status: todo.status.as_ref().to_owned(),
                        })
                        .collect(),
                ));
            }
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            if let Some(path) = input
                .file_path
                .as_deref()
                .or(input.notebook_path.as_deref())
            {
                touch(&mut facts.files, path, 1);
            }
        }
        "Read" => {
            if let Some(path) = input.file_path.as_deref() {
                touch(&mut facts.read, path, 1);
            }
        }
        // What a shell command plainly writes counts as changed.
        "Bash" => {
            for path in super::shell::writes(input.command.as_deref().unwrap_or_default(), cwd) {
                touch(&mut facts.files, &path, 1);
            }
        }
        _ => {}
    }
    if let Some((shown, what, more)) = tool_line(name, &input, part.input, cwd) {
        keep(
            &mut facts.activity,
            &mut facts.activity_total,
            Said {
                id: place.take(),
                at: at.map(str::to_owned),
                text: clean(&what),
                role: EntryRole::Tool { name: shown },
                more: more
                    .map(|more| clean(&more))
                    .filter(|more| !more.is_empty()),
                call: part.id.as_deref().map(str::to_owned),
                result: None,
            },
        );
    }
}

/// A tool's shown name, the text in its brackets, and what it opens to.
type Shown3 = (String, String, Option<String>);

/// The name Claude Code shows for a tool call and what it writes in the
/// brackets after it; `None` for the calls it draws no row for, such as
/// the task list's.
fn tool_line(
    name: &str,
    input: &Input<'_>,
    raw: Option<&RawValue>,
    cwd: Option<&str>,
) -> Option<Shown3> {
    let path = |path: Option<&Cow<'_, str>>| path.map_or_default(|path| shown_path(path, cwd));
    let (shown, what) = match name {
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" => return None,
        "Bash" | "PowerShell" => (
            name.to_owned(),
            input.command.as_deref().unwrap_or_default().to_owned(),
        ),
        "Read" => {
            let mut what = path(input.file_path.as_ref());
            if let Some(pages) = input.pages.as_deref() {
                let _ = write!(what, " · pages {pages}");
            }
            ("Read".to_owned(), what)
        }
        "Edit" | "MultiEdit" => {
            let created = input.old_string.as_deref() == Some("");
            let shown = if created { "Create" } else { "Update" };
            (shown.to_owned(), path(input.file_path.as_ref()))
        }
        "Write" => ("Write".to_owned(), path(input.file_path.as_ref())),
        "NotebookEdit" => (
            "Edit Notebook".to_owned(),
            path(input.notebook_path.as_ref()),
        ),
        "Grep" | "Glob" => {
            let mut what = format!(
                r#"pattern: "{}""#,
                input.pattern.as_deref().unwrap_or_default()
            );
            if let Some(dir) = input.path.as_ref() {
                let _ = write!(what, r#", path: "{}""#, shown_path(dir, cwd));
            }
            ("Search".to_owned(), what)
        }
        "Agent" | "Task" => {
            let shown = match input.subagent.as_deref() {
                None | Some("" | "general-purpose") => "Agent",
                Some(kind) => kind,
            };
            return Some((
                shown.to_owned(),
                input.description.as_deref().unwrap_or_default().to_owned(),
                input.prompt.as_deref().map(str::to_owned),
            ));
        }
        "WebFetch" => (
            "Fetch".to_owned(),
            input.url.as_deref().unwrap_or_default().to_owned(),
        ),
        "WebSearch" => (
            "Web Search".to_owned(),
            format!(r#""{}""#, input.query.as_deref().unwrap_or_default()),
        ),
        "Skill" => (
            "Skill".to_owned(),
            input
                .skill
                .as_deref()
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_owned(),
        ),
        "SendMessage" => {
            let message = match &input.message {
                Some(serde_json::Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            let to = input.to.as_deref().unwrap_or_default();
            return Some(("SendMessage".to_owned(), to.to_owned(), Some(message)));
        }
        _ => match name
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__"))
        {
            Some((server, tool)) => (format!("{server} - {tool} (MCP)"), fields(raw)),
            None => (
                name.to_owned(),
                input
                    .description
                    .as_deref()
                    .map_or_else(|| fields(raw), str::to_owned),
            ),
        },
    };
    Some((shown, what, None))
}

/// A tool's input as Claude Code writes it for a tool with no row of its
/// own: `key: value` pairs, the values as JSON.
fn fields(raw: Option<&RawValue>) -> String {
    raw.and_then(|raw| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw.get()).ok()
    })
    .map_or_default(|map| {
        map.iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// `path` as Claude Code shows it: inside the session's folder relative to
/// it, under the home folder from `~`, otherwise whole.
fn shown_path(path: &str, cwd: Option<&str>) -> String {
    if let Some(inside) = cwd
        .and_then(|cwd| path.strip_prefix(cwd))
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|rest| !rest.is_empty())
    {
        return inside.to_owned();
    }
    if let Some(home) = env::var_os("HOME").and_then(|home| home.into_string().ok())
        && let Some(rest) = path.strip_prefix(&home)
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("~{rest}");
    }
    path.to_owned()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod entries;
