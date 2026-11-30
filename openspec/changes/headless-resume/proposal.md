# Proposal

## Why

A resume needs a terminal and a pick in the stand-in or the app.
No script, agent or Rex action can resume a session by its ID, and `rawr status` prints no session ID to resume.

## What Changes

1. `rawr resume <session>` resumes a session with no terminal: into the pane that recorded it when a shell waits there, else in a new tab that takes no focus, and prints where it went.
2. Each `rawr status` row names its session ID and block ID.
3. `rawr.lua` holds one Rex action per command rawr lists, rendered from rawr's Clap command tree, so `rex do rawr_resume session=<id>` takes the arguments `rawr resume` takes and fails the same way.
4. `rawr setup rex` writes `rawr.lua` beside Rex's `init.lua` and adds `require("rawr")`.
5. rawr moves to ctl-core 0.8, whose input document fills a command from JSON on stdin.

## Capabilities

### New Capabilities

- `headless-resume`: `rawr resume <session>`, the IDs in `rawr status`, and the rendered Rex actions.

### Modified Capabilities

None.
[agent-launcher][agent-launcher] keeps the launcher, the guarded resume rules and the daemon that keeps `rawr.lua` current; it builds on the module this change adds.

## Impact

1. Modules: `src/main.rs` (`resume` and its arguments), new `src/resume.rs`, `src/status.rs` (the IDs), `src/rex/control.rs` (typing into a pane), new `src/rex/module.rs` (rendering `rawr.lua`), `src/setup.rs` (`setup rex`).
2. `Cargo.toml`: ctl-core 0.8 with `input-document`, `format-json` and `surface-model`.
3. `AGENTS.md` rules 3 and 4.

[agent-launcher]: ../agent-launcher/proposal.md
