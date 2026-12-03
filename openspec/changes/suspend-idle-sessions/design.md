# Design

## Context

`rawr` already owns every piece required to replace an idle Claude Code process with a low-memory stand-in:

1. `rawr daemon` watches every Rex block and its Claude Code status (`working`, `blocked`, `done`, `idle`, `error`, `stopped`) via the Rex control protocol (`src/rex.rs`) and [Program Status Protocol][pps] (OSC 7501).
2. `src/app/feed.rs` already maps each pane to its active transcript file under `~/.claude/projects/`.
3. `rawr --startup` ([stand-in][stand-in]) renders only that pane's recorded sessions, sets the terminal title to the session title, and replaces itself with `claude --resume <session>` on demand.

The remaining gap is turning a live idle Claude Code process into a stand-in safely, without cutting active turns or leaving orphaned language server children behind.

## Decisions

### 1. Name the verb `suspend`

`rawr suspend` pairs directly with `rawr resume`.

- Alternative: `park` or `sleep`.
  Rejected because both are figurative rather than plain technical verbs.
- Alternative: `stop`.
  Rejected because `stop` implies closing the session rather than keeping a stand-in ready to resume in place.

### 2. Measure idle age from the last user or assistant transcript message

Transcript file modification times (`mtime`) can advance when hooks, progress entries, or background system records append to a session JSONL while the user has not interacted for days.
`rawr suspend` determines idle duration from the timestamp of the newest `user` or `assistant` message in the transcript tail, combined with a live Rex check showing `Idle` or `Done` with no child record in `working`.

- Alternative: file `mtime` alone.
  Rejected because background system entries reset `mtime` and hide multi-day idle sessions.
- Alternative: Rex OSC 7501 idle timestamp alone.
  Rejected because a Rex reload or client reconnect resets in-memory status timestamps.

### 3. Stop the Claude Code process group, then launch `rawr --startup`

Suspending a pane sends `SIGTERM` to the pane's foreground Claude Code process group so child language servers and tool helpers exit together, waits up to `suspend.grace` (default `5s`), and sends `SIGKILL` to survivors.
Once Rex reports the pane's shell back in the foreground, `rawr` sends `<running-binary> --startup\n` over the Rex control protocol (`src/rex.rs`).
This extends `AGENTS.md` rule 4, which currently restricts typing into a foreground shell to `<running-binary> resume --exec <session>`.

- Alternative: sending `ctrl+c` or `/exit` keystrokes into Claude Code's TUI.
  Rejected because modal dialogs, prompt drafts, or hung child processes can swallow keystrokes and leave memory pinned.
- Alternative: killing the Rex block and reopening a tab.
  Rejected because it destroys pane layout, scrollback, and block IDs.

### 4. Gate automatic suspension behind opt-in `suspend.after`

`config.yaml` adds:

```yaml
suspend:
  after: 24h
  grace: 5s
```

When `suspend.after` is omitted, `rawr daemon` never suspends panes on its own.
When set, the daemon checks live panes on a periodic timer (every 60 seconds) and suspends panes that stay eligible (`Idle` or `Done`, no working child record, transcript idle age at least `suspend.after`, and not currently focused in Rex).

- Alternative: enable auto-suspend by default.
  Rejected because stopping live processes without opt-in breaks `AGENTS.md` rule 4 ("nothing resumes and nothing opens without the user's choice") and surprises users who expect sessions to stay live.
- Alternative: run auto-suspend from a cron job or launchd timer calling `rawr suspend --idle`.
  Rejected because `rawr daemon` already holds the live Rex connection, pane statuses, and focus state in memory.

### 5. Keep `--wait` local; reuse `RAWR-022` drain when available

`rawr suspend <target>` refuses a `Working` or `Blocked` pane with exit code 1 unless `--wait` is given.
With `--wait`, it subscribes to daemon state changes until the pane settles (`Idle` or `Done` with no working child), then suspends it.
Integrating a single-pane hand-off request (`--drain`) can layer on top once [drain-and-restart][drain] ships, so this change does not block on `RAWR-022`.

## Risks / Trade-offs

- **Unsent prompt drafts:** An `Idle` or `Done` pane can still hold an unsent draft typed into Claude Code's prompt box.
  Before sending `SIGTERM`, `rawr` inspects the pane's Rex screen capture and fails closed if the capture cannot be read or contains unstyled user text in the prompt box.
  `rawr daemon` always skips such panes; `rawr suspend <target>` and `rawr suspend --idle` skip them unless `--force` is passed.
- **Uncommitted shell state:** A pane launched directly as `claude` (without an underlying login shell) would close if Claude exits; `rawr suspend` verifies the pane has a parent shell process before stopping Claude and refuses otherwise.
- **Process-group teardown:** If a wrapper (such as `fnox exec`) sits between the shell and `claude`, sending `SIGTERM` to the foreground process group of the pane's TTY terminates the wrapper, `claude`, and its child language servers while leaving the parent shell alive.

[pps]: https://github.com/victor-software-house/rawr/blob/3eaad0c/openspec/changes/rex-supervisor/design.md
[stand-in]: ../archive/2026-12-02-stand-in/proposal.md
[drain]: ../drain-and-restart/proposal.md
