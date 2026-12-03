# Proposal

## Why

The rawr app does three things that have no command.
`g` shows a session's pane in the Rex app, the search box finds sessions, and the session panel lists what a session did.
A script, a Rex action or another agent can resume and list status from the command line, but it cannot do these three.
The operator asked that rawr's command line be the headless twin of the app: an app operation that reaches outside the window runs the same function from its key and from a command (operator, 2026-11-30).

## What Changes

1. `rawr go <session>` shows the pane that recorded the session in the Rex app, with the code the daemon runs for the app's `g` in a window with no floating hand-off.
   The output names the session, its Rex session and its block.
2. `rawr search <words>... [--pane <block>]` prints the sessions the app's search box finds, newest first, each with its title, folder and matched line.
   `--pane` ranks that pane's sessions first, as the app does for the selected pane.
3. `rawr show <session>` prints what the app's session panel shows, from the transcript facts the daemon serves.
   JSON carries every field, and the pretty view groups them as the panel does.
4. Each command takes a session ID as `resume::SessionId`, prints pretty output or JSON, and works with no rawr window open.
5. `rawr setup rex` renders a Rex action for each: `rawr_go`, `rawr_search` and `rawr_show`.
6. A match with no wildcard arm names, for each app `Action`, the command that does the same, so a new action does not compile until it is mapped.

## Capabilities

### New Capabilities

- `headless-app-operations`: the commands that do what the app's go-to, search and session panel do, and the map from each app action to its command.

### Modified Capabilities

None.
[headless-resume][headless-resume] gave the app's resume its command; this change gives the other three operations theirs.

## Impact

1. Modules: `src/go.rs`, `src/search.rs` and `src/show.rs` (new), `src/app/commands.rs` (the map), `src/daemon/actions.rs` (the shared go-to code moves to `go.rs`), `src/resume.rs` (`session_of` is crate-visible), `src/main.rs` (the commands), `src/rex/module.rs` (the actions).
2. `testdata/rex/rawr.golden.lua`, fixtures under `testdata/claude/`, and fake Rex scripts under `testdata/rex/`.
3. `AGENTS.md` rule 3, and the README command table.

[headless-resume]: ../2026-12-02-headless-resume/proposal.md
