//! `rawr resume <session>`: resumes a Claude session by its ID with no
//! terminal. It types the resume into the pane that recorded the session
//! when that pane's own shell waits at its prompt, else it opens a new tab
//! that takes no focus.

use std::collections::HashSet;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};
use std::{env, error, fmt, fs, thread};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

use crate::index::{self, BlockId};
use crate::rex::{Client, Endpoint, Input, Key, Processes, Session, session_is_gone};
use crate::{catalog, session};

/// The shells whose prompt rawr types into.
const SHELLS: [&str; 5] = ["bash", "zsh", "fish", "sh", "dash"];

/// How long rawr waits for `claude` to take the pane after Return.
const START: Duration = Duration::from_secs(3);

/// How often rawr reads the pane's foreground while it waits.
const LOOK: Duration = Duration::from_millis(100);

/// A Claude session ID: a UUID in its canonical text form, lowercase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionId(String);

impl SessionId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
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
pub(crate) struct ParseSessionIdError;

impl fmt::Display for ParseSessionIdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a session ID is a UUID, such as 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10")
    }
}

impl error::Error for ParseSessionIdError {}

/// Where the user asked for the resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// The pane that recorded the session, else a new tab.
    Recorded,
    /// This pane, else a new tab in its Rex session.
    Pane(BlockId),
    /// A new tab, whatever pane recorded the session.
    Tab,
}

/// Whether a new tab comes into view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    /// The user's view stays where it is.
    Keep,
    /// The Rex app shows the new tab.
    Show,
}

/// Where a resume went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Place {
    /// Typed into a pane's own shell.
    Pane,
    /// A new tab.
    Tab,
}

/// What `rawr resume` reports: the session, and the Rex session and block
/// it now runs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Resumed {
    pub(crate) session: String,
    pub(crate) rex_session: String,
    pub(crate) block: String,
    pub(crate) into: Place,
}

impl Resumed {
    /// The one line `rawr resume` prints.
    pub(crate) fn line(&self) -> String {
        match self.into {
            Place::Pane => format!("Resumed {} in pane {}", self.session, self.block),
            Place::Tab => format!("Resumed {} in a new tab, {}", self.session, self.block),
        }
    }
}

/// What rawr knows of a session: its folder, its transcript, and the pane
/// whose index recorded it last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub(crate) cwd: PathBuf,
    pub(crate) transcript: PathBuf,
    pub(crate) block: Option<BlockId>,
}

/// Finds `session` in the pane indexes under `state`, the one recorded
/// last, else among the transcripts under `claude`'s `projects`.
///
/// # Errors
///
/// Fails when an index cannot be read, or neither an index nor a transcript
/// records the session.
pub(crate) fn locate(state: &Path, claude: &Path, session: &SessionId) -> Result<Recorded> {
    let newest = index::panes(state)?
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
        .max_by_key(|(recorded_at, _)| *recorded_at);
    if let Some((_, recorded)) = newest {
        return Ok(recorded);
    }
    let projects = claude.join("projects");
    let transcripts = catalog::transcripts(&projects)?;
    let transcript = transcripts.get(session.as_str()).with_context(|| {
        format!(
            "no pane index under {} and no transcript under {} records session {session}",
            state.display(),
            projects.display()
        )
    })?;
    let cwd = session::transcript_cwd(&transcript.path)
        .with_context(|| format!("{} names no folder", transcript.path.display()))?;
    Ok(Recorded {
        cwd: PathBuf::from(cwd),
        transcript: transcript.path.clone(),
        block: None,
    })
}

/// Refuses `session` when a live Claude process holds it, naming the block
/// that recorded it when one did.
///
/// # Errors
///
/// Fails when `live` holds the session.
pub(crate) fn refuse_live(
    session: &SessionId,
    live: &HashSet<String>,
    block: Option<&BlockId>,
) -> Result<()> {
    if !live.contains(session.as_str()) {
        return Ok(());
    }
    match block {
        Some(block) => bail!(
            "session {session} already runs, in block {}; rawr started nothing",
            block.rex_id()
        ),
        None => bail!("session {session} already runs; rawr started nothing"),
    }
}

/// The pane rawr tries first, if any.
pub(crate) fn target(asked: &Asked, recorded: Option<&BlockId>) -> Option<BlockId> {
    match asked {
        Asked::Recorded => recorded.cloned(),
        Asked::Pane(block) => Some(block.clone()),
        Asked::Tab => None,
    }
}

/// The pid of the foreground process when it is the pane's own shell: a
/// shell that is the pane's first process, or whose only ancestor is that
/// first process when it is no shell, such as `login`. A shell that runs a
/// script, or that another program or shell started, is not.
pub(crate) fn own_shell(processes: &Processes) -> Option<u32> {
    let foreground = processes.foreground.as_ref()?;
    let child = processes.child.as_ref()?;
    if !SHELLS.contains(&foreground.name.as_str()) || foreground.script.is_some() {
        return None;
    }
    let first = foreground.pid == child.pid
        || matches!(
            processes.ancestors.as_deref(),
            Some([only]) if only.pid == child.pid && !SHELLS.contains(&child.name.as_str())
        );
    first.then_some(foreground.pid)
}

/// The line rawr pastes into a pane: the running binary's path, then
/// `resume --exec` and the session. `None` when the path holds a character
/// outside letters, digits and `/._+-`, which a shell could read as syntax.
pub(crate) fn command_line(exe: &Path, session: &SessionId) -> Option<String> {
    let path = exe.to_str()?;
    let plain = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '+' | '-'));
    plain.then(|| format!("{path} resume --exec {session}"))
}

/// Becomes `claude --resume <session>` in the session's folder: what the
/// line rawr pastes into a pane runs.
///
/// # Errors
///
/// Fails when the session is not found, a live process holds it, its folder
/// is gone, or `claude` cannot start.
pub(crate) fn exec(session: &SessionId) -> Result<Infallible> {
    let recorded = locate(&index::state_dir()?, &session::claude_dir()?, session)?;
    refuse_live(session, &session::live_sessions()?, recorded.block.as_ref())?;
    session::resume(session.as_str(), &recorded.cwd)
}

/// Resumes `session` where `asked` says, and reports where it went.
///
/// # Errors
///
/// Fails when the session is not found or already runs, its folder is gone,
/// the Rex server refuses a call, no Rex session can take a new tab, or
/// `claude` did not start in the pane rawr typed into.
pub(crate) fn run(session: &SessionId, asked: &Asked, focus: Focus) -> Result<Resumed> {
    let recorded = locate(&index::state_dir()?, &session::claude_dir()?, session)?;
    refuse_live(session, &session::live_sessions()?, recorded.block.as_ref())?;
    ensure!(
        recorded.cwd.is_dir(),
        "{} no longer exists",
        recorded.cwd.display()
    );
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let pane = match target(asked, recorded.block.as_ref()) {
        Some(block) => session_of(&mut client, &block)?.map(|home| (block, home)),
        None => None,
    };
    if let Some((block, home)) = &pane {
        let exe = env::current_exe().context("find the rawr binary")?;
        // Rex reports executables with symlinks resolved.
        let rawr = fs::canonicalize(&exe).with_context(|| format!("resolve {}", exe.display()))?;
        if let Some(line) = command_line(&exe, session)
            && type_into(&mut client, &home.id, &block.rex_id(), &line, &rawr)? == Typed::Resumed
        {
            return Ok(Resumed {
                session: session.to_string(),
                rex_session: home.id.clone(),
                block: block.rex_id(),
                into: Place::Pane,
            });
        }
    }
    let rex_session = match pane {
        Some((_, home)) => home.id,
        None => env::var("REX_SESSION").context(
            "no pane of the Rex server holds the session and REX_SESSION is not set, so rawr has no Rex session to open a tab in",
        )?,
    };
    open_tab(&mut client, session, &recorded, &rex_session, focus)
}

/// The Rex session that holds `block`, if any still does.
fn session_of(client: &mut Client, block: &BlockId) -> Result<Option<Session>> {
    for session in client.sessions()? {
        let blocks = match client.blocks(&session) {
            Ok(blocks) => blocks,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        if blocks
            .iter()
            .any(|listed| BlockId::try_new(&listed.id).is_ok_and(|id| id == *block))
        {
            return Ok(Some(session));
        }
    }
    Ok(None)
}

/// Whether rawr typed the resume into a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typed {
    /// `claude` now runs in the pane.
    Resumed,
    /// The pane's foreground is not its own shell, or changed between two
    /// reads; the resume takes a new tab.
    Declined,
}

/// Types `line` and Return into `block` after clearing its input line,
/// while its own shell is in the foreground, then waits for the rawr binary
/// at `rawr` that the line starts to become the agent (see
/// [`became_agent`]).
///
/// # Errors
///
/// Fails when the Rex server refuses a call, or the agent is not in the
/// pane's foreground within [`START`] after Return.
pub(crate) fn type_into(
    client: &mut Client,
    rex_session: &str,
    block: &str,
    line: &str,
    rawr: &Path,
) -> Result<Typed> {
    let Some(shell) = own_shell(&client.processes(rex_session, block)?) else {
        return Ok(Typed::Declined);
    };
    for input in [
        Input::Key(Key::CtrlE),
        Input::Key(Key::CtrlU),
        Input::Paste(line),
        Input::Key(Key::Enter),
    ] {
        if own_shell(&client.processes(rex_session, block)?) != Some(shell) {
            return Ok(Typed::Declined);
        }
        client.send_input(rex_session, block, input)?;
    }
    let until = Instant::now() + START;
    // The agent counts once two reads in a row find the same process, so the
    // shell's fork, which runs the shell's own binary only until its exec,
    // does not count.
    let mut seen = None;
    loop {
        let agent = agent_pid(&client.processes(rex_session, block)?, shell, rawr);
        if agent.is_some() && agent == seen {
            return Ok(Typed::Resumed);
        }
        seen = agent;
        if Instant::now() >= until {
            bail!(
                "rawr typed the resume into pane {block}, and the agent did not start there within {} seconds; input may be left in the pane",
                START.as_secs()
            );
        }
        thread::sleep(LOOK);
    }
}

/// The pid of the foreground when it is a child of the pane's own shell
/// `shell` whose executable is no longer the rawr binary at `rawr`: the
/// `--exec` process has become the agent, such as `claude` or `node`. A
/// failed exec ends that process and gives the shell back, which this never
/// accepts.
///
/// `ancestors` lists the nearest first, so its first entry is the
/// foreground's parent. Rex reports `path` with symlinks resolved, so
/// `rawr` is the canonical path of the running binary. On Linux, a binary
/// replaced while rawr runs resolves to a `(deleted)` path, which would let
/// rawr itself pass here; that window is an upgrade during one resume.
pub(crate) fn agent_pid(processes: &Processes, shell: u32, rawr: &Path) -> Option<u32> {
    let foreground = processes.foreground.as_ref()?;
    let parent = processes.ancestors.as_deref().and_then(<[_]>::first)?;
    let path = foreground.path.as_deref()?;
    (parent.pid == shell && Path::new(path) != rawr).then_some(foreground.pid)
}

/// Opens a tab in `rex_session` that runs `claude --resume <session>` in
/// the session's folder, without focus unless `focus` asks for it.
fn open_tab(
    client: &mut Client,
    session: &SessionId,
    recorded: &Recorded,
    rex_session: &str,
    focus: Focus,
) -> Result<Resumed> {
    let cwd = recorded
        .cwd
        .to_str()
        .with_context(|| format!("{} is not UTF-8", recorded.cwd.display()))?;
    let tab = client.open_tab(
        rex_session,
        &tab_label(recorded),
        cwd,
        &[
            "claude".to_owned(),
            "--resume".to_owned(),
            session.to_string(),
        ],
        false,
    )?;
    if focus == Focus::Show {
        let near = env::var("REX_SESSION").unwrap_or_else(|_| rex_session.to_owned());
        client.show_new_tab(&near, rex_session, &tab.window_id)?;
    }
    let block = tab.block_id.with_context(|| {
        format!(
            "Rex opened the tab {} with no block ID, so rawr cannot name the block the session runs in",
            tab.window_id
        )
    })?;
    Ok(Resumed {
        session: session.to_string(),
        rex_session: rex_session.to_owned(),
        block,
        into: Place::Tab,
    })
}

/// A new tab's label: the session's title, else its folder's name, at most
/// 128 characters as Rex allows.
fn tab_label(recorded: &Recorded) -> String {
    let title = session::transcript_title(&recorded.transcript)
        .map(|title| session::sanitize(&title))
        .filter(|title| !title.trim().is_empty())
        .or_else(|| {
            recorded
                .cwd
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "claude".to_owned());
    title.chars().take(128).collect()
}

#[cfg(test)]
mod tests;
