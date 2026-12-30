//! Transcript line stretches, incremental merging, task replay, and chunk I/O.

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

use super::{
    EntryId, EntryRole, Facts, KEEP, Outcome, PART, Pr, Said, Task,
    records::{Part, Record, clean, entry, results},
    tools::call,
};
use crate::session;

/// How many files the facts keep in each of their lists: more than the
/// entries, since a session's scratch files would push its own out.
const FILES: usize = 1000;

/// The ids of the entries one transcript line gives, in order.
pub(super) struct Place {
    next: EntryId,
}

impl Place {
    pub(super) const fn new(line: u64) -> Self {
        Self {
            next: EntryId { line, index: 0 },
        }
    }

    pub(super) fn take(&mut self) -> EntryId {
        let id = self.next;
        self.next.index = self.next.index.saturating_add(1);
        id
    }
}

/// What a run of consecutive lines gives. The task calls stay as they
/// came: an update may name a task an older run created.
#[derive(Debug, Clone, Default)]
pub(super) struct Stretch {
    pub(super) facts: Facts,
    pub(super) ops: Vec<TaskOp>,
    /// Results whose calls are in an older stretch, by call ID.
    pub(super) results: Vec<(String, Outcome)>,
}

#[derive(Debug, Clone)]
pub(super) enum TaskOp {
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
    pub(super) fn then(&mut self, later: Self) {
        let (facts, newer) = (&mut self.facts, later.facts);
        facts.model = newer.model.or_else(|| facts.model.take());
        facts.branch = newer.branch.or_else(|| facts.branch.take());
        for pr in newer.prs {
            if !facts.prs.contains(&pr) {
                facts.prs.push(pr);
            }
        }
        facts.started = facts.started.take().or(newer.started);
        facts.last = newer.last.or_else(|| facts.last.take());
        facts.prompts += newer.prompts;
        facts.replies += newer.replies;
        facts.output_tokens += newer.output_tokens;
        facts.last_prompt = newer.last_prompt.or_else(|| facts.last_prompt.take());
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

/// Counts `count` more uses of `path` in `list`, which moves it to the
/// end, as the most recent, keeping the last [`FILES`].
pub(super) fn touch(list: &mut Vec<(String, usize)>, path: &str, count: usize) {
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

/// Adds `item` to the end of `list`, keeping the last [`KEEP`], and counts it
/// in `total`.
pub(super) fn keep(list: &mut Vec<Said>, total: &mut usize, item: Said) {
    *total += 1;
    list.push(item);
    if list.len() > KEEP {
        list.drain(..list.len() - KEEP);
    }
}

/// The task list the task calls leave, oldest call first.
pub(super) fn tasks(ops: &[TaskOp]) -> Vec<Task> {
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
            .map(
                |c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }
                },
            )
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

/// The bytes of `file` from `from` to `to`.
pub(super) fn read_at(file: &mut File, from: u64, to: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = vec![0; usize::try_from(to - from).ok()?];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// The offset after the last whole line of `file`, which is `len` long; a
/// line still being written waits for the next look.
pub(super) fn last_line_end(file: &mut File, len: u64) -> Option<u64> {
    let mut size = PART;
    loop {
        let from = len.saturating_sub(size);
        let bytes = read_at(file, from, len)?;
        match bytes.iter().rposition(|byte| *byte == b'\n') {
            Some(at) => return Some(from + u64::try_from(at).ok()? + 1),
            None if from == 0 => return Some(0),
            None => size = size.saturating_mul(2),
        }
    }
}

/// What the whole lines of `file` from `offset` on give, with the offset
/// after the last of them.
pub(super) fn read_forward(file: &mut File, offset: u64) -> Option<(Stretch, u64)> {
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
pub(super) fn read_lines(bytes: &[u8], base: u64) -> Stretch {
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
pub(super) fn add(stretch: &mut Stretch, record: Record<'_>, line: u64) {
    let mut place = Place::new(line);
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
