# Tasks

## 1. Resume into the pane that shows rawr

- [x] 1.1 The placement rule in `resume::run`, the daemon request and the window's marker (decisions 1 to 3).
  Done when the scenarios of "A resume goes into the session's own pane", "The daemon tells the window in a pane to resume" and "The pane takes the agent before the resume reports" pass in CI.
  2026-11-30 UTC: [#74][pr-74] adds tests for a pane that shows a rawr window (told to exec, no tab), a pane that runs another program (refused), a shell at its prompt (typed, no window asked), the daemon's choice of window and the socket exchange; CI runs there.
- [x] 1.2 `--all` resumes a pane that shows a rawr window (decision 5).
  Done when the scenarios of "--all resumes a pane that shows a window" pass in CI.
  2026-11-30 UTC: [#74][pr-74] changes the `--all` tests to hand every pane to `resume`, with the binary path checked only where rawr types.
- [x] 1.3 The app's `r` on a floating window runs `resume::run` through the daemon, and `resume_in_tab` is gone (decision 4).
  Done when the scenarios of "The app resumes a floating window's session in its pane" pass in CI.
  2026-11-30 UTC: [#74][pr-74] tests the daemon's floating resume, which calls `resume::run` with the window's Rex session, and a fallback tab that shows in the app near that session.
- [x] 1.4 AGENTS.md rules 1 and 4, the README, the help text of `rawr resume` and the golden `rawr.lua`.
  Done when `mise run verify` passes in CI and `rg "resume_in_tab" src` finds nothing.
  2026-11-30 UTC: [#74][pr-74] updates the documents and the golden file; `rg "resume_in_tab" src` finds nothing there.

[pr-74]: https://github.com/victor-software-house/rawr/pull/74
