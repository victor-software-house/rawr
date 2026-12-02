# Tasks

## 1. Config and transcript idle-age helper

- [ ] 1.1 Add optional `Suspend` configuration (`after: Option<Duration>`, `grace: Duration` defaulting to `5s`) to `src/config.rs` with `garde` validation (reject zero durations).
  Verify: unit tests in `src/config.rs` parse omitted `suspend`, `suspend.after: 24h`, `suspend.grace: 5s`, and reject `0s`.
- [ ] 1.2 Add a tail reader that finds the timestamp of the newest `user` or `assistant` message in a Claude Code transcript JSONL, ignoring `system` and progress lines.
  Verify: unit tests in `src/suspend.rs` cover transcripts with trailing `system` lines, multi-megabyte tool results, and missing files.

## 2. Manual `rawr suspend` command

- [ ] 2.1 Implement `src/suspend.rs` and wire `rawr suspend [<target>] [--idle <duration>] [--wait] [--dry-run] [--force]` into `src/main.rs` (`ctl-core` output support for plain and JSON modes).
  Verify: CLI parsing tests cover target, `--idle`, `--wait`, `--dry-run`, `--force`, and reject calling `rawr suspend` with neither target nor `--idle`.
- [ ] 2.2 Implement safe process-group teardown, prompt-draft detection (via Rex screen capture, failing closed on read errors unless `--force` is set on `rawr suspend`), and stand-in hand-off via `src/rex.rs`: verify an underlying shell exists, verify `Idle` or `Done` with no working child record, send `SIGTERM` then `SIGKILL` after `suspend.grace`, wait for foreground shell, and start `<running-binary> --startup`.
  Verify: integration test with a fake process group in a PTY confirms child helpers exit, parent shell stays alive, prompt drafts in `Idle` or `Done` panes are skipped unless `--force` is passed, and `rawr --startup` launches in place.

## 3. Daemon auto-suspend and app action

- [ ] 3.1 Add the periodic auto-suspend loop to `src/daemon/server.rs`, active only when `config.suspend.after` is `Some`, skipping focused, busy, blocked, draft-bearing, and shell-less panes.
  Verify: daemon unit tests verify disabled-by-default behavior, focused-pane skip, prompt-draft skip, and eligible-pane suspension.
- [ ] 3.2 Add a suspend action to `src/app/commands.rs` and `src/app.rs` for suspending a live pane from the full app's panes list, applying the same prompt-draft check (failing closed on capture error and refusing with a notice unless the user confirms a forced suspend), and bumping `PROTOCOL` in `src/daemon.rs` and updating `testdata/daemon/` if a new daemon message is added.
  Verify: unit tests cover draft refusal and confirmed force suspend in the app action, and `mise run verify` passes in CI, including the daemon protocol shape tests.

## 4. Documentation

- [ ] 4.1 Update `AGENTS.md` (extend rule 4's typing and started-programs allowlists for `<running-binary> --startup`) and `README.md` with `rawr suspend` and `config.yaml`'s `suspend` keys.
  Verify: `mise run verify` and `openspec validate suspend-idle-sessions --strict` pass in CI.
