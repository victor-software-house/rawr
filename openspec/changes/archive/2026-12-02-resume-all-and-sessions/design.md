# Design

## Context

[headless-resume][headless-resume] added `rawr resume <session>`, which types a resume into the pane that recorded the session while that pane's own shell is in the foreground, and otherwise opens a tab ([resume.rs][resume]).
`rawr status` builds its table from ctl-core's `Text` spans, and each span has a `Role` that the renderer colours and that piped and JSON output drop ([status.rs][status]).

## Decisions

### 1. `rawr resume --all` goes through every pane and opens no tab

`--all` takes no session ID and conflicts with `session`, `--pane`, `--tab`, `--exec` and `--show`.

1. For each terminal block the Rex server lists, in the server's order, whose pane index lists a session, it takes the newest session.
2. It skips the pane, and types nothing, in this order, when:
   - a running Claude has the session open;
   - the session's folder is gone;
   - the running binary's path has a character `rawr resume` cannot paste;
   - the pane's own shell is not in the foreground.
3. Otherwise it calls `resume::run` with `Asked::PaneOnly(block)` and `Focus::Keep`.
   `PaneOnly` is `Pane` that fails instead of opening a tab.
   The foreground test is the one `resume` types behind: `shell_at`, which `type_into` also calls, so the two cannot differ.
4. A session that is newest in two panes resumes once: the run keeps the sessions it resumed, and the second pane is skipped with the reason `resumed in another pane by this run`.
5. A block ID that is no block ID is skipped, as `session_of` skips it.
   A pane index that cannot be read is a `failed` row with the error and no session, so one corrupt file does not stop the panes after it.
6. One pane's failure is reported and the others go on.
   The output is a list of rows, each with the session, the block, an outcome of `resumed`, `skipped` or `failed`, and a reason for the last two.
   Like `rawr status`, the list sits under a `panes` key in the JSON.
   The command exits non-zero when any row failed.
7. `resume::run` reads the foreground again before each key it types.
   With `PaneOnly`, a shell that left its prompt after the check makes `run` fail with a `PaneOnlyRefused` error, and `--all` reports the row as `skipped` with that reason.
   Keys sent before the shell left, such as Ctrl-E, stay in the pane.

Alternative: open a tab for a pane that cannot take typing.
It lost: a restart brings back many panes, and a tab for each would flood the user's view.

Alternative: type into every pane without checking, as `--pane` does.
It lost: a pane that runs a program would receive a command line.

### 2. `rawr status --sessions` is the contract for tools that read the index

`rawr status --sessions` prints one row for each session in each pane index file: the session ID, the block ID and the transcript path.
Panes come in block ID order and each pane's sessions newest first, as the file stores them.
It reads the state folder and calls no Rex server, so it works while Rex is down.
A tool that prunes Claude Code's session files calls it, so it never reads the index format itself.

Alternative: let the tool read the JSON files.
It lost: rawr owns the format, and a reader outside rawr would break when it changes.

### 3. `rawr status` colours by role

The status word and the placeholder title are `Text` spans with a role, and the renderer decides the colour:

| Cell | Role |
|:--|:--|
| Working | `Success` |
| Needs permission, Needs an answer, Needs login, Needs input | `Warning` |
| Failed | `Error` |
| Done | `Value` |
| Idle, Stopped | `Muted` |
| Title `-` | `Muted` |

Piped and JSON output carry no colour, as ctl-core already decides.

### 4. One placeholder constant

`session::UNTITLED` is `-`, a single hyphen, which a table cell and an app list show muted or as a plain dash.
Every producer and every comparison uses it, so no code matches a literal.

### 5. The Rex actions follow the Clap tree

[headless-resume][headless-resume-design] renders `rawr.lua` from the command tree, so `rawr_status` declares `sessions` as an optional boolean, and `rawr_resume` declares `all` as an optional boolean.
No Lua changes.
`rex do rawr_resume all=true` runs `rawr resume --all`.
A command that exits non-zero with its result on stdout, as `resume --all` does when a pane failed, leaves stderr empty, so `run` raises stdout as the error message and the rows reach the caller.

## Repository rules that change

1. Rule 1: `rawr status --sessions` is how a tool outside rawr reads the pane index.
2. Rule 4: `rawr resume --all`, asked for from the command line or a Rex action, is the user's choice.

[headless-resume]: ../2026-12-02-headless-resume/design.md
[headless-resume-design]: ../2026-12-02-headless-resume/design.md#2-one-declaration-for-the-commands-and-the-rex-actions
[resume]: ../../../../crates/rawr-daemon/src/resume.rs
[status]: ../../../../crates/rawr-rex/src/status.rs
