# Tasks

## 1. Check Rex on macOS

- [x] 1.1 Start a second Rex server 0.1.0-preview.25 or later with its own `--state-dir` and socket, unset `REX_SERVER`, pass `-S <socket>` on every command, and confirm `rex -S <socket> whoami` names it before any stop or restart.
  Repeat probe points 1 to 4 of the design there.
  Done when the results are recorded under this task.
  2026-11-29 UTC: a second server, 0.1.0-preview.25 from Rex.app build 2181, ran with its own state folder, socket, `init.lua` and home folder; every command passed `-S` and named it in `whoami` first.
  A copy of `sleep` named `claude` reported each record through OSC 7577.
  Point 1 held: `resume.trust.claude` set to `false` gave `no_rule`, and a restart left a shell with no resume in the log; with the built-in rule, a restart logged `resuming saved program` and ran the command through the login shell.
  Point 2 held: under `time` the record was `wrapped`, and a shell script reporting for itself was `program_differs`.
  Point 3 held: a process orphaned into its own session got no record.
  Point 4 held: a killed owner's record was gone 2.1 to 2.8 seconds later.
  Design points 7 to 10 record what the probe found besides.
- [ ] 1.2 Run a real Claude Code session under `rawr claude` on that server and restart it.
  Done when the restored pane shows the stand-in and no `claude` process runs.

## 2. Launcher

- [ ] 2.1 `rawr <agent>`: launch record with the process ID, `exec`, and `rawr record` joining the launch only from the hook of that process or of a child it started, walking up through the nearest shell at most, and recording the session as nested on an ancestor that runs the agent's own program (executable, or script under its interpreter), names another agent, or holds a session from another live agent process.
  Done when the launcher tests pass in CI.
- [ ] 2.2 The Claude Code adapter.
  Done when the adapter tests pass in CI.

## 3. Resume

- [ ] 3.1 `rawr resume`, with `--startup` as a hidden alias, and resumes through the launcher.
  Done when the scenarios of "rawr resume opens the stand-in" and "A resume brings back the launch flags" pass in CI.

## 4. Rex module

- [ ] 4.1 The guarded rules in `rawr.lua`, whose actions [headless-resume](../archive/2026-12-02-headless-resume/tasks.md) renders, and the daemon keeping it current.
  Done when the scenarios of "Rex resumes no supported agent itself" and "The daemon keeps rawr.lua current" pass.

## 5. Shell line

- [ ] 5.1 The agent functions, after ctl-core's `shell_init` renders functions.
  Done when the agent-function scenarios in install-and-shells pass in CI for bash, zsh and fish.
