//! What `rawr` knows about a Claude session: whether a running process has it
//! open, its title, and how long ago it was active.

mod idle;
mod titles;

use std::{
    cmp::Reverse,
    collections::HashSet,
    convert::Infallible,
    env,
    error::Error,
    fmt, fs,
    hash::BuildHasher,
    io::{self, ErrorKind},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    str::FromStr,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
pub use idle::{conversation_idle, last_conversation_time};
use rustix::{
    io::Errno,
    process::{Pid, getpgrp, test_kill_process},
    termios::tcgetpgrp,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use titles::title_file_path;
pub use titles::{Titles, sanitize, transcript_cwd, transcript_title};

use crate::{
    catalog,
    index::{self, BlockId, Entry},
};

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

impl Error for ParseSessionIdError {}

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
    match transcripts.get(session.as_str()) {
        None => newest.with_context(|| {
            format!(
                "no pane index under {} and no transcript under {} records session {session}",
                state.display(),
                projects.display()
            )
        }),
        Some(transcript) => {
            let folder = transcript_cwd(&transcript.path).map(PathBuf::from);
            match newest {
                Some(newest) => Ok(Recorded {
                    cwd: folder.unwrap_or(newest.cwd),
                    transcript: transcript.path.clone(),
                    block: newest.block,
                }),
                None => Ok(Recorded {
                    cwd: folder.with_context(|| {
                        format!("{} names no folder", transcript.path.display())
                    })?,
                    transcript: transcript.path.clone(),
                    block: None,
                }),
            }
        }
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[cfg(test)]
mod tests;
