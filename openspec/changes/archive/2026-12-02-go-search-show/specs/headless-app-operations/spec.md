## ADDED Requirements

### Requirement: `rawr go` shows the pane that recorded a session

`rawr go <session>` SHALL show in the Rex app the pane that recorded the session, with no rawr window open, and SHALL report the session, its Rex session and its block.
It SHALL bring the pane into view as the app's go-to does, undoing a zoom over it and drawing a minimized floating layer, and SHALL fail when Rex does not draw the pane afterwards.
It SHALL start nothing in the pane.

#### Scenario: A pane in another window

- **WHEN** `rawr go 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 --format json` runs, block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01` recorded that session, and the Rex session `session:0190a000-0000-7000-8000-00000000000a` shows another window
- **THEN** the block is focused, the Rex app is asked to show its window, and the output names that session, that Rex session and that block

#### Scenario: A pane under a zoom, in a minimized layer

- **WHEN** the same block is in a minimized floating layer, and another block of its window is zoomed
- **THEN** the zoom is undone and the layer is restored before the block is focused

#### Scenario: A session no pane recorded

- **WHEN** `rawr go 5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21` runs and only a transcript has that session
- **THEN** it exits non-zero, names the session, and changes nothing in Rex

#### Scenario: The pane does not come into view

- **WHEN** Rex still draws another window after the Rex app was asked
- **THEN** it exits non-zero with the message that the pane did not come into view

### Requirement: `rawr search` prints what the app's search box finds

`rawr search <words>...` SHALL print the sessions the app's search box finds for the words, newest first, each with its session ID, title, folder and matched line, by the catalog functions the daemon's search thread calls.
With `--pane <block>`, the sessions that pane's index lists SHALL come first.
Words that are all blank SHALL find nothing.

#### Scenario: A word in a prompt

- **WHEN** `rawr search coupon --format json` runs, and session `5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21` has the prompt `the coupon field rejects valid codes`
- **THEN** the output lists that session with its title, folder `/work/shop` and that prompt as the matched line

#### Scenario: A word only the transcript has

- **WHEN** `rawr search idempotency` runs, and only the transcript of session `c47a9e05-6b2d-4f18-8e3a-1d5c7b0f9a63` has the word
- **THEN** the output lists that session, with the stretch of transcript as its matched line

#### Scenario: The selected pane first

- **WHEN** `rawr search work --pane block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0a` runs, and that pane's index lists session `c47a9e05-6b2d-4f18-8e3a-1d5c7b0f9a63`
- **THEN** that session is the first row, and the others follow newest first

#### Scenario: Blank words

- **WHEN** `rawr search " "` runs
- **THEN** it prints nothing and exits 0

### Requirement: `rawr show` prints what the app's session panel shows

`rawr show <session>` SHALL print the session's title, folder, model, branch, pull requests, start and last activity, prompts, replies, output tokens, sub-agents, tasks, last prompt, the files it changed and the files it read with their counts, and the transcript's path, read with the code the daemon reads facts with.
JSON SHALL carry every field.
The pretty view SHALL group them as the panel does, and SHALL show a file the session changed once.

#### Scenario: A session with a pull request and tasks

- **WHEN** `rawr show 5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21 --format json` runs
- **THEN** `prompts` is 2, `replies` is 3, `output_tokens` is 400, `sub_agents` is 1, `prs` lists `acme/shop` number 42, and `files_changed` lists `/work/shop/src/cart.rs` once

#### Scenario: The pretty view

- **WHEN** `rawr show 5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21 --format pretty` runs
- **THEN** the overview line, the start and last activity, the tasks with `1 of 2`, the pull requests, the last prompt, the changed files and the read files come in that order, and `/work/shop/src/cart.rs` shows once

### Requirement: Every app action names the command that does the same

The code SHALL map each app `Action` to the `rawr` command that triggers the same operation, or to none when the action changes only the window's own view, and SHALL fail to compile when an action is not mapped.

#### Scenario: The map

- **WHEN** the map is read for `Resume`, `GoTo`, `Search`, `OpenFile` and `Quit`
- **THEN** it names `resume`, `go`, `search`, `show` and no command

### Requirement: The Rex actions include the three commands

`rawr setup rex` SHALL render a Rex action for `go`, `search` and `show`, each taking the arguments its command takes.

#### Scenario: A search action

- **WHEN** `rawr setup rex` writes `rawr.lua`
- **THEN** it declares `rawr_search` with `words` as a required array and `pane` as an optional string
