# Tasks

## 1. Config and transcript idle-age helper

- [x] 1.1 Add optional `Suspend` configuration (`after: Option<Duration>`, `grace: Duration` defaulting to `5s`) to `crates/rawr-core/src/config.rs` with `garde` validation (reject zero durations).
  Verify: unit tests in `crates/rawr-core/src/config/tests.rs` parse omitted `suspend`, `suspend.after: 24h`, `suspend.grace: 10s`, and reject `0s`.
- [x] 1.2 Add a tail reader that finds the timestamp of the newest `user` or `assistant` message in a Claude Code transcript JSONL, ignoring `system` and progress lines.
  Verify: unit tests in `crates/rawr-core/src/session/tests.rs` cover transcripts with trailing `system` and `progress` lines, 250 KiB payloads, and missing files.

## 2. Manual `rawr suspend` command

- [x] 2.1 Implement `crates/rawr-daemon/src/suspend.rs` and wire `rawr suspend [<target>] [--idle <duration>] [--wait] [--dry-run] [--force]` into `crates/rawr-cli/src/{cli,outcome,present,main}.rs` (`ctl-core` output support for plain and JSON modes).
  Verify: CLI parsing tests in `crates/rawr-cli/src/tests.rs` cover target, `--idle`, `--wait`, `--dry-run`, `--force`, and reject calling `rawr suspend` with neither target nor `--idle`.
- [x] 2.2 Implement safe process-group teardown, prompt-draft detection (via Rex VT screen capture `com.superlogical.terminal.format`, failing closed on read errors unless `--force` is set on `rawr suspend`), and stand-in hand-off via `rawr-rex`: verify an underlying shell exists, verify `Idle` or `Done` with no working child record, send `SIGTERM` then `SIGKILL` after `suspend.grace`, wait for foreground shell, and start `<running-binary> --startup`.
  Verify: process-group teardown tests in `crates/rawr-daemon/src/suspend/tests.rs` confirm child helpers exit, `SIGTERM`-ignoring processes escalate to `SIGKILL`, shared shell PGIDs are refused, and prompt-draft tests in `crates/rawr-rex/src/prompt/tests.rs` cover dim suggestions, drafts, and fail-closed captures.

## 3. Daemon auto-suspend and app action

- [x] 3.1 Add the periodic auto-suspend loop to `crates/rawr-daemon/src/server/suspend.rs`, active only when `config.suspend.after` is `Some`, skipping focused, busy, blocked, draft-bearing, and shell-less panes.
  Verify: unit tests in `crates/rawr-daemon/src/suspend/tests.rs` verify disabled-by-default config, focused-pane skip, busy/blocked skip, and eligible-pane selection.
- [x] 3.2 Add a suspend action to `crates/rawr-app/src/commands.rs`, `crates/rawr-app/src/state/`, and `crates/rawr-app/src/runner.rs` for suspending a live pane from the full app's panes list, applying the same prompt-draft check (failing closed on capture error and refusing with a notice unless the user confirms a forced suspend), bumping `PROTOCOL` to `2` in `crates/rawr-core/src/protocol.rs` and updating `crates/rawr-core/testdata/daemon/`.
  Verify: unit tests in `crates/rawr-app/src/state/tests.rs` cover draft refusal and confirmed force suspend, `crates/rawr-cli/src/tests/commands.rs` maps `Action::Suspend` to `suspend`, and `mise run verify` passes in CI.

## 4. Documentation

- [x] 4.1 Update `AGENTS.md` (extend rule 4's typing and started-programs allowlists for `<running-binary> --startup`) and `README.md` with `rawr suspend` and `config.yaml`'s `suspend` keys.
  Verify: `mise run verify` and `openspec validate --all --strict --no-interactive` pass in CI.
