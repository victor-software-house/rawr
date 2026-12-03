//! What the picker knows about a Claude session: whether a running process has
//! it open, its title, and how long ago it was active.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs::{self, File};
use std::hash::BuildHasher;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::time::{Duration, SystemTime};
use std::{env, error, fmt, mem};

use anyhow::{Context, Result, bail};
use memchr::memmem;
use rustix::io::Errno;
use rustix::process::{Pid, getpgrp, test_kill_process};
use rustix::termios::tcgetpgrp;
use serde::Deserialize;

use crate::catalog;
use crate::index::{self, BlockId, Entry};

/// The title of a session that has none.
pub const UNTITLED: &str = "-";

/// A Claude session ID: a UUID in its canonical text form, lowercase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionId(String);

impl SessionId {
    /// Canonical lowercase UUID string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for SessionId {
    type Err = ParseSessionIdError;

    /// Accepts five groups of 8, 4, 4, 4 and 12 hex digits joined by `-`,
    /// in either case, and nothing else.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let groups: Vec<&str> = text.split('-').collect();
        let canonical = groups.len() == 5
            && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, len)| {
                group.len() == len && group.bytes().all(|b| b.is_ascii_hexdigit())
            });
        if canonical {
            Ok(Self(text.to_ascii_lowercase()))
        } else {
            Err(ParseSessionIdError)
        }
    }
}

/// A session ID that is not a canonical UUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseSessionIdError;

impl fmt::Display for ParseSessionIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a session ID is a UUID, such as 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10")
    }
}

impl error::Error for ParseSessionIdError {}

/// Where a recorded session lives on disk and which pane last recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    /// Start directory of the session.
    pub cwd: PathBuf,
    /// Path to the JSONL transcript file.
    pub transcript: PathBuf,
    /// Rex block ID that last recorded this session, when any pane did.
    pub block: Option<BlockId>,
}

/// Finds `session` in the pane indexes under `state` and the transcripts
/// under `claude`'s `projects`.
///
/// # Errors
///
/// Fails when an index cannot be read, or neither an index nor a transcript
/// records the session.
pub fn locate(state: &Path, claude: &Path, session: &SessionId) -> Result<Recorded> {
    let mut entries: Vec<(u64, Recorded)> = index::panes(state)?
        .into_iter()
        .filter_map(|(block, pane)| {
            pane.entries()
                .iter()
                .find(|entry| entry.session_id == session.as_str())
                .map(|entry| {
                    (
                        entry.recorded_at,
                        Recorded {
                            cwd: entry.cwd.clone(),
                            transcript: entry.transcript.clone(),
                            block: Some(block),
                        },
                    )
                })
        })
        .collect();
    entries.sort_by_key(|(recorded_at, _)| Reverse(*recorded_at));
    if let Some((_, recorded)) = entries.iter().find(|(_, r)| r.transcript.exists()) {
        return Ok(recorded.clone());
    }
    let projects = claude.join("projects");
    let transcripts = catalog::transcripts(&projects)?;
    let newest = entries.into_iter().next().map(|(_, recorded)| recorded);
    let Some(transcript) = transcripts.get(session.as_str()) else {
        return newest.with_context(|| {
            format!(
                "no pane index under {} and no transcript under {} records session {session}",
                state.display(),
                projects.display()
            )
        });
    };
    let folder = transcript_cwd(&transcript.path).map(PathBuf::from);
    match newest {
        Some(newest) => Ok(Recorded {
            cwd: folder.unwrap_or(newest.cwd),
            transcript: transcript.path.clone(),
            block: newest.block,
        }),
        None => Ok(Recorded {
            cwd: folder
                .with_context(|| format!("{} names no folder", transcript.path.display()))?,
            transcript: transcript.path.clone(),
            block: None,
        }),
    }
}

/// Returns the current POSIX process group ID when this process is in the
/// foreground process group of stderr's controlling terminal, or `None`
/// otherwise.
#[must_use]
pub fn foreground_process_group() -> Option<u32> {
    let pgrp = getpgrp();
    (tcgetpgrp(io::stderr()).ok() == Some(pgrp))
        .then(|| u32::try_from(pgrp.as_raw_nonzero().get()).ok())
        .flatten()
}

/// Whether `agent` is an untitled session started in a temporary directory
/// (such as a scripted `claude -p` invocation).
#[must_use]
pub fn is_scratch(agent: &Agent) -> bool {
    agent.title == UNTITLED && in_temp(&agent.cwd)
}

/// Whether `path` lies inside a temporary directory that the system clears.
#[must_use]
pub fn in_temp(path: &str) -> bool {
    ["/tmp/", "/private/tmp/", "/var/folders/"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
        || Path::new(path).starts_with(env::temp_dir())
}

/// A session the picker can offer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Agent {
    /// Claude session UUID.
    pub session_id: String,
    /// Working directory where the session started.
    pub cwd: String,
    /// Sanitized display title of the session.
    pub title: String,
    /// Time since the transcript was last written.
    pub idle: Option<Duration>,
    /// The transcript, which the app reads for the session's facts.
    pub transcript: PathBuf,
}

impl Agent {
    /// Resumes this session in its start folder: the process becomes
    /// `claude --resume <session id>` and returns only when that fails.
    ///
    /// # Errors
    ///
    /// Fails when the start folder is gone or `claude` cannot start.
    pub fn resume(&self) -> Result<Infallible> {
        resume(&self.session_id, Path::new(&self.cwd))
    }

    /// The start folder with the home directory written as `~`.
    #[must_use]
    pub fn short_cwd(&self) -> String {
        let home = env::home_dir();
        match home.as_deref().and_then(Path::to_str) {
            Some(home) if self.cwd == home => "~".to_owned(),
            Some(home) => match self.cwd.strip_prefix(home) {
                Some(rest) if rest.starts_with('/') => format!("~{rest}"),
                _ => self.cwd.clone(),
            },
            None => self.cwd.clone(),
        }
    }
}

/// Resumes `session_id` in `cwd`: the process becomes
/// `claude --resume <session id>` there and returns only when that fails.
///
/// # Errors
///
/// Fails when `cwd` is gone or `claude` cannot start.
pub fn resume(session_id: &str, cwd: &Path) -> Result<Infallible> {
    if !cwd.is_dir() {
        bail!("{} no longer exists", cwd.display());
    }
    let error = Command::new("claude")
        .arg("--resume")
        .arg(session_id)
        .current_dir(cwd)
        .exec();
    Err(error).context("start claude")
}

/// The record Claude Code keeps per running process.
#[derive(Debug, Deserialize)]
struct Running {
    pid: i32,
    #[serde(rename = "sessionId")]
    session_id: String,
}

/// Claude Code's configuration folder: `$CLAUDE_CONFIG_DIR`, or `~/.claude`.
///
/// # Errors
///
/// Fails when `CLAUDE_CONFIG_DIR` is unset and no home directory is found.
pub fn claude_dir() -> Result<PathBuf> {
    match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir)),
        _ => Ok(env::home_dir()
            .context("no home directory")?
            .join(".claude")),
    }
}

fn is_alive(pid: i32) -> bool {
    Pid::from_raw(pid).is_some_and(|pid| match test_kill_process(pid) {
        Ok(()) => true,
        Err(error) => error == Errno::PERM,
    })
}

/// Session IDs that a running Claude process has open now.
///
/// # Errors
///
/// Fails when the Claude configuration directory cannot be resolved or listed.
pub fn live_sessions() -> Result<HashSet<String>> {
    let dir = claude_dir()?.join("sessions");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error).with_context(|| format!("list {}", dir.display())),
    };
    let mut live = HashSet::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if let Ok(running) = serde_json::from_slice::<Running>(&bytes)
            && is_alive(running.pid)
        {
            live.insert(running.session_id);
        }
    }
    Ok(live)
}

/// The file state a title was read from. It contains the transcript's
/// modified time and length, and the modified time of the session's
/// `custom-title.json`. [`transcript_title`] reads both files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    modified: SystemTime,
    len: u64,
    side: Option<SystemTime>,
}

/// The titles read from transcripts, each stored with the file state it was
/// read from. A title is read again only when its transcript or its title
/// file changed.
///
/// Two generations let a transcript that is not looked up drop out:
/// [`Titles::sweep`] keeps the titles looked up in the last round and drops
/// the rest.
#[derive(Debug, Default)]
pub struct Titles {
    last: HashMap<PathBuf, (Seen, Option<String>)>,
    next: HashMap<PathBuf, (Seen, Option<String>)>,
}

impl Titles {
    /// The title of the transcript at `path`. It is read from the files only
    /// when `modified`, `len` or the title file's modified time differs from
    /// the stored file state.
    pub fn title(&mut self, path: &Path, modified: SystemTime, len: u64) -> Option<String> {
        let seen = Seen {
            modified,
            len,
            side: fs::metadata(title_file_path(path))
                .and_then(|meta| meta.modified())
                .ok(),
        };
        let current = |(was, _): &(Seen, Option<String>)| *was == seen;
        let title = match self
            .next
            .remove(path)
            .filter(current)
            .or_else(|| self.last.remove(path).filter(current))
        {
            Some((_, title)) => title,
            None => transcript_title(path),
        };
        self.next.insert(path.to_path_buf(), (seen, title.clone()));
        title
    }

    /// Ends a round: it keeps the titles looked up since the last sweep and
    /// drops the others.
    pub fn sweep(&mut self) {
        self.last = mem::take(&mut self.next);
    }
}

/// The pane's sessions that still have a transcript and no live process,
/// newest first. `titles` spares the read of a title whose transcript is
/// unchanged.
pub fn resumable<S: BuildHasher>(
    entries: &[Entry],
    live: &HashSet<String, S>,
    titles: &mut Titles,
) -> Vec<Agent> {
    let now = SystemTime::now();
    entries
        .iter()
        .filter(|entry| !live.contains(&entry.session_id))
        .filter_map(|entry| {
            let meta = fs::metadata(&entry.transcript).ok()?;
            let modified = meta.modified().ok()?;
            let cwd = entry.cwd.to_str()?.to_owned();
            Some(Agent {
                session_id: entry.session_id.clone(),
                cwd,
                title: titles
                    .title(&entry.transcript, modified, meta.len())
                    .map_or_else(|| UNTITLED.to_owned(), |title| sanitize(&title)),
                idle: now.duration_since(modified).ok(),
                transcript: entry.transcript.clone(),
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct TitleRow {
    #[serde(rename = "customTitle")]
    custom: Option<String>,
    #[serde(rename = "aiTitle")]
    ai: Option<String>,
}

/// How much [`transcript_title`] reads from each end of a transcript: Claude
/// Code's own session list reads the same 64 KiB at each end
/// (`LITE_READ_BUF_SIZE`). Its writer appends the session's title rows again
/// once 32 KiB have been written since the last time, and again at exit, so
/// the last 64 KiB hold the current titles even after a long line. A title
/// row anywhere else in the middle is not read.
const TITLE_WINDOW: u64 = 64 << 10;

/// Which title row [`last_row`] looks for.
#[derive(Debug, Clone, Copy)]
enum Title {
    /// A title the user set: `{"type":"custom-title","customTitle":...}`.
    User,
    /// A title Claude Code generated: `{"type":"ai-title","aiTitle":...}`.
    Generated,
}

impl Title {
    const fn marker(self) -> &'static [u8] {
        match self {
            Self::User => br#""type":"custom-title""#,
            Self::Generated => br#""type":"ai-title""#,
        }
    }
}

/// The `custom-title.json` file Claude Code keeps beside a session's
/// transcript, at `<project dir>/<session id>/custom-title.json`.
#[derive(Debug, Deserialize)]
struct TitleFile {
    #[serde(rename = "customTitle")]
    custom: String,
}

/// The session's title, found as Claude Code's session list finds it. The
/// title the user set comes from the transcript's last 64 KiB, else from its
/// `custom-title.json` file, else from the first 64 KiB. Failing that, the
/// generated title comes from the last 64 KiB, else the first. Each window
/// skips the partial line at its cut.
/// The folder a transcript's session ran in, from the first of its first
/// lines that names one.
#[must_use]
pub fn transcript_cwd(path: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Row {
        cwd: Option<String>,
    }
    let file = File::open(path).ok()?;
    BufRead::lines(BufReader::new(file))
        .take(50)
        .map_while(Result::ok)
        .find_map(|line| serde_json::from_str::<Row>(&line).ok()?.cwd)
}

/// Reads the latest user-assigned or generated title from a transcript file,
/// or its sibling `custom-title.json`, without scanning the entire file.
#[must_use]
pub fn transcript_title(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let tail = read_at(&mut file, len.saturating_sub(TITLE_WINDOW))?;
    if len <= TITLE_WINDOW {
        return last_row(&tail, Title::User)
            .or_else(|| title_file(path))
            .or_else(|| last_row(&tail, Title::Generated));
    }
    let tail_lines = after_first_break(&tail);
    if let Some(title) = last_row(tail_lines, Title::User).or_else(|| title_file(path)) {
        return Some(title);
    }
    let head = read_at(&mut file, 0)?;
    let head_lines = before_last_break(&head);
    last_row(head_lines, Title::User)
        .or_else(|| last_row(tail_lines, Title::Generated))
        .or_else(|| last_row(head_lines, Title::Generated))
}

/// Up to [`TITLE_WINDOW`] bytes of `file` from `offset`.
fn read_at(file: &mut File, offset: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(TITLE_WINDOW)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// `tail` after the partial line it starts in; empty when it holds no other
/// line break than the one ending the file.
fn after_first_break(tail: &[u8]) -> &[u8] {
    let body = tail.strip_suffix(b"\n").unwrap_or(tail);
    memchr::memchr(b'\n', body).map_or(&[], |cut| &body[cut + 1..])
}

/// `head` before the partial line it ends in.
fn before_last_break(head: &[u8]) -> &[u8] {
    memchr::memrchr(b'\n', head).map_or(&[], |cut| &head[..cut])
}

/// The title in the last `kind` row of `lines` that parses, unless blank.
fn last_row(lines: &[u8], kind: Title) -> Option<String> {
    let marker = memmem::Finder::new(kind.marker());
    lines
        .rsplit(|&byte| byte == b'\n')
        .filter(|line| marker.find(line).is_some())
        .find_map(|line| {
            let row = serde_json::from_slice::<TitleRow>(line).ok()?;
            match kind {
                Title::User => row.custom,
                Title::Generated => row.ai,
            }
        })
        .filter(|title| !title.trim().is_empty())
}

/// The title in the session's `custom-title.json`, unless missing or blank.
/// The session's own title file, beside its transcript.
fn title_file_path(transcript: &Path) -> PathBuf {
    transcript.with_extension("").join("custom-title.json")
}

fn title_file(transcript: &Path) -> Option<String> {
    let bytes = fs::read(title_file_path(transcript)).ok()?;
    let file = serde_json::from_slice::<TitleFile>(&bytes).ok()?;
    Some(file.custom).filter(|title| !title.trim().is_empty())
}

/// `text` safe to draw: control characters dropped, tabs and line breaks
/// turned into spaces. Titles come from transcripts, so an escape sequence in
/// one must not reach the terminal.
#[must_use]
pub fn sanitize(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\t' | '\n' | '\r' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

#[cfg(test)]
mod tests;
