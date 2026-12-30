//! Safe foreground process-group teardown and stand-in launch for `rawr
//! suspend`.

use std::{
    path::Path,
    slice, thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use rawr_rex::{Client, Process, Processes};
use rustix::{
    io::Errno,
    process::{Pid, Signal, getpgid, kill_process_group},
};

use crate::resume::pane::{Typed, is_shell_name, own_shell, type_into};

/// Polling cadence while waiting for the foreground process group to exit.
const POLL: Duration = Duration::from_millis(100);

/// Maximum wait after `SIGKILL` for Rex to report the parent shell back in the
/// foreground.
const KILL_WAIT: Duration = Duration::from_secs(3);

/// Returns whether the pane's foreground process is Claude Code itself (either
/// the native `claude` binary or a JS runtime executing a Claude Code script),
/// rather than a child editor, pager, or unrelated script.
#[must_use]
pub fn is_claude_foreground(processes: &Processes) -> bool {
    processes.foreground.as_ref().is_some_and(|foreground| {
        foreground.name == "claude"
            || (matches!(foreground.name.as_str(), "node" | "bun" | "deno")
                && foreground.script.as_deref().is_some_and(|script| {
                    Path::new(script).components().any(|component| {
                        matches!(
                            component.as_os_str().to_str(),
                            Some("claude" | "claude-code" | "@anthropic-ai")
                        )
                    })
                }))
            || foreground.path.as_deref().is_some_and(|path| {
                Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name == "claude")
            })
    })
}

/// Returns the PID of the pane's own shell that `own_shell` will observe
/// once the foreground process exits, or `None` when the pane is already at
/// its shell prompt, has a nested shell between Claude and the pane's own
/// shell, or has no underlying shell (meaning stopping Claude would close the
/// pane).
#[must_use]
pub fn underlying_shell(processes: &Processes) -> Option<u32> {
    // Already sitting at the shell prompt; nothing to suspend.
    own_shell(processes).is_none().then_some(())?;
    let foreground = processes.foreground.as_ref()?;
    let child = processes.child.as_ref()?;
    let ancestors = processes.ancestors.as_deref().unwrap_or(&[]);
    let is_plain_shell = |proc: &Process| is_shell_name(&proc.name) && proc.script.is_none();

    let (shell, between) = if is_plain_shell(child) {
        let between = ancestors
            .strip_suffix(slice::from_ref(child))
            .unwrap_or(ancestors);
        Some((child, between))
    } else if !is_shell_name(&child.name) {
        // Non-shell first process such as `login`: the pane's own shell is its
        // immediate child, which sits just before `child` at the end of
        // `ancestors`.
        match ancestors {
            [rest @ .., shell, root] if root.pid == child.pid && is_plain_shell(shell) => {
                Some((shell, rest))
            }
            _ => None,
        }
    } else {
        None
    }?;

    // Refuse nested shells (such as `zsh -> bash -> claude`): when Claude
    // exits, `bash` would take the foreground and `own_shell` would never see
    // the pane's first shell return.
    (!between.iter().any(|proc| is_shell_name(&proc.name)) && shell.pid != foreground.pid)
        .then_some(shell.pid)
}

/// Builds the command line `<exe> --startup` to launch the stand-in in place,
/// returning `None` when `exe` contains characters a shell could interpret as
/// syntax.
#[must_use]
pub fn startup_command_line(exe: &Path) -> Option<String> {
    let path = exe.to_str()?;
    let plain = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '+' | '-'));
    plain.then(|| format!("{path} --startup"))
}

/// Sends `SIGTERM` to `foreground_pid`'s process group, waits up to `grace`
/// for `shell_returned` to report `true`, and escalates to `SIGKILL` if
/// survivors remain.
///
/// Refuses when `foreground_pid` shares a process group with `shell_pid` so
/// the underlying pane shell is never signalled.
///
/// # Errors
///
/// Fails when PIDs are invalid, the foreground process shares the shell's
/// process group, signalling fails, or the parent shell does not return.
pub fn stop_process_group(
    foreground_pid: u32,
    shell_pid: u32,
    grace: Duration,
    mut shell_returned: impl FnMut() -> Result<bool>,
) -> Result<()> {
    let fg = pid_from_u32(foreground_pid)?;
    let shell = pid_from_u32(shell_pid)?;
    let fg_pgid = getpgid(Some(fg))
        .with_context(|| format!("read process group of foreground pid {foreground_pid}"))?;
    let parent_pgid = getpgid(Some(shell))
        .with_context(|| format!("read process group of parent shell pid {shell_pid}"))?;
    if fg_pgid == parent_pgid {
        bail!(
            "foreground pid {foreground_pid} shares process group with parent shell {shell_pid}; refusing to signal it"
        );
    }
    send_group_signal(fg_pgid, Signal::TERM)?;
    if !wait_until_shell(&mut shell_returned, grace)? {
        send_group_signal(fg_pgid, Signal::KILL)?;
        ensure!(
            wait_until_shell(&mut shell_returned, KILL_WAIT)?,
            "parent shell did not return to foreground within {}s after SIGKILL",
            KILL_WAIT.as_secs()
        );
    }
    Ok(())
}

/// Types `<exe> --startup` into `block` once its own shell is in the
/// foreground.
///
/// # Errors
///
/// Fails when `exe` cannot be typed safely, Rex refuses the input call, or the
/// shell leaves its prompt while typing.
pub(crate) fn launch_stand_in(
    client: &mut Client,
    rex_session: &str,
    block: &str,
    exe: &Path,
) -> Result<()> {
    let line = startup_command_line(exe).ok_or_else(|| {
        anyhow!("the rawr binary path has a character a shell could read as syntax")
    })?;
    match type_into(client, rex_session, block, &line)? {
        Typed::Sent => Ok(()),
        Typed::Declined => bail!("pane {block}'s shell left its prompt before starting stand-in"),
    }
}

fn pid_from_u32(raw: u32) -> Result<Pid> {
    let signed = i32::try_from(raw).with_context(|| format!("pid {raw} out of range"))?;
    Pid::from_raw(signed).with_context(|| format!("invalid pid {raw}"))
}

fn send_group_signal(pgid: Pid, signal: Signal) -> Result<()> {
    match kill_process_group(pgid, signal) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(error) => Err(error).with_context(|| format!("send {signal:?} to process group")),
    }
}

fn wait_until_shell(
    shell_returned: &mut impl FnMut() -> Result<bool>,
    timeout: Duration,
) -> Result<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        match (shell_returned()?, Instant::now() >= deadline) {
            (true, _) => return Ok(true),
            (false, true) => return Ok(false),
            (false, false) => thread::sleep(POLL),
        }
    }
}
