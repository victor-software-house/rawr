# Proposal

## Why

After a Rex restart, the user brings each pane's agent back by hand, one `rawr resume <session>` at a time.
A tool that prunes Claude Code's session files has no way to learn which sessions the panes recorded without reading rawr's files itself.
`rawr status` prints plain text, so a pane that needs the user looks like every other row.

## What Changes

1. `rawr resume --all` resumes the newest session of every pane that has one, each in its own pane, and opens no tab.
2. `rawr status --sessions` prints every session in every pane index, newest first per pane, with its block ID and transcript path, from the state folder alone.
3. `rawr status` colours its status words and mutes the placeholder title.
4. The placeholder for a session with no title is `-`, one constant in the code.
5. `rawr.lua` gains the `sessions` argument of `rawr_status` and the `all` argument of `rawr_resume`, since it renders from the Clap command tree.

## Capabilities

### New Capabilities

- `resume-all-and-sessions`: `rawr resume --all`, `rawr status --sessions`, the colours of `rawr status`, and the placeholder title.

### Modified Capabilities

None.
[headless-resume][headless-resume] owns `rawr resume <session>` and the Rex actions; this change builds on both.

## Impact

1. Modules: `src/main.rs` (`resume --all`, `status --sessions`), new `src/resume/all.rs`, `src/resume.rs` (the foreground test, factored out), new `src/status/sessions.rs`, `src/status.rs` (the roles), `src/session.rs` (`UNTITLED`), `src/rex/module.rs` (the action list).
2. The placeholder constant replaces the literal in `src/catalog.rs` and in `src/app/`.
3. `AGENTS.md` rules 1 and 4.

[headless-resume]: ../2026-12-02-headless-resume/proposal.md
