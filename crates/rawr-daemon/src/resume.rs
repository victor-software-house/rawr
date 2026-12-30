//! `rawr resume <session>`: resumes a Claude session by its ID with no
//! terminal. It resumes in the pane that recorded the session: typed into
//! its own shell when that waits at its prompt, or by the rawr window that
//! runs there, which replaces itself. A pane that runs another program, or
//! is gone, gets a new tab that takes no focus.

pub mod all;
pub(crate) mod pane;

use std::{collections::HashSet, convert::Infallible, env, error::Error, fmt, fs, path::Path};

use anyhow::{Context, Result, bail, ensure};
pub use pane::write_marker;
use pane::{
    Typed, Via, command_line, lock_session, marker_path, remove_marker, shell_at, type_into,
    wait_for_agent,
};
#[cfg(test)]
use pane::{confirmed, own_shell, read_marker};
pub use rawr_core::session::{ParseSessionIdError, Recorded, SessionId, locate};
use rawr_core::{
    index::{self, BlockId},
    session::{self, Agent},
};
use rawr_rex::{Client, Endpoint, Session, TabFocus};
use serde::Serialize;

use crate::link;

/// Where the user asked for the resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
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
pub enum Focus {
    /// The user's view stays where it is.
    Keep,
    /// The Rex app shows the new tab.
    Show,
}

/// Where a resume went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Typed into the pane's own shell, or run by the rawr window there.
    Pane,
    /// Started in a new Rex tab.
    Tab,
}

/// The outcome of resuming a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resumed {
    /// Canonical UUID of the resumed Claude session.
    pub session: String,
    /// Rex session identifier hosting the resumed pane or tab.
    pub rex_session: String,
    /// Rex block identifier where the session resumed.
    pub block: String,
    /// Whether the session resumed in an existing pane or a new tab.
    pub into: Place,
}

impl Resumed {
    /// The one line `rawr resume` prints.
    #[must_use]
    pub fn line(&self) -> String {
        match self.into {
            Place::Pane => format!("Resumed {} in pane {}", self.session, self.block),
            Place::Tab => format!("Resumed {} in a new tab, {}", self.session, self.block),
        }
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

/// The pane to try before opening a new tab, if any.
pub(crate) fn target(asked: &Asked, recorded: Option<&BlockId>) -> Option<BlockId> {
    match asked {
        Asked::Recorded => recorded.cloned(),
        Asked::Pane(block) | Asked::PaneOnly(block) => Some(block.clone()),
        Asked::Tab => None,
    }
}

/// Becomes `claude --resume <session>` in the session's folder: what the
/// line rawr pastes into a pane runs.
///
/// # Errors
///
/// Fails when the session is not found, a running process has it open, its
/// folder is gone, or `claude` cannot start.
pub fn exec(session: &SessionId) -> Result<Infallible> {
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
pub fn run(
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
        Some(block) => client.session_of(&block)?.map(|home| (block, home)),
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
pub struct PaneOnlyRefused(String);

impl fmt::Display for PaneOnlyRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PaneOnlyRefused {}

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
    if ask_window(&window_agent(session, recorded)?, &marker)? {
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
    } else {
        Ok(Tried::Refused(
            "the pane runs a program that is neither its own shell nor a rawr window",
        ))
    }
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
    match type_into(client, &home.id, &block.rex_id(), &line)? {
        Typed::Sent => {
            wait_for_agent(client, &home.id, &block.rex_id(), &marker, rawr, Via::Typed)?;
            Ok(Tried::Resumed(Resumed {
                session: session.to_string(),
                rex_session: home.id.clone(),
                block: block.rex_id(),
                into: Place::Pane,
            }))
        }
        Typed::Declined => Ok(Tried::Refused(
            "the pane's own shell left its prompt while rawr typed",
        )),
    }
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
        TabFocus::Background,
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

#[cfg(test)]
mod tests;
