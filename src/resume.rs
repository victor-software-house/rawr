//! `rawr resume <session>`: resumes a Claude session by its ID with no
//! terminal. It resumes in the pane that recorded the session: typed into
//! its own shell when that waits at its prompt, or by the rawr window that
//! runs there, which replaces itself. A pane that runs another program, or
//! is gone, gets a new tab that takes no focus.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::convert::Infallible;
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};
use std::{env, error, fmt, fs, process, thread};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Serialize;

use crate::daemon::link;
use crate::index::{self, BlockId};
use crate::rex::{Client, Endpoint, Input, Key, Processes, Session, session_is_gone};
use crate::session::Agent;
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
    /// This pane only: a pane that takes neither the typing nor a rawr
    /// window's resume is an error, and no tab opens.
    PaneOnly(BlockId),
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
    /// In the pane: typed into its own shell, or started by the rawr window
    /// that ran there.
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

/// Finds `session` in the pane indexes under `state` and the transcripts
/// under `claude`'s `projects`.
///
/// The rule, in order:
///
/// 1. The newest index entry whose transcript file exists, with that entry's
///    folder and block.
/// 2. Else the transcript under `projects` that is named for the session, with
///    the folder the transcript names and the newest entry's block when an
///    index recorded the session, and no block when none did. A transcript that
///    names no folder takes the newest entry's folder.
/// 3. Else the newest entry, though its transcript is missing, so a command
///    that needs only the block, such as `rawr go`, still finds it.
///
/// A session recorded twice, once with its real transcript and once after a
/// resume in another folder with a path Claude Code never wrote, resolves
/// by the first step.
///
/// # Errors
///
/// Fails when an index cannot be read, or neither an index nor a transcript
/// records the session.
pub(crate) fn locate(state: &Path, claude: &Path, session: &SessionId) -> Result<Recorded> {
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
    let folder = session::transcript_cwd(&transcript.path).map(PathBuf::from);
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

/// Refuses `session` when a running Claude process has it open, naming the
/// block that recorded it when one did.
///
/// # Errors
///
/// Fails when `live` contains the session.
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
        Asked::Pane(block) | Asked::PaneOnly(block) => Some(block.clone()),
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

/// The pid of the pane's own shell when it is in the foreground of `block`
/// now, as [`own_shell`] reads it from what the Rex server reports.
///
/// # Errors
///
/// Fails when the Rex server refuses the call.
pub(crate) fn shell_at(client: &mut Client, rex_session: &str, block: &str) -> Result<Option<u32>> {
    Ok(own_shell(&client.processes(rex_session, block)?))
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
/// Fails when the session is not found, a running process has it open, its
/// folder is gone, or `claude` cannot start.
pub(crate) fn exec(session: &SessionId) -> Result<Infallible> {
    let state = index::state_dir()?;
    let recorded = locate(&state, &session::claude_dir()?, session)?;
    refuse_live(session, &session::live_sessions()?, recorded.block.as_ref())?;
    ensure!(
        recorded.cwd.is_dir(),
        "{} no longer exists",
        recorded.cwd.display()
    );
    // The pane's `rawr resume` waits for this pid to become the agent. Rex
    // sets REX_BLOCK in every pane; outside one, nothing waits.
    if let Some(block) = env::var("REX_BLOCK")
        .ok()
        .map(|raw| BlockId::try_new(&raw))
        .transpose()?
    {
        write_marker(&marker_path(&state, session, &block))?;
    }
    session::resume(session.as_str(), &recorded.cwd)
}

/// Resumes `session` where `asked` says, and reports where it went.
///
/// `near` is the Rex session of the caller: a new tab opens in it when no
/// pane of the Rex server has the session, and the app that shows the tab is
/// the one connected to it. The command line passes its own `REX_SESSION`, and
/// the daemon passes the session of the window that asked.
///
/// # Errors
///
/// Fails when the session is not found or already runs, its folder is gone,
/// the Rex server refuses a call, no Rex session can take a new tab, or
/// the agent did not take the pane rawr typed into.
pub(crate) fn run(
    session: &SessionId,
    asked: &Asked,
    focus: Focus,
    near: Option<&str>,
) -> Result<Resumed> {
    let state = index::state_dir()?;
    // Held until this call returns, through the wait for the agent.
    let _lock = lock_session(&state, session)?;
    let recorded = locate(&state, &session::claude_dir()?, session)?;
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
    let mut refusal = None;
    if let Some((block, home)) = &pane {
        let exe = env::current_exe().context("find the rawr binary")?;
        // Rex reports executables with symlinks resolved.
        let rawr = fs::canonicalize(&exe).with_context(|| format!("resolve {}", exe.display()))?;
        let tried = try_place(
            &mut client,
            (home, block),
            (session, &recorded),
            &state,
            (&exe, &rawr),
            |agent, marker| link::exec_in(&block.rex_id(), agent, marker),
        )?;
        match tried {
            Tried::Resumed(resumed) => return Ok(resumed),
            Tried::Refused(reason) => refusal = Some(reason.to_owned()),
        }
    } else if let Asked::PaneOnly(block) = asked {
        refusal = Some(format!("{} is in no Rex session", block.rex_id()));
    }
    if let (Asked::PaneOnly(_), Some(reason)) = (asked, refusal) {
        return Err(PaneOnlyRefused(reason).into());
    }
    let rex_session = tab_session(pane.map(|(_, home)| home), near)?;
    open_tab(&mut client, session, &recorded, &rex_session, (focus, near))
}

/// The Rex session a new tab opens in: the pane's own, else the caller's,
/// `near`. Nothing else names one, and the environment is not read.
///
/// # Errors
///
/// Fails when no pane has the session and the caller names no Rex session.
fn tab_session(home: Option<Session>, near: Option<&str>) -> Result<String> {
    match (home, near) {
        (Some(home), _) => Ok(home.id),
        (None, Some(near)) => Ok(near.to_owned()),
        (None, None) => bail!(
            "no pane of the Rex server has the session and no Rex session is known to open a tab in"
        ),
    }
}

/// A `Asked::PaneOnly` resume that the pane could not take, so rawr opened
/// no tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneOnlyRefused(String);

impl fmt::Display for PaneOnlyRefused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl error::Error for PaneOnlyRefused {}

/// What rawr did when it tried to resume in a pane.
#[derive(Debug, PartialEq, Eq)]
enum Tried {
    /// The agent took the pane.
    Resumed(Resumed),
    /// Nothing was typed and no window was asked, or the typing stopped; why.
    Refused(&'static str),
}

/// Resumes in `block`, a pane of `home`, and waits for the agent to take it:
/// by typing when the pane's own shell is in the foreground, else by asking
/// the rawr window that runs there, through `ask_window`, to replace itself.
/// `ask_window` is given the agent and the marker the window leaves its pid
/// in, and says whether a window took the request. `binaries` is the rawr
/// binary as the shell runs it, and as Rex reports it.
///
/// A pane that runs another program, with no rawr window, is refused.
///
/// # Errors
///
/// Fails when the Rex server refuses a call, `ask_window` fails, or the
/// agent did not take the pane.
fn try_place(
    client: &mut Client,
    pane: (&Session, &BlockId),
    resume: (&SessionId, &Recorded),
    state: &Path,
    binaries: (&Path, &Path),
    ask_window: impl FnOnce(&Agent, &Path) -> Result<bool>,
) -> Result<Tried> {
    let (home, block) = pane;
    let (session, recorded) = resume;
    if shell_at(client, &home.id, &block.rex_id())?.is_some() {
        return try_pane(client, home, block, session, state, binaries);
    }
    let marker = marker_path(state, session, block);
    remove_marker(&marker)?;
    if !ask_window(&window_agent(session, recorded)?, &marker)? {
        return Ok(Tried::Refused(
            "the pane runs a program that is neither its own shell nor a rawr window",
        ));
    }
    wait_for_agent(
        client,
        &home.id,
        &block.rex_id(),
        &marker,
        binaries.1,
        Via::Window,
    )?;
    Ok(Tried::Resumed(Resumed {
        session: session.to_string(),
        rex_session: home.id.clone(),
        block: block.rex_id(),
        into: Place::Pane,
    }))
}

/// The session as a window starts it: its folder, and its title as a new tab
/// would show it.
fn window_agent(session: &SessionId, recorded: &Recorded) -> Result<Agent> {
    let cwd = recorded
        .cwd
        .to_str()
        .with_context(|| format!("{} is not UTF-8", recorded.cwd.display()))?;
    Ok(Agent {
        session_id: session.to_string(),
        cwd: cwd.to_owned(),
        title: tab_label(recorded),
        idle: None,
        transcript: recorded.transcript.clone(),
    })
}

/// Types the resume into `block`, a pane of `home`, and waits for the agent
/// to take it. `paths` is the rawr binary as the shell runs it, and as Rex
/// reports it with symlinks resolved.
///
/// # Errors
///
/// Fails when the Rex server refuses a call, or the agent did not take the
/// pane rawr typed into.
fn try_pane(
    client: &mut Client,
    home: &Session,
    block: &BlockId,
    session: &SessionId,
    state: &Path,
    paths: (&Path, &Path),
) -> Result<Tried> {
    let (exe, rawr) = paths;
    let Some(line) = command_line(exe, session) else {
        return Ok(Tried::Refused(
            "the rawr binary's path has a character a shell could read as syntax",
        ));
    };
    let marker = marker_path(state, session, block);
    remove_marker(&marker)?;
    if type_into(client, &home.id, &block.rex_id(), &line)? != Typed::Sent {
        return Ok(Tried::Refused(
            "the pane's own shell left its prompt while rawr typed",
        ));
    }
    wait_for_agent(client, &home.id, &block.rex_id(), &marker, rawr, Via::Typed)?;
    Ok(Tried::Resumed(Resumed {
        session: session.to_string(),
        rex_session: home.id.clone(),
        block: block.rex_id(),
        into: Place::Pane,
    }))
}

/// The Rex session that holds `block`, if any still does.
pub(crate) fn session_of(client: &mut Client, block: &BlockId) -> Result<Option<Session>> {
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
    /// The line and Return went to the pane's own shell.
    Sent,
    /// The pane's foreground is not its own shell, or changed between two
    /// reads; the resume takes a new tab.
    Declined,
}

/// Types `line` and Return into `block` after clearing its input line,
/// while its own shell is in the foreground.
///
/// # Errors
///
/// Fails when the Rex server refuses a call.
pub(crate) fn type_into(
    client: &mut Client,
    rex_session: &str,
    block: &str,
    line: &str,
) -> Result<Typed> {
    let Some(shell) = shell_at(client, rex_session, block)? else {
        return Ok(Typed::Declined);
    };
    for input in [
        Input::Key(Key::CtrlE),
        Input::Key(Key::CtrlU),
        Input::Paste(line),
        Input::Key(Key::Enter),
    ] {
        if shell_at(client, rex_session, block)? != Some(shell) {
            return Ok(Typed::Declined);
        }
        client.send_input(rex_session, block, input)?;
    }
    Ok(Typed::Sent)
}

/// Takes the lock on `resume/<session>.lock` under the state folder
/// `state`, which one `rawr resume` of a session holds until it returns,
/// so a second one neither types into a pane nor opens a tab meanwhile.
/// The file stays; the lock ends with the returned file.
///
/// # Errors
///
/// Fails when another `rawr resume` holds the lock, or the file cannot be
/// opened.
pub(crate) fn lock_session(state: &Path, session: &SessionId) -> Result<File> {
    let dir = state.join("resume");
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{session}.lock"));
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => {
            bail!("a resume of session {session} is already running; rawr started nothing")
        }
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("lock {}", path.display()))
        }
    }
}

/// Where `rawr resume --exec` in the pane `block` leaves its pid for
/// `session`, under the state folder `state`, right before it becomes the
/// agent. The pane is in the name, so resumes of one session into two
/// panes do not share a marker.
pub(crate) fn marker_path(state: &Path, session: &SessionId, block: &BlockId) -> PathBuf {
    state
        .join("resume")
        .join(format!("{session}.{}.pid", block.as_str()))
}

/// Writes this process's pid to `marker` through a temporary file, so a
/// reader never sees a partial one.
pub(crate) fn write_marker(marker: &Path) -> Result<()> {
    let dir = marker.parent().context("the marker has no folder")?;
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let name = marker.file_name().context("the marker has no name")?;
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(".tmp");
    let temporary = dir.join(temporary);
    fs::write(&temporary, process::id().to_string())
        .with_context(|| format!("write {}", temporary.display()))?;
    fs::rename(&temporary, marker).with_context(|| format!("replace {}", marker.display()))
}

/// The pid in `marker`, or `None` when there is no marker yet.
fn read_marker(marker: &Path) -> Result<Option<u32>> {
    match fs::read_to_string(marker) {
        Ok(text) => text
            .trim()
            .parse()
            .map(Some)
            .with_context(|| format!("{} holds no pid", marker.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", marker.display())),
    }
}

/// Removes `marker` if it is there.
fn remove_marker(marker: &Path) -> Result<()> {
    match fs::remove_file(marker) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("remove {}", marker.display())),
    }
}

/// Whether the agent took the pane: `rawr resume --exec` left its pid in
/// the marker after every check passed, that pid is in the foreground, and
/// its executable is no longer the rawr binary at `rawr`, so the exec is
/// done. Exec keeps the pid, so a shim, `node` or a wrapper passes. The
/// shell's fork before its exec has no marker, and a refused `--exec`
/// writes none.
///
/// Rex reports `path` with symlinks resolved, so `rawr` is the canonical
/// path of the running binary. A child that a shell hook, such as zsh's
/// `preexec` or a fish event, starts has its own pid, so it never matches
/// the marker and cannot pass early.
pub(crate) fn confirmed(marker: Option<u32>, processes: &Processes, rawr: &Path) -> bool {
    let (Some(pid), Some(foreground)) = (marker, processes.foreground.as_ref()) else {
        return false;
    };
    foreground.pid == pid
        && foreground
            .path
            .as_deref()
            .is_some_and(|path| Path::new(path) != rawr)
}

/// How rawr asked the agent into a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    /// It typed the resume into the pane's own shell.
    Typed,
    /// It asked the rawr window that runs in the pane to replace itself.
    Window,
}

/// Waits up to [`START`] for the agent to take `block` (see [`confirmed`]),
/// then removes the marker, whether or not it came.
///
/// # Errors
///
/// Fails when the Rex server refuses a call, the marker cannot be read, or
/// the agent did not take the pane by the deadline: `--exec` refused, never
/// ran, or its exec failed, or the window's exec failed.
pub(crate) fn wait_for_agent(
    client: &mut Client,
    rex_session: &str,
    block: &str,
    marker: &Path,
    rawr: &Path,
    via: Via,
) -> Result<()> {
    let until = Instant::now() + START;
    let outcome = loop {
        let pid = match read_marker(marker) {
            Ok(pid) => pid,
            Err(error) => break Err(error),
        };
        let processes = match client.processes(rex_session, block) {
            Ok(processes) => processes,
            Err(error) => break Err(error),
        };
        if confirmed(pid, &processes, rawr) {
            break Ok(());
        }
        if Instant::now() >= until {
            break Err(match via {
                Via::Typed => anyhow!(
                    "rawr typed the resume into pane {block}, and the agent did not start there within {} seconds; input may be left in the pane",
                    START.as_secs()
                ),
                Via::Window => anyhow!(
                    "rawr asked the rawr window in pane {block} to resume, and the agent did not start there within {} seconds",
                    START.as_secs()
                ),
            });
        }
        thread::sleep(LOOK);
    };
    remove_marker(marker)?;
    outcome
}

/// Opens a tab in `rex_session` that runs `claude --resume <session>` in
/// the session's folder, without focus unless `focus` asks for it.
fn open_tab(
    client: &mut Client,
    session: &SessionId,
    recorded: &Recorded,
    rex_session: &str,
    show: (Focus, Option<&str>),
) -> Result<Resumed> {
    let (focus, near) = show;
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
        client.show_new_tab(near.unwrap_or(rex_session), rex_session, &tab.window_id)?;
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

pub(crate) mod all;
#[cfg(test)]
mod tests;
