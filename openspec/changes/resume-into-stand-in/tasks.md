# Tasks

## 1. Resume into the pane that shows rawr

- [ ] 1.1 The placement rule in `resume::run`, the daemon request and the window's marker (decisions 1 to 3).
  Done when the scenarios of "A resume goes into the session's own pane", "The daemon tells the window in a pane to resume" and "The pane takes the agent before the resume reports" pass in CI.
- [ ] 1.2 `--all` resumes a pane that shows a rawr window (decision 5).
  Done when the scenarios of "--all resumes a pane that shows a window" pass in CI.
- [ ] 1.3 The app's `r` on a floating window runs `resume::run` through the daemon, and `resume_in_tab` is gone (decision 4).
  Done when the scenarios of "The app resumes a floating window's session in its pane" pass in CI.
- [ ] 1.4 AGENTS.md rules 1 and 4, the README, the help text of `rawr resume` and the golden `rawr.lua`.
  Done when `mise run verify` passes in CI and `rg "resume_in_tab" src` finds nothing.
