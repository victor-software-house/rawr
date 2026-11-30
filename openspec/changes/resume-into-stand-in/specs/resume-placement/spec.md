## ADDED Requirements

### Requirement: A resume goes into the session's own pane

`rawr resume`, `rawr resume --all`, the Rex action and the app SHALL put a resume into the target pane when its own shell waits at its prompt or a rawr window runs in it, and SHALL open a new tab only when the pane runs another program or is gone.

#### Scenario: A shell at its prompt

- **WHEN** `rawr resume 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 --format json` runs, and block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e` recorded that session and shows a zsh prompt
- **THEN** that block receives the resume command and Return, and the output names that block and `pane`

#### Scenario: A stand-in in the pane

- **WHEN** the same block runs the stand-in that `rawr --startup` left, and the daemon has that window
- **THEN** the window becomes `claude --resume 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10`, no tab opens, nothing is typed, and the output names that block and `pane`

#### Scenario: A pane that runs another program

- **WHEN** the block runs `vim`, and no rawr window runs in it
- **THEN** a new tab in the block's Rex session runs the resume, and the output names the new block and `tab`

#### Scenario: No daemon runs

- **WHEN** the block runs a stand-in, and nothing answers on the daemon socket
- **THEN** `rawr resume` starts no daemon, opens a new tab, and the output names `tab`

### Requirement: The daemon tells the window in a pane to resume

The daemon SHALL answer a request to resume in a pane by telling the newest connected window that runs in that pane to become `claude --resume` for the session, and SHALL answer the asker whether a window runs there.

#### Scenario: Two windows in one pane

- **WHEN** two windows named block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e` in their hello, and a client that names no pane asks to resume in that block
- **THEN** the newer window receives `exec`, the older receives nothing, and the client is answered that a window took it

#### Scenario: No window in the pane

- **WHEN** a client asks to resume in block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09`, which no window names
- **THEN** the client is answered that none took it

### Requirement: The pane takes the agent before the resume reports

After it tells a window, `rawr resume` SHALL wait up to 3 seconds for the agent to run in the pane, as after typing, and SHALL fail with the pane named when it does not.

#### Scenario: The window's exec fails

- **WHEN** a window is told to resume and `claude` cannot start
- **THEN** `rawr resume` exits non-zero within 4 seconds and names the pane, and no tab opens

### Requirement: --all resumes a pane that shows a window

`rawr resume --all` SHALL resume the newest session of a pane that shows a rawr window through that window, SHALL skip with its reason a pane that runs another program, and SHALL open no tab.

#### Scenario: A stand-in and a program

- **WHEN** `rawr resume --all --format json` runs, block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01` shows a stand-in, and block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f04` runs `vim`
- **THEN** the first row reads `resumed`, the second reads `skipped` with a reason, and no tab opens

### Requirement: The app resumes a floating window's session in its pane

The app's resume in a floating window SHALL ask the daemon to resume the session in its recorded pane, SHALL open a tab only as that rule does, and SHALL show a failure as a notice; in a tiled window, it SHALL replace that window.

#### Scenario: A floating window

- **WHEN** `r` is pressed on a session in a floating rawr window, and the session's recorded pane shows a stand-in
- **THEN** the stand-in becomes the agent, no tab opens, and the floating window stays open

#### Scenario: A failure

- **WHEN** `r` is pressed on a session that a running Claude has open
- **THEN** the floating window shows the reason as a notice, and nothing starts

#### Scenario: A tiled window

- **WHEN** `r` is pressed on a session in a tiled rawr window
- **THEN** that window restores the terminal and becomes `claude --resume` in the session's folder, as before
