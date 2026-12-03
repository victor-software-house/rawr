# suspend Specification

## Purpose

Replace idle Claude Code panes in place with low-memory `rawr --startup` stand-ins on demand (`rawr suspend`) and optionally from `rawr daemon` (`suspend.after`).

## Requirements

### Requirement: Suspend one idle Claude Code pane into a stand-in

`rawr suspend <target>` SHALL resolve `<target>` by session ID or Rex block ID, verify the pane runs Claude Code with an underlying shell, reads `Idle` or `Done` with no working child record, and has no unsent prompt draft unless `--force` is given, then terminate its foreground process group cleanly and start `<running-binary> --startup` once the shell returns to the foreground.

#### Scenario: Suspend an idle pane by session ID

- **WHEN** session `11111111-2222-4333-8444-555555555555` in block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` reads `Idle` with no working child record and has an underlying shell
- **THEN** `rawr suspend 11111111-2222-4333-8444-555555555555` sends `SIGTERM` to the foreground process group (and `SIGKILL` after `suspend.grace` if needed)
- **AND** once the shell returns to the foreground, `rawr` starts `<running-binary> --startup` in `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` and writes the suspended session summary to stdout

#### Scenario: Refuse a busy or blocked pane by default

- **WHEN** block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` reads `Working` or `Needs permission`
- **THEN** `rawr suspend block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` leaves the process running and exits 1 with a message naming its status

#### Scenario: Wait for a busy pane with `--wait`

- **WHEN** `rawr suspend block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08 --wait` runs while the pane reads `Working`
- **THEN** `rawr` waits until the pane reads `Idle` or `Done` with no working child record, then suspends it and starts `<running-binary> --startup`

#### Scenario: Skip an idle or done pane holding an unsent prompt draft

- **WHEN** an `Idle` or `Done` pane contains unstyled user text in Claude Code's prompt box (or its screen capture cannot be read) and `--force` is not given
- **THEN** `rawr suspend <target>` leaves the process running and exits 1 with a message naming the unsent draft
- **AND** `rawr suspend --idle` (including `--dry-run`) reports the pane as skipped and `rawr daemon` always skips it
- **AND** the full app's suspend action leaves the process running and shows a notice naming the unsent draft unless the user explicitly confirms a forced suspend

#### Scenario: Refuse a pane with no underlying shell

- **WHEN** a Rex block runs `claude` as its root process with no parent shell
- **THEN** `rawr suspend` refuses to stop it, leaves the process running, and exits 1 explaining that the pane would close

### Requirement: Suspend idle panes matching a threshold

`rawr suspend --idle <duration>` SHALL evaluate every live Claude Code pane using the timestamp of the newest `user` or `assistant` message in its transcript and suspend every eligible pane idle for at least `<duration>`.

#### Scenario: Suspend only panes idle past the threshold

- **WHEN** block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` has its last assistant message 36 hours ago and reads `Idle`, while block `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09` has its last user message 2 hours ago
- **THEN** `rawr suspend --idle 24h` suspends only `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` and leaves `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09` running

#### Scenario: Ignore non-conversation transcript lines when computing idle age

- **WHEN** a transcript's last `user` message was 48 hours ago and a `system` record was appended 10 minutes ago
- **THEN** `rawr suspend --idle 24h` treats the session as 48 hours idle and selects it for suspension

#### Scenario: Preview candidates with `--dry-run`

- **WHEN** `rawr suspend --idle 24h --dry-run` runs
- **THEN** `rawr` prints each matching pane, session ID, and idle duration to stdout and sends no signals

### Requirement: Opt-in automatic suspension in `rawr daemon`

When `suspend.after` is configured in `$XDG_CONFIG_HOME/rawr/config.yaml`, `rawr daemon` SHALL periodically suspend eligible unfocused panes whose idle duration meets `suspend.after`; when `suspend.after` is omitted, `rawr daemon` SHALL perform no automatic suspensions.

#### Scenario: Auto-suspend disabled by default

- **WHEN** `$XDG_CONFIG_HOME/rawr/config.yaml` omits `suspend.after`
- **THEN** `rawr daemon` never terminates a live Claude Code pane on its own

#### Scenario: Auto-suspend an eligible unfocused pane

- **WHEN** `config.yaml` sets `suspend.after: 12h` and an unfocused pane reads `Idle` with no working child record and its last user or assistant message is 13 hours old
- **THEN** `rawr daemon` suspends the pane into `<running-binary> --startup` and logs the block ID, session ID, and idle duration

#### Scenario: Skip the focused pane during auto-suspend

- **WHEN** `config.yaml` sets `suspend.after: 12h` and a pane idle for 13 hours is currently focused in Rex
- **THEN** `rawr daemon` skips it until focus moves elsewhere
