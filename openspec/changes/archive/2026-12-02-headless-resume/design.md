# Design

## Context

`rawr resume` is planned in [agent-launcher][agent-launcher] as the stand-in's command, which needs a terminal.
The daemon already opens a tab that runs `claude --resume <id>` for the app ([actions.rs][actions]).
Rex runs an action `init.lua` defines with `rex.action` through `rex do <name> key=value`, checks each argument against the action's `args`, and prints what `run` returns ([actions][rex-actions]).
ctl-core 0.8 fills a command's arguments from a document with `--input` and `--input-format`, and Clap checks each value ([input document][input-document]).

## Rex behaviour this design relies on

A second Rex server, 0.1.0-preview.25 with its own state folder, socket and `init.lua`, ran a probe action on 2026-11-30.
Its `args` was `{ session = "string", fail = "boolean?", tags = "array?" }`, and `run` passed `rex.json.encode(args)` to `rex.exec` on stdin.

1. A good call exited 0 and printed the decoded result; `--json` printed it indented.
2. `error(message, 0)` in `run` made `rex do` exit 1 with `Error: <message>`.
3. An unknown name and a wrong type exited 2 before the action ran, naming the argument.
4. A missing required argument still ran the action.
5. `session.new_window` takes `focus: false`; `block.event` sends a `paste` or a `key` to a block; `com.superlogical.terminal.process` names a terminal's foreground process and its folder.

## Decisions

### 1. `rawr resume <session>` works with no terminal

`rawr resume` takes an optional session ID, `--pane <block>`, `--tab` and `--show`, and prints its result in ctl-core's formats.
Without a session ID, in a terminal, it is the stand-in.

1. The target is the pane `--pane` names, else the pane whose index records the session, else a new tab; `--tab` always opens a new tab.
2. A pane whose foreground process, as `com.superlogical.terminal.process` reports it, is the pane's own shell gets the command as a `paste` and Return as a `key` through `block.event`.
   The pane's own shell is a shell that runs no script and is the pane's first process, or whose only ancestor is that first process when it is no shell, such as `login`; a shell that runs a script, or that another program or shell started, is not.
   Right before each event, rawr reads the foreground process again and opens a new tab instead when it changed.
   It first clears the input line with Ctrl-E and Ctrl-U, so a half-typed line is not run with it.
   Before it types, rawr removes any marker left for the session and pane; `--exec`, once every check passes and right before its `exec`, writes its pid to `resume/<uuid>.<block>.pid` in rawr's state folder, with the pane from `REX_BLOCK`, so resumes of one session into two panes keep apart. After Return, rawr reads the marker and the foreground for up to 3 seconds and reports the pane once the foreground is the marked pid and its executable is no longer the rawr binary, since `exec` keeps the pid; a shim, `node` or a wrapper passes, while the shell's fork has no marker and a refused `--exec` writes none. It removes the marker either way; with no match by the deadline it fails, naming the pane and that input may be left in it.
   The reads narrow the window between a check and an event but cannot close it, since `block.event` cannot depend on the foreground.
   The pasted line is `<exe> resume --exec <uuid>`: the absolute path of the running rawr binary and a UUID Clap already checked, so no folder or other value reaches the shell, and the pane runs the same binary that chose it.
   A binary path with a character outside letters, digits and `/._+-` opens a new tab instead.
   `--exec`, a hidden flag, makes that process change into the session's folder and become `claude --resume <uuid>` by `exec`, as the stand-in does.
   Return goes as its own key, so a shell with bracketed paste runs nothing before it.
3. A pane that runs a program is never typed into; the resume opens a new tab instead.
4. A new tab is `session.new_window` with `focus: false` in the target pane's Rex session, else `REX_SESSION`, so the user's view does not move; `--show` brings it into view.
5. A session that a running agent has open is refused, naming its block.
   So is a second `rawr resume` of a session while one runs: each holds a lock on `resume/<uuid>.lock` in rawr's state folder until it returns.
6. The result names the session, the Rex session and block it runs in, and whether it went into a pane or a tab.
7. The command is `claude --resume <id>` in the session's folder; agent-launcher later makes it `rawr claude --resume <id>` with the recorded flags.

Known limits of the pane path: Ctrl-E and Ctrl-U are emacs-mode keys, so a half-typed line can survive vi-mode editing; a shell waiting on a continuation line, or running a builtin such as `read`, still counts as at its prompt.
Rex names no script for a shell that runs one, so a pane whose first process is `zsh script.sh` reads as the pane's own shell and can be typed into.

Each `rawr status` row also names its session ID and block ID, so a caller finds what to resume without a terminal.

Alternative: always open a new tab.
It lost: rawr brings an agent back into its own pane, and a restored pane is usually still open.

Alternative: close the pane and create a block with the command in its place.
It lost: the new block gets a new ID, and the pane's index file would no longer match it.

### 2. One declaration for the commands and the Rex actions

rawr's Clap command tree, which ctl-core's `App` runs, is the only declaration of what a command takes.
A list in rawr names the commands that are also Rex actions: `resume` and `status`.
The binary renders `rawr.lua` from that tree, `Cli::command()`, so the actions cannot drift from the commands.
The fixed Lua, the probe, `run` and the loop that registers each action, is the file `src/rex/rawr.lua`, beside the module that reads it; the binary writes only `bin` and the `actions` table above it.

1. Each listed command becomes one `rex.action` named `rawr_` and the command path joined by `_`, titled with the command's `about`.
2. Its `args` has one entry per argument the input document accepts, the long name or a positional's id, less ctl-core's output flags, which the action sets itself.
   An argument that takes no value is `boolean`, one that takes several values is `array`, any other is `string`, and one Clap does not require ends in `?`.
3. Its `run` calls `rex.exec` on the binary with the command path, `--input -`, `--input-format json` and `--format json`, with `rex.json.encode(args)` on stdin and `REX_SESSION` and `REX_BLOCK` set from `ctx`.
4. On success it returns the decoded stdout; on failure it raises the message of the JSON error ctl-core writes to stderr, so `rex do` exits 1 with it.
   The message carries the error's causes and one line per problem, since a refused document's message only counts its problems.
5. Clap checks every value and every required argument, so the action and the command refuse the same input.
   Rex checks only names and types first.
6. The file is never committed: `rawr setup rex` writes it beside `init.lua` and adds `require("rawr")`.
   A test renders it and checks each action's arguments against the Clap command.

Alternative: write the Lua by hand.
It lost: every change to a command would need a second edit, and nothing would catch a missed one.

Alternative: render from ctl-core's `Surface`.
It lost: `SurfaceArgument` does not say whether an argument takes several values, and the Clap tree it is built from does.

## Repository rules that change

1. Rule 3: `rawr resume <session>` runs with no terminal and writes its result to stdout.
2. Rule 4: a resume asked for by session ID, from the command line or a Rex action, is the user's choice.

[agent-launcher]: ../../agent-launcher/design.md
[actions]: ../../../../crates/rawr-daemon/src/actions.rs
[rex-actions]: https://www.superlogical.com/rex/docs/customize/actions
[input-document]: https://github.com/victor-software-house/ctl-core/tree/main/openspec/changes/input-document
