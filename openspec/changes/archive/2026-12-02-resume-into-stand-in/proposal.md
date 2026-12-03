# Proposal

## Why

A resume opens a new tab while the session's own pane is still there showing rawr.
`rawr resume <session>` types into the recorded pane only when its shell waits at the prompt.
When the pane shows a rawr window, the stand-in that `rawr --startup` leaves after Claude exits or the app, it opens a new tab, and `rawr resume --all` skips the pane.
The app's `r` on a floating window always opens a tab.
The tab list grows with every resume.

## What Changes

1. One placement rule in `resume::run` serves `rawr resume`, `rawr resume --all`, the Rex action and the app: the target pane takes the resume by typing when its own shell waits at the prompt, or by the rawr window that runs in it, which replaces itself with `claude --resume`.
   A new tab opens only when the pane runs another program or is gone.
2. The daemon learns that a window runs in a pane from the pane each window names in its hello, and gains a request, `exec_in`, that tells that window to become the agent.
   `rawr resume` asks it over the daemon socket and starts no daemon.
3. After the window is told, `rawr resume` waits for the agent to take the pane, as it does after typing.
4. The app's `r` on a floating window no longer opens a tab itself: the daemon runs `resume::run` for the session's recorded pane and shows a failure as a notice.
   `r` on a tiled window still replaces its own window.
5. `rawr resume --all` resumes a pane that shows a rawr window and still opens no tab.

## Capabilities

### New Capabilities

- `resume-placement`: where a resume goes, for the command line, `--all`, the Rex action and the app.

### Modified Capabilities

None.
[headless-resume][headless-resume] and [resume-all-and-sessions][resume-all] own `rawr resume` and `--all`; this change builds on both, and their wording that a pane whose shell is not at its prompt is skipped or gets a tab narrows to a pane that runs another program.

## Impact

1. Modules: `src/resume.rs` (the placement), `src/resume/all.rs` (the checks of the shell and the binary path go), `src/daemon.rs`, `src/daemon/link.rs` and `src/daemon/server.rs` (the request), `src/daemon/actions.rs` (`resume_in_tab` goes), `src/app.rs` (the window writes its marker), `src/main.rs` (the help text).
2. `testdata/rex/rawr.golden.lua`, since the action's description is the help text.
3. `AGENTS.md` rules 1 and 4, and the README.

[headless-resume]: ../2026-12-02-headless-resume/proposal.md
[resume-all]: ../2026-12-02-resume-all-and-sessions/proposal.md
