//! Rex startup stand-in gate, shell init hook generation, and session
//! recording.

use std::{
    collections::HashSet,
    env,
    io::{self, IsTerminal, Write as _},
    path::Path,
    process,
};

use anyhow::{Context, Result};
use ctl_core::shell_init::{Hook, InitCommand};
use rawr_app::{self as app, Mode as AppMode};
use rawr_core::{
    config::Config,
    index::{self, BlockId, HookInput, PaneIndex},
    session::{self, Agent, Titles},
};
use rawr_rex::{Client, Endpoint, index as rex_index};

use crate::outcome::Outcome;

/// The pane this process runs in, from Rex's `REX_BLOCK`.
fn current_block() -> Result<Option<BlockId>> {
    env::var("REX_BLOCK").map_or_else(|_| Ok(None), |raw| BlockId::try_new(&raw).map(Some))
}

/// Adds the hook's session to this pane's index, drops the entries whose
/// transcript is gone, then drops the entries of panes the Rex server no
/// longer has. Outside Rex it does nothing, and reads no config.
pub(crate) fn record() -> Result<()> {
    let Some(block) = current_block()? else {
        return Ok(());
    };
    let config = Config::load()?;
    let input: HookInput =
        serde_json::from_reader(io::stdin().lock()).context("read the hook input on stdin")?;
    let dir = index::state_dir()?;
    let now = index::unix_now();
    let mut pane = PaneIndex::load(&dir, &block)?;
    pane.prune_missing(now);
    pane.add(input.into_entry(now), config.history.per_pane);
    pane.save(&dir, &block)?;
    rex_index::prune(&dir)
}

/// This pane's resumable sessions, newest first; none outside Rex.
fn pane_agents(live: &HashSet<String>) -> Result<Vec<Agent>> {
    let Some(block) = current_block()? else {
        return Ok(Vec::new());
    };
    let mut pane = PaneIndex::load(&index::state_dir()?, &block)?;
    pane.prune_missing(index::unix_now());
    Ok(session::resumable(
        pane.entries(),
        live,
        &mut Titles::default(),
    ))
}

/// Returns `(rex_session, rex_block)` when stderr is attached to a terminal
/// inside a Rex pane (and not an IDE integrated terminal).
fn startup_rex_pane() -> Option<(String, String)> {
    if !io::stderr().is_terminal() {
        return None;
    }
    let term_program = env::var("TERM_PROGRAM").ok();
    let rex_block = env::var("REX_BLOCK").ok();
    let rex_session = env::var("REX_SESSION").ok();
    let terminal_emulator = env::var("TERMINAL_EMULATOR").ok();
    let vscode_pid = env::var("VSCODE_PID").ok();
    let cursor_agent = env::var("CURSOR_AGENT").ok();
    let startup_env = StartupEnv {
        term_program: term_program.as_deref(),
        rex_block: rex_block.as_deref(),
        rex_session: rex_session.as_deref(),
        terminal_emulator: terminal_emulator.as_deref(),
        vscode_pid: vscode_pid.as_deref(),
        cursor_agent: cursor_agent.as_deref(),
    };
    let is_rex = in_rex_pane(&startup_env);
    is_rex.then(|| rex_session.zip(rex_block)).flatten()
}

/// Opens a stand-in on this pane's sessions when one of them can be resumed;
/// otherwise prints nothing and returns [`Outcome::Closed`], since a new
/// shell runs it in every pane.
pub(crate) fn startup() -> Result<Outcome> {
    let Some((rex_session, block)) = startup_rex_pane() else {
        return Ok(Outcome::Closed);
    };
    let agents = pane_agents(&session::live_sessions()?)?;
    // The pane, as Rex names its blocks, so the stand-in finds it in its list.
    match agents.first() {
        Some(newest) if pane_owns_current_process(&rex_session, &block) => {
            let title = stand_in_title(newest);
            open_app(None, &AppMode::StandIn { block, title })
        }
        Some(_) | None => Ok(Outcome::Closed),
    }
}

/// Opens this pane's stand-in for an explicit `rawr resume` with no session
/// argument, without applying the silent shell-hook Rex ownership gate.
pub(crate) fn resume_stand_in() -> Result<Outcome> {
    if !io::stderr().is_terminal() {
        let _ = writeln!(
            io::stderr(),
            "rawr needs a terminal; rawr resume <session> resumes without one"
        );
        return Ok(Outcome::Nothing);
    }
    let agents = pane_agents(&session::live_sessions()?)?;
    match agents.first().zip(env::var("REX_BLOCK").ok()) {
        Some((newest, block)) => {
            let title = stand_in_title(newest);
            open_app(None, &AppMode::StandIn { block, title })
        }
        None => Ok(Outcome::Closed),
    }
}

/// Environment markers checked before `rawr --startup` claims a terminal.
#[derive(Clone, Copy)]
pub(crate) struct StartupEnv<'a> {
    pub(crate) term_program: Option<&'a str>,
    pub(crate) rex_block: Option<&'a str>,
    pub(crate) rex_session: Option<&'a str>,
    pub(crate) terminal_emulator: Option<&'a str>,
    pub(crate) vscode_pid: Option<&'a str>,
    pub(crate) cursor_agent: Option<&'a str>,
}

/// Whether the environment positively identifies a Rex terminal pane, rather
/// than an IDE integrated terminal or GUI app that inherited `REX_BLOCK`.
pub(crate) fn in_rex_pane(env: &StartupEnv<'_>) -> bool {
    env.term_program
        .is_some_and(|program| program.eq_ignore_ascii_case("rex"))
        && env.rex_block.is_some_and(|value| !value.is_empty())
        && env.rex_session.is_some_and(|value| !value.is_empty())
        && env.terminal_emulator.is_none_or(str::is_empty)
        && env.vscode_pid.is_none_or(str::is_empty)
        && env.cursor_agent.is_none_or(str::is_empty)
}

/// Verifies with the Rex server that this process belongs to `block`'s
/// foreground PTY process tree, failing closed if Rex cannot confirm ownership.
fn pane_owns_current_process(rex_session: &str, block: &str) -> bool {
    Endpoint::from_environment()
        .and_then(|endpoint| Client::connect(&endpoint))
        .and_then(|mut client| client.processes(rex_session, block))
        .is_ok_and(|processes| {
            processes.owns_process(process::id(), session::foreground_process_group())
        })
}

/// Builds the guarded `rawr init <shell>` hook script through `ctl-core`.
///
/// Rex sets lowercase `TERM_PROGRAM=rex`, so the static shell guard compares
/// literally against `rex` (working across bash 3.2, zsh, and fish without
/// spawning a subshell); `in_rex_pane` additionally accepts any ASCII case
/// when `rawr --startup` is invoked directly.
pub(crate) fn init_script(command: &InitCommand) -> Result<Outcome> {
    let hook = Hook::command("rawr", ["--startup"])?
        .require_equals("TERM_PROGRAM", "rex")?
        .require_set("REX_BLOCK")?
        .require_set("REX_SESSION")?
        .require_unset("TERMINAL_EMULATOR")?
        .require_unset("VSCODE_PID")?
        .require_unset("CURSOR_AGENT")?;
    Ok(Outcome::Init(command.script(&hook)))
}

/// What a stand-in calls its pane: the title of the newest resumable
/// session, or its folder's name when the session is untitled.
pub(crate) fn stand_in_title(agent: &Agent) -> String {
    if !agent.title.is_empty() && agent.title != session::UNTITLED {
        return agent.title.clone();
    }
    Path::new(&agent.cwd).file_name().map_or_else(
        || agent.cwd.clone(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Opens the app in `mode`, and resumes the session the user chooses.
pub(crate) fn open_app(view: Option<u64>, mode: &AppMode) -> Result<Outcome> {
    if !io::stderr().is_terminal() {
        let _ = writeln!(
            io::stderr(),
            "rawr needs a terminal; rawr status --format json lists the panes"
        );
        return Ok(Outcome::Nothing);
    }
    match app::run(view, mode)? {
        Some(agent) => match agent.resume()? {},
        None => Ok(Outcome::Closed),
    }
}
