# rawr

A small Rust binary that brings Claude Code agents back into their Rex panes after a Rex server restart.
The README describes the behaviour; this file holds the rules for changing it.

## Rules

1. The pane index format is owned here: one JSON file per Rex block ID under `$XDG_STATE_HOME/rawr/` (default `~/.local/state/rawr/`).
   `record` is the only writer; the app and the daemon only read.
   A tool outside rawr reads the index only through `rawr status --sessions`, which prints every session ID in every index file, newest first per pane, with its block ID and transcript path.
   `rawr status --sessions` reads only this folder and calls no Rex server, so it works with Rex down; an outside tool that prunes Claude Code's session files calls it to keep those sessions.
   Files under `resume/` in the same folder belong to `rawr resume`.
   `<session id>.lock` is the lock one `rawr resume` of a session holds until it returns; `rawr resume` creates it and never removes it.
   `<session id>.<block id>.pid` holds the pid of a `rawr resume --exec` about to become the agent: that `--exec` process writes it, and the `rawr resume` that typed the line reads and removes it.
   A rawr window that the daemon tells to resume writes it the same way, and the `rawr resume` that asked for it reads and removes it.
2. The index stays one file per live block.
   `record` deletes a file only after the Rex server has answered with its full block list; a failed or partial listing deletes nothing.
3. Bare `rawr` and `rawr --startup` draw on the terminal through stderr and write nothing to stdout.
   On a resume in their own pane they restore the terminal, then replace their own process with `claude --resume <session id>` in the session's folder.
   `rawr --startup` prints nothing and exits 0 when the pane has nothing to resume, because it runs in every new shell.
   `rawr resume <session>`, `rawr resume --all` and `rawr status --sessions` run with no terminal and write their result to stdout.
   So do `rawr go <session>`, `rawr search <words>...` and `rawr show <session>`, the command-line versions of the app's go-to, search box and session panel.
   An app operation that reaches outside the window runs the same function from its key and from its command: `rawr_rex::go::show_pane`, `rawr_core::catalog`, and `rawr_core::facts`.
   `rawr_app::commands::command` names the command for each app `Action`, so a new action does not compile until it is mapped.
4. The binary talks to the Rex server over its control protocol instead of starting `rex`.
   It starts four programs and nothing else: its own `rawr daemon`, `claude` on a resume, `/usr/bin/open` (`xdg-open` off macOS) for a file the user clicks, and `<running-binary> --startup` when replacing a suspended Claude Code pane in place.
   Nothing resumes, opens, or suspends without the user's choice or an explicit opt-in `suspend.after` setting in `config.yaml`.
   A resume asked for by session ID, from the command line or a Rex action, is the user's choice.
   So is `rawr resume --all`, asked for from the command line or a Rex action, which opens no tab.
   It types into a pane only while that pane's own shell is in the foreground, and it types only `<running-binary> resume --exec <session>` or, after Claude Code exits during a suspend, `<running-binary> --startup`.
   A pane that shows a rawr window, such as a stand-in, gets no typing: `rawr resume` asks the running daemon, which it never starts, to tell that window to replace itself with `claude --resume`.
   Only a pane that runs another program, or is gone, gets a new tab, and `rawr resume --all` skips it.
   The tab opens in that pane's Rex session, else in the caller's: `REX_SESSION` for the command line, the window's own session for the app.
   The daemon never reads `REX_SESSION` or `REX_BLOCK`, and `link::spawn` removes both from its environment.
5. The repository is public.
   Examples, fixtures and docs use invented session titles, folders and IDs, never ones taken from a real machine.
6. The daemon admits a client by `PROTOCOL` in `crates/rawr-core/src/protocol.rs`, never by its binary: a client with the daemon's protocol is admitted whatever build it runs, so a release that changes no message leaves every running window in place.
   Bump `PROTOCOL` in the same change whenever a `ToDaemon` or `FromDaemon` message changes shape or meaning, or the daemon stops doing something a client relies on.
   A client with a newer protocol replaces the daemon; one with an older protocol never stops it, and its window shows a notice to restart.
   The shape test in `crates/rawr-core/src/protocol/tests.rs` compares `hello` and `refused` with `crates/rawr-core/testdata/daemon/`, so a shape change without a bump shows in review as a fixture change beside an unchanged constant.

## Workspace

The repository is a five-crate virtual Cargo workspace under `crates/`:

- `crates/rawr-core`: pane index, session discovery, transcript facts, search catalog, configuration, setup helpers, shell write analysis, memory reclamation, status vocabulary, and daemon protocol types.
- `crates/rawr-rex`: Rex WebSocket control client, events, pane navigation (`go`), and Rex-backed status and index helpers (isolates `tungstenite`).
- `crates/rawr-daemon`: Unix-socket daemon, single-thread `poll` multiplexer, bounded LRU transcript cache, Rex live feed, and headless session resume.
- `crates/rawr-app`: Ratatui terminal interface, markdown rendering, and `nishiki` syntax highlighting (isolates `ratatui`, `pulldown-cmark`, `nishiki`, and `textwrap`).
- `crates/rawr-cli`: thin `rawr` binary, `clap` parser, `ctl-core` table presentation, `rawr.lua` module generator, and consolidated integration test suite `tests/it/` (isolates `clap`).

## Development

The pull request's CI verifies: `mise run verify` is the one gate.
Behaviour changes start as an OpenSpec change under `openspec/changes/`.
Releases are patch bumps, and a release is cut only when the maintainer asks for one.
