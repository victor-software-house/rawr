## ADDED Requirements

### Requirement: The launcher records the exact launch

`rawr <agent> [args]` SHALL write the pane's launch record with the agent, its own process ID, its folder and its arguments, and SHALL replace itself with the agent.

#### Scenario: Claude Code with flags

- **WHEN** the user runs `rawr claude --model opus` in Rex block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e` in `/home/ada/code/shop`
- **THEN** that block's index file holds a launch record with agent `claude`, folder `/home/ada/code/shop` and arguments `--model opus`, and the process becomes `claude --model opus`

#### Scenario: The session joins the launch

- **WHEN** Claude Code's session hook, whose parent is the recorded process, runs `rawr record` for session `0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10`
- **THEN** the launch record holds that session

#### Scenario: The hook runs through a shell

- **WHEN** Claude Code runs the hook as `sh -c 'rawr record; true'`, so `rawr record`'s parent is `sh`
- **THEN** `rawr record` walks up to the `claude` process and the launch record holds the session

#### Scenario: The agent runs under a wrapper

- **WHEN** `claude` on `PATH` is a wrapper that keeps the launcher's process ID and starts Claude Code as its child, and Claude Code's hook runs `rawr record`
- **THEN** `rawr record` matches the wrapper, the parent of the `claude` process, and the launch record holds the session

#### Scenario: The wrapper is a shell script

- **WHEN** `claude` on `PATH` is a `#!/bin/sh` script that runs Claude Code as its child, and Claude Code's hook runs `rawr record`
- **THEN** `rawr record` checks the script's shell process, which keeps the launcher's process ID, and the launch record holds the session

#### Scenario: A nested agent

- **WHEN** a script inside that Claude Code starts another `claude`, whose hook runs `rawr record` for session `5a1e9c3b-7f20-4d6a-b8e4-2c9d0f1a3e57`
- **THEN** the launch record keeps its first session, and the nested session gets a record of its own

#### Scenario: An agent starts another with no shell between

- **WHEN** that Claude Code starts another `claude` directly as its child, whose hook runs `rawr record`
- **THEN** the walk matches the outer `claude`, which runs the same executable as the new agent, so the launch record keeps its first session and the new session is recorded as nested

#### Scenario: The outer agent's hook has not run

- **WHEN** an outer `claude` started by `rawr claude` has recorded no session yet, or its hook is turned off, and it starts another `claude` whose hook runs `rawr record`
- **THEN** the new session is recorded as nested, because the matched ancestor runs the same executable, and the launch record holds no session from it

#### Scenario: A wrapper restarts the agent

- **WHEN** a wrapper started by `rawr claude` starts Claude Code again after it exited, and the new process's hook runs `rawr record`
- **THEN** the session joins the launch record, because the session already there belongs to a process that no longer runs

#### Scenario: Another agent's launch

- **WHEN** a session of `claude`, started from inside a `rawr codex` launch with no shell between, runs `rawr record`
- **THEN** the session is recorded as nested, because the launch record names `codex`

### Requirement: A resume brings back the launch flags

A resume from the stand-in or the app SHALL run `rawr <agent>` with the adapter's resume arguments and the recorded flags, and SHALL drop a positional prompt and the flags that pick a session.

#### Scenario: Resume with a model flag

- **WHEN** the user picks session `0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10`, launched with `--model opus`, in a stand-in
- **THEN** the stand-in's process becomes `rawr claude --resume 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 --model opus` in the session's folder

#### Scenario: Launched with a prompt and --continue

- **WHEN** the session was launched as `rawr claude --continue --model opus "fix the tests"`
- **THEN** its resume runs `rawr claude --resume <id> --model opus`

### Requirement: rawr resume opens the stand-in

`rawr resume` SHALL open the stand-in, and `rawr --startup` SHALL do the same as a hidden alias.

#### Scenario: A saved shell line

- **WHEN** a startup file saved before this change runs `rawr --startup` in a pane with sessions
- **THEN** the stand-in opens as with `rawr resume`

### Requirement: Rex resumes no supported agent itself

`rawr.lua` SHALL set `resume.trust.<agent>` to `false` for each agent with an adapter when `rex.set` exists and the rawr binary it names exists, and SHALL load without error otherwise.

#### Scenario: A current Rex

- **WHEN** `init.lua` holds `require("rawr")` on Rex 0.1.0-preview.25 and the user runs `rex config check`
- **THEN** the resume rules list `claude` under "not in force"

#### Scenario: rawr was uninstalled

- **WHEN** another user uninstalled rawr, and this user's `init.lua` still holds `require("rawr")`
- **THEN** `rex config check` lists `claude` in force, and the module adds no palette action

#### Scenario: An older Rex

- **WHEN** the same `init.lua` loads on Rex 0.1.0-preview.21
- **THEN** `rex config check` reports no error

### Requirement: The daemon keeps rawr.lua current

When the daemon starts, the setup state records the Rex module as installed, and `rawr.lua` in Rex's configuration folder exists and differs from the copy its binary carries, the daemon SHALL rewrite it and call `server.config_reload`.

#### Scenario: After an upgrade

- **WHEN** rawr 0.0.6 replaces 0.0.5 and its daemon starts
- **THEN** `rawr.lua` matches 0.0.6's copy and `server.status` shows a higher configuration generation

#### Scenario: The module was removed

- **WHEN** the user ran `rawr setup remove`, or cleared "Rex module" in the checklist, and the daemon starts
- **THEN** Rex's configuration folder holds no `rawr.lua`

#### Scenario: The user deleted the file

- **WHEN** the setup state records the Rex module and the user deleted `rawr.lua` by hand
- **THEN** the daemon does not write it again
