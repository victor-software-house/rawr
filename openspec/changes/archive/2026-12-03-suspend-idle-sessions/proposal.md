# Proposal

## Why

Idle Claude Code sessions stay resident in Rex panes for days.
Each live session holds hundreds of megabytes of memory, and its child language servers can hold several gigabytes more.
A `rawr --startup` stand-in uses roughly 12 MiB and restores the exact session in place on demand.

Today the user has to find idle sessions by hand, kill each process, and launch `rawr --startup` in every pane.
[drain-and-restart][drain] winds down every session before a Rex server restart, not individual idle panes during normal work.

The user gains `rawr suspend` to replace idle Claude Code sessions in place with `rawr --startup` stand-ins, plus an optional `suspend.after` setting in `config.yaml` so `rawr daemon` reclaims idle panes automatically.

## What Changes

1. Add `rawr suspend <target>` to suspend one live Claude Code pane (by session ID or block ID) and replace it with a `rawr --startup` stand-in in the same pane.
2. Add `rawr suspend --idle <duration>` to suspend every live pane whose status is `Idle` or `Done`, has no working child record, and has had no user or assistant transcript message for at least `<duration>`.
3. Add `--wait` (wait for a busy pane to become idle before suspending), `--dry-run` (list candidates without stopping processes), and `--force` (suspend even when an unsent prompt draft is detected or the screen capture cannot be read).
4. Add an optional `suspend` section to `$XDG_CONFIG_HOME/rawr/config.yaml` (`suspend.after` disabled by default; `suspend.grace` defaulting to `5s`) so `rawr daemon` suspends idle panes automatically when configured.
5. Add a suspend action to the full `rawr` app so the user can suspend a highlighted pane from the panes list.

## Capabilities

### New Capabilities

- `suspend`: `rawr suspend`, process-group teardown with stand-in replacement, and optional `rawr daemon` idle auto-suspend.

### Modified Capabilities

None.

## Impact

1. New module `src/suspend.rs` (CLI command, candidate selection, idle-age check, process-group stop, and stand-in launch through `src/rex.rs`).
2. Updated modules: `src/main.rs` (command registration), `src/config.rs` (`Suspend` config table), `src/daemon.rs` and `src/daemon/server.rs` (auto-suspend timer and `PROTOCOL` bump if a client request is added), `src/app/commands.rs` and `src/app.rs` (app action).
3. `AGENTS.md`: extend rule 4 so `rawr suspend` may type `<running-binary> --startup` into a foreground shell once Claude Code exits and launch `<running-binary> --startup` as a fourth allowed program alongside `rawr daemon`, `claude`, and `open`.

[drain]: ../../drain-and-restart/proposal.md
