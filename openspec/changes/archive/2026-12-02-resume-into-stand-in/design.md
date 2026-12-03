# Design

## Context

[headless-resume][headless-resume] added `rawr resume <session>`, which types a resume into the recorded pane while its own shell is in the foreground, and otherwise opens a tab ([resume.rs][resume]).
[resume-all-and-sessions][resume-all] added `--all`, which skips a pane whose shell is not in the foreground.
The app's `r` on a tiled window replaces the window itself, and on a floating window opens a tab through the daemon ([actions.rs][actions]).
Each window tells the daemon, in its hello, which Rex pane it runs in ([link.rs][link]).

## Decisions

### 1. One placement rule in `resume::run`

For the target pane, the recorded one or the one `--pane` names (operator, 2026-11-30):

1. Its own shell waits at the prompt: rawr types the resume, as before.
2. A rawr window runs in it: that window replaces itself with `claude --resume` in the pane, as the app's own `r` does on a tiled window.
3. It runs another program, or is gone: a new tab, as before.
   With `Asked::PaneOnly`, which `--all` uses, the pane is skipped with the reason.

The CLI, `--all`, the Rex action and the app all call `resume::run`, so the rule has one home.
`--all` loses its own check of the shell, since `run` now decides what a pane can take; its checks of the live session and the folder stay.
The binary path matters only where rawr types a line into a shell, so `run` checks it there, and a pane that shows a window resumes whatever the path (operator, 2026-11-30).

Alternative: let each caller decide.
It lost: the four callers would drift, which is how the stand-in case went unhandled.

### 2. The daemon knows each window's pane

`ToDaemon::ExecIn { block, agent, marker }` asks the daemon to tell the window whose `here.block` is `block`.
The daemon sends that window `FromDaemon::Exec { agent, marker }` and answers the asker with `FromDaemon::Execed { sent }`: true when a window took the request, false when none runs there.
When two windows name the pane, the newest connection is told.

`rawr resume` connects to the daemon socket from `link.rs`, with the same framing and build check as a window, sends a hello that names no pane, sends the request, skips the panes and the link the daemon sends first, and reads one answer.
It never starts a daemon: with none running, or one that runs another binary, no window of this build can be there, so the rule falls through to a tab.
A hello that named the asker's own pane would make the asker a window of that pane, so the hello carries none.

Alternative: find the window through Rex's process list alone.
It lost: Rex shows a process named rawr, not whether it is a window that can replace itself, and the daemon already has the answer.

### 3. Confirm the agent took the pane

`Exec` carries the marker path.
The window writes its pid there before it replaces itself, as `rawr resume --exec` does, and `rawr resume` waits with `wait_for_agent` until that pid is the pane's foreground and no longer the rawr binary.
A window that cannot write the marker shows a notice and does not exec, so both sides report the failure.
The app's own `r` on a tiled window sends no marker.
The result and the `--all` rows are then as accurate as after typing (operator, 2026-11-30).

Alternative: report success once the daemon sent the message.
It lost: a window that failed to start `claude` would still count as resumed.

### 4. The app asks the daemon, which runs `resume::run`

On `r` in a floating window, the daemon runs `resume::run` with `Asked::Recorded` and `Focus::Show`, and sends a failure to the window as a notice.
On a tiled window the daemon answers `Exec` with no marker, and the window replaces itself.
`actions::resume_in_tab` has no caller left and goes, and so does the `session` field of `ToDaemon::Resume`, which named the Rex session for that tab (operator, 2026-11-30).

`resume::run` takes the Rex session of the caller as `near`: a fallback tab opens in it when no pane has the session, and the app connected to it shows the tab.
The command line passes its own `REX_SESSION`, and the daemon passes the session of the window that asked.
No path reads `REX_SESSION` from the daemon's environment, which is that of whichever window started it (operator, 2026-11-30).
`link::spawn` also removes `REX_SESSION` and `REX_BLOCK` from the environment of the daemon it starts, since the daemon belongs to no pane.
A window with no pane floats nowhere, so the daemon answers it `exec` and `run` never gets a missing session; `run` itself fails with a plain error when no pane has the session and the caller names none.

Alternative: keep `resume_in_tab` for the floating case.
It lost: it always opens a tab, which is the bug.

### 5. `--all` resumes a pane that shows a window

`--all` calls `run` for each pane with `Asked::PaneOnly`, so a stand-in pane resumes through decision 1.2 and a pane that runs another program is skipped, never given a tab (operator, 2026-11-30).

## Repository rules that change

1. Rule 1: a window that the daemon tells to resume writes the marker.
2. Rule 4: a pane that shows a rawr window gets no typing and no tab; only a pane that runs another program, or is gone, gets a tab.

[headless-resume]: ../2026-12-02-headless-resume/design.md
[resume-all]: ../2026-12-02-resume-all-and-sessions/design.md
[resume]: ../../../../crates/rawr-daemon/src/resume.rs
[actions]: ../../../../crates/rawr-daemon/src/actions.rs
[link]: ../../../../crates/rawr-daemon/src/link.rs
