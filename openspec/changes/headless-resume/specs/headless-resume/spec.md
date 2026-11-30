## ADDED Requirements

### Requirement: A resume by session ID needs no terminal

`rawr resume <session>` SHALL resume the session with no terminal, into the pane that recorded it when that pane's shell waits at its prompt, else in a new tab that takes no focus, and SHALL print where it went.

#### Scenario: Into its own pane

- **WHEN** `rawr resume 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 --format json` runs with no terminal, and block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e` recorded that session and shows a shell prompt
- **THEN** that block receives the resume command and Return, and the output names that block and `pane`

#### Scenario: The pane runs a program

- **WHEN** the recording block runs `vim`
- **THEN** nothing is typed into it, a new tab in the block's Rex session runs the resume without taking focus, and the output names the new block and `tab`

#### Scenario: The session already runs

- **WHEN** a running Claude Code holds session `0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10`
- **THEN** `rawr resume` exits non-zero, names the block it runs in, and starts nothing

### Requirement: rawr status names what to resume

Each row of `rawr status` SHALL name its session ID and its block ID.

#### Scenario: JSON rows

- **WHEN** `rawr status --format json` lists block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e`, whose newest session is `0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10`
- **THEN** that row holds both IDs

### Requirement: The Rex actions match the commands

`rawr.lua` SHALL hold one Rex action per command rawr lists as an action, rendered from the command's Clap declaration, and an action SHALL refuse the input its command refuses.

#### Scenario: Resume from rex do

- **WHEN** `rex do rawr_resume session=0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10` runs
- **THEN** `rawr resume` runs with that session from its input document, and `rex do` prints its result

#### Scenario: An unknown argument

- **WHEN** `rex do rawr_resume id=0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10` runs
- **THEN** Rex refuses it before the action runs, because the action declares no argument `id`

#### Scenario: A value the command refuses

- **WHEN** `rex do rawr_resume session=0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 pane=nonsense` runs
- **THEN** the action fails with the message of rawr's JSON error, and `rex do` exits 1

#### Scenario: A new flag reaches the action

- **WHEN** a flag is added to `rawr resume`
- **THEN** the next `rawr.lua` rendered declares it, with no edit to any Lua
