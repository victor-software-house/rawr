## ADDED Requirements

### Requirement: A resume of every pane

`rawr resume --all` SHALL resume the newest session of each pane that has one, into that pane, and SHALL open no tab.

#### Scenario: Two panes at their prompts

- **WHEN** `rawr resume --all --format json` runs, and blocks `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01` and `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02` each list a session and show a shell prompt
- **THEN** each block receives the resume of its newest session, and both rows read `resumed`

### Requirement: A pane that cannot take its resume is skipped

`rawr resume --all` SHALL skip a pane, type nothing into it and report why, when a running Claude has its session open, its folder is gone, its own shell is not in the foreground or leaves its prompt while rawr types, or an earlier pane of the run resumed the same session.

#### Scenario: A live session

- **WHEN** a running Claude has the newest session of block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01`
- **THEN** its row reads `skipped` with a reason, and nothing is typed into the block

#### Scenario: A pane that runs a program

- **WHEN** block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f04` runs `vim`
- **THEN** its row reads `skipped`, and no tab opens

#### Scenario: A session newest in two panes

- **WHEN** blocks `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f06` and `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` both list session `5e81bf64-90d2-4375-8fa6-72bed1409355` first, and both show a prompt
- **THEN** the first pane resumes it, and the second row reads `skipped` with the reason `resumed in another pane by this run`

#### Scenario: The shell leaves its prompt midway

- **WHEN** block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f04` shows a prompt at the check, then runs `vim` before rawr has typed the command
- **THEN** its row reads `skipped` with a reason, and no tab opens

### Requirement: One failure does not stop the others

`rawr resume --all` SHALL report every pane as resumed, skipped or failed, go on after a failed pane, and exit non-zero when any pane failed.

#### Scenario: A corrupt index file

- **WHEN** the index file of block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f03` is not JSON, between two panes with good files
- **THEN** its row reads `failed` with the parse error and no session, and the panes after it are resumed

#### Scenario: The Rex server refuses one pane

- **WHEN** the Rex server refuses the process call for block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f05`, and the next pane shows a prompt
- **THEN** the first row reads `failed` with a reason, the next reads `resumed`, and the exit code is 1

### Requirement: --all takes nothing else

`rawr resume --all` SHALL be refused beside a session, `--pane`, `--tab`, `--exec` or `--show`.

#### Scenario: A session beside --all

- **WHEN** `rawr resume 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 --all` runs
- **THEN** it exits 2 and names the conflict

### Requirement: rawr status --sessions lists the recorded sessions

`rawr status --sessions` SHALL print every session ID in every pane index file, newest first in each pane, with its block ID and transcript path, and SHALL call no Rex server.

#### Scenario: Two pane files with the Rex server down

- **WHEN** `rawr status --sessions --format json` runs with no Rex endpoint set, over a state folder with two pane files that list three sessions
- **THEN** the output lists all three, each with its session ID, block ID and transcript path

### Requirement: rawr status colours its words

`rawr status` SHALL give its status word the role of its status, and the placeholder title the muted role, and piped and JSON output SHALL carry no colour.

#### Scenario: Roles of the status words

- **WHEN** `rawr status` lists a Working, a Needs permission, a Failed, a Done, an Idle and a Stopped pane
- **THEN** their words carry the roles Success, Warning, Error, Value, Muted and Muted

### Requirement: A session with no title shows a hyphen

A session with no title SHALL be named `-` everywhere rawr shows or compares a title.

#### Scenario: A transcript with no title

- **WHEN** `rawr status` lists a pane whose newest transcript holds no title row
- **THEN** the title column reads `-`, muted

### Requirement: The Rex actions follow the new commands

`rawr.lua` SHALL declare the optional boolean argument `sessions` of the action `rawr_status` and the optional boolean argument `all` of `rawr_resume`.

#### Scenario: The rendered module

- **WHEN** `rawr setup rex` renders `rawr.lua`
- **THEN** `rawr_status` declares `sessions = "boolean?"`, and `rawr_resume` declares `all = "boolean?"`
