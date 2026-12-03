//! Pane shell detection, synthetic command typing, session lock, and PID
//! marker confirmation.

use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, process, thread};

use anyhow::{Context, Result, anyhow, bail};
use rawr_core::index::BlockId;
use rawr_core::session::SessionId;
use rawr_rex::{Client, Input, Key, Processes};

/// The shells whose prompt rawr types into.
pub(crate) const SHELLS: [&str; 5] = ["bash", "zsh", "fish", "sh", "dash"];

/// Returns whether `name` names one of [`SHELLS`], normalizing a leading `-`
/// login-shell prefix.
pub(crate) fn is_shell_name(name: &str) -> bool {
    let stripped = name.strip_prefix('-').unwrap_or(name);
    SHELLS.contains(&stripped)
}

/// How long rawr waits for `claude` to take the pane after Return.
const START: Duration = Duration::from_secs(3);

/// How often rawr reads the pane's foreground while it waits.
const LOOK: Duration = Duration::from_millis(100);

/// Whether rawr typed the resume into a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typed {
    /// The line and Return went to the pane's own shell.
    Sent,
    /// The pane's foreground is not its own shell, or changed between two
    /// reads; the resume takes a new tab.
    Declined,
}

/// How rawr asked the agent into a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    /// It typed the resume into the pane's own shell.
    Typed,
    /// It asked the rawr window that runs in the pane to replace itself.
    Window,
}

/// The pid of the foreground process when it is the pane's own shell: a
/// shell that is the pane's first process, or whose only ancestor is that
/// first process when it is no shell, such as `login`. A shell that runs a
/// script, or that another program or shell started, is not.
pub(crate) fn own_shell(processes: &Processes) -> Option<u32> {
    let foreground = processes.foreground.as_ref()?;
    let child = processes.child.as_ref()?;
    if !is_shell_name(&foreground.name) || foreground.script.is_some() {
        return None;
    }
    let first = foreground.pid == child.pid
        || matches!(
            processes.ancestors.as_deref(),
            Some([only]) if only.pid == child.pid && !is_shell_name(&child.name)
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
///
/// # Errors
///
/// Fails when `marker` has no parent directory or file name, or when
/// creating, writing, or renaming the marker file fails.
pub fn write_marker(marker: &Path) -> Result<()> {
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
pub(super) fn read_marker(marker: &Path) -> Result<Option<u32>> {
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
pub(super) fn remove_marker(marker: &Path) -> Result<()> {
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
