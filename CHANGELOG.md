# Changelog

## rawr [0.0.17](https://github.com/victor-software-house/rawr/compare/v0.0.16...v0.0.17) - 2026-12-30

- Update `ctl-core` to `0.9.0-rc.31` and `nishiki` to `0.2.0-rc.7` ([`d252ac5`](https://github.com/victor-software-house/rawr/commit/d252ac5db4d52137e5ed842b8fba7065b9be6d1f)).

## rawr [0.0.16](https://github.com/victor-software-house/rawr/compare/v0.0.15...v0.0.16) - 2026-12-30

- Build on Rust 1.101.0, ctl-core 0.9.0-rc.30, templates v0.0.266, and verctl v0.10.0-rc.25 ([`083c189`](https://github.com/victor-software-house/rawr/commit/083c1897a9110eda8d161deb12ac31813fc9fbf3)).

## rawr [0.0.15](https://github.com/victor-software-house/rawr/compare/v0.0.14...v0.0.15) - 2026-12-21

- Build on ctl-core 0.9.0-rc.7 ([`fcd0e9e`](https://github.com/victor-software-house/rawr/commit/fcd0e9ef7e1280323dae585d4364ca634ff0d1e9)).

## rawr [0.0.14](https://github.com/victor-software-house/rawr/compare/v0.0.13...v0.0.14) - 2026-12-21

- Upgrade `nishiki` to `0.2.0-rc.4`, cache native `Highlighter<Language>` instances across code blocks, fix single-entry transcript tab visibility in `view::entries::stand`, and add full ANSI `insta` snapshot coverage across `rawr-app` ([`ea0f2ae`](https://github.com/victor-software-house/rawr/commit/ea0f2ae64f62297c97b099a8222e527dfd8490b4)).
- Update serde_json to 1.0.157 and serde to 1.0.230, clearing RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659 and the yanked serde 1.0.229 ([`48f8404`](https://github.com/victor-software-house/rawr/commit/48f8404d0ce10d6cf5791da61421be10af1d546f)).

## rawr 0.0.13

- Add complete crate-root rustdoc landing pages with compiled doctests, module tables, and Cargo feature docs for `rawr-core`, `rawr-rex`, `rawr-daemon`, and `rawr-app`, plus full README pages for all five published crates ([`dbe1c1d`](https://github.com/victor-software-house/rawr/commit/dbe1c1d2909b6f121b2c9fd14d7f8de78df4be72)).

## rawr 0.0.12

### Breaking

- Replaced `syntect`, `two-face`, and C `onig_sys` with pure-Rust `nishiki = "=0.2.0-rc.1"` (`all`, `themes`, `grammars`, `detect`), using pre-baked static `MONOKAI` tables in `.rodata` with zero runtime theme decompression and dropping the `RUSTSEC-2025-0141` (`bincode`) advisory exception ([`7e200b0`](https://github.com/victor-software-house/rawr/commit/7e200b0ad87a94d2b2c6e382e59f95eb200ef45e)).
- Unfocused `rawr --startup` stand-ins now hibernate their screen buffers, markdown caches, and transcript histories without leaving the alternate screen, load syntax highlighting lazily, and stop polling every 200 ms while idle.
  `rawr daemon` multiplexes client sockets on a single `poll` loop with shared workers, scopes updates for stand-ins to their own pane when active, pauses closed-session scans when no full window is open, and evicts cached transcripts when idle.
  Legacy pre-protocol `Build` handshake fields and shims are removed while keeping daemon `PROTOCOL` at 1 ([`a23bbfa`](https://github.com/victor-software-house/rawr/commit/a23bbfa8c6526fce9f141617f836b152f4a1fed8)).
- `rawr --startup` now requires a positive Rex terminal environment (`TERM_PROGRAM=rex`, `REX_BLOCK`, `REX_SESSION`, and no IDE terminal markers) and verifies through Rex that the current process belongs to that pane's PTY before claiming the terminal.
  Added `rawr init <bash|zsh|fish>` via `ctl-core` so each supported shell loads the guarded startup hook from one line ([`8b27887`](https://github.com/victor-software-house/rawr/commit/8b27887dd40d669186288de14fd832cac4ed08b8)).
- Split `rawr` into five publishable Cargo workspace crates under `crates/` (`rawr-core`, `rawr-rex`, `rawr-daemon`, `rawr-app`, and `rawr-cli` shipping the `rawr` binary) with `cargo-deny` wrapper bans isolating transport, terminal, syntax highlighting, and CLI dependencies ([`37c0547`](https://github.com/victor-software-house/rawr/commit/37c054763809d75fe4c485dbb2c11b38090cabdd)).

### Changed

- Add `rawr suspend` (`<target>` and `--idle <duration>`, with `--wait`, `--dry-run`, and `--force`), opt-in `suspend.after` / `suspend.grace` daemon auto-suspend in `config.yaml`, prompt-draft detection from Rex VT captures, and an in-app `s` suspend action with forced confirmation ([`0c9acd5`](https://github.com/victor-software-house/rawr/commit/0c9acd5f590bc0cc200d21305f4b86129169bd66)).

## rawr 0.0.11

### Breaking

- `rawr status`, `rawr status --sessions` and `rawr show` make folders, transcript files, changed and read files and pull request URLs clickable in a terminal that supports hyperlinks.
  A relative path stays plain text, and the JSON output does not change ([`1eae761`](https://github.com/victor-software-house/rawr/commit/1eae761b648e54d4396cba134ba850587b656a67)).

## rawr 0.0.10

### Breaking

- From this release on, a rawr release that keeps the daemon protocol leaves the running rawr windows connected, so `rawr resume` still reaches a stand-in left open across the upgrade.
  The first windows of this release replace the running daemon once.
  A window of an older protocol shows a notice to restart and never stops a newer daemon; a window of a newer one replaces an older daemon ([`7db2d0c`](https://github.com/victor-software-house/rawr/commit/7db2d0c2bb3703d5ee9e35fa7bcdfafa8d391d78)).
- `rawr show`, `rawr resume` and `rawr go` no longer pick a session's newest pane-index entry when its transcript file does not exist.
  They use the newest entry whose transcript exists, then the transcript Claude Code wrote under `projects`, and only then the newest entry ([`1c8148d`](https://github.com/victor-software-house/rawr/commit/1c8148d55e55a389ac555aef3a5165a890d86393)).

## rawr 0.0.9

### Breaking

- `rawr go <session>` shows the pane that recorded a session in the Rex app, `rawr search <words>...` prints what the app's search box finds, and `rawr show <session>` prints what the app's session panel shows.
  Each works with no rawr window open, prints pretty output or JSON, and is a Rex action after `rawr setup rex` ([`56823bb`](https://github.com/victor-software-house/rawr/commit/56823bba80179137afb75602f5697631cd7a1b7a)).

## rawr 0.0.8

### Breaking

- A resume no longer opens a new tab while the session's own pane still shows a rawr window.
  `rawr resume` and the app's resume on a floating window ask the running daemon to tell the rawr window in that pane, such as the stand-in left after Claude exits, to replace itself with `claude --resume`.
  `rawr resume --all` resumes such a pane instead of skipping it.
  A pane that runs another program still gets a new tab, and `--all` still skips it ([`6ad8e61`](https://github.com/victor-software-house/rawr/commit/6ad8e61d850fd3938155a310414b9b52e196e0a9)).

## rawr 0.0.7

### Breaking

- `rawr held` is now `rawr status --sessions`, which lists every session the panes recorded, running or stopped, newest first in each pane, with its block ID and transcript path, and works while the Rex server is down.
  Its JSON outcome is `sessions` instead of `held`, and the Rex action `rawr_held` is gone: `rawr_status` takes `sessions` ([`93844dc`](https://github.com/victor-software-house/rawr/commit/93844dce1e8a0e9135396c61767aa44792d35949)).

## rawr 0.0.6

### Breaking

- `rawr resume --all` resumes the newest session of every pane that has one, each in its own pane, and opens no tab.
  It skips a pane whose session a running Claude holds, whose folder is gone, or whose shell is not at its prompt, reports every pane as resumed, skipped or failed, and exits non-zero when a resume failed.
  `rawr held` lists every session the pane indexes hold, newest first in each pane, with its block ID and transcript path, and works while the Rex server is down.
  `rawr status` colours its status words and mutes the placeholder title, which is now `-` ([`6be676f`](https://github.com/victor-software-house/rawr/commit/6be676f4959d3e17e0ca81e7a0db004acb169214)).

## rawr 0.0.5

### Breaking

- `rawr resume <session>` resumes a Claude Code session by its ID with no terminal.
  It types the resume into the pane that recorded the session when that pane's own shell waits at its prompt, else it opens a new tab that takes no focus.
  `--pane` names the pane, `--tab` always opens a tab, and `--show` brings the tab into view.
  It reports the session, the Rex session and the block it runs in, and fails when an agent already holds the session or another resume of it is running.
  Each `rawr status` row now names its session ID and block ID ([`e2e299c`](https://github.com/victor-software-house/rawr/commit/e2e299ce637d3dfb7ed761a187e4d9df10954ebc)).
- `rawr setup rex` writes `rawr.lua` beside Rex's `init.lua` and adds `require("rawr")` to it.
  The module defines the Rex actions `rawr_resume` and `rawr_status`, rendered from the commands' own arguments, so `rex do rawr_resume session=<id>` takes what `rawr resume` takes and fails the same way ([`e2e299c`](https://github.com/victor-software-house/rawr/commit/e2e299ce637d3dfb7ed761a187e4d9df10954ebc)).
- `rawr status` wraps a long title inside its column instead of cutting it to `…`, on ctl-core 0.8.
  Output that goes to a pipe now uses ctl-core's piped format instead of the pretty table ([`e2e299c`](https://github.com/victor-software-house/rawr/commit/e2e299ce637d3dfb7ed761a187e4d9df10954ebc)).

## rawr 0.0.4

### Breaking

- `rawr` with no arguments opens one full-screen app, which replaces `rawr pick` and `rawr find`.
  The app lists every Rex pane that has a Claude session, grouped by what Claude is doing there, and updates the list live.
  For the selected pane it shows each session's overview, conversation, activity and the files it changed and read.
  `Ctrl+F` searches every session by prompt, title, folder or ID.
  `Enter` resumes a session in its folder, or switches the Rex app to the session's pane.
  The shell startup line runs `rawr --startup`, which opens a stand-in with the pane's own sessions, and the `picker.rows` setting is gone ([`8f6142b`](https://github.com/victor-software-house/rawr/commit/8f6142b41336d331e828dcd9bc89dbbf72002b3f)).

### Added

- `rawr daemon` reads the Rex server, the transcripts and the search data once for every rawr window, and the first window starts it.
  The `files` key in `config.yaml` sets how a click in the Files tab opens a file: in its default app, in a text editor, or in its folder.
  By default a folder or a file with an execute bit opens in its folder, so a click never runs a file a session wrote ([`8f6142b`](https://github.com/victor-software-house/rawr/commit/8f6142b41336d331e828dcd9bc89dbbf72002b3f)).

## rawr 0.0.3

- `~/.config/rawr/config.yaml` sets how many sessions each pane remembers, `history.per_pane`, 5 by default, and a bad value names the file and line.
  `rawr pick` no longer offers a session whose transcript Claude Code has deleted, and the pane's index forgets it ([`56fa85d`](https://github.com/victor-software-house/rawr/commit/56fa85d7d887667cf9db461575de00c0d4b52620)).
- The picker puts the session list on top and a search box at the bottom, drawn like Claude Code's prompt box.
  Printable keys type into the box, so `/`, `q`, `j`, `k`, `g`, `G` and `1` to `9` no longer act on the list.
  `Esc` clears the text, then dismisses; `Ctrl+C` dismisses.
  The list shows `picker.rows` sessions, 3 by default, then `+N earlier · ctrl+o`, and `Ctrl+O` shows and hides the rest.
  After a dismissal, `rawr pick` and `rawr find` print one line on stderr that names the way back ([`de3ac40`](https://github.com/victor-software-house/rawr/commit/de3ac4068a68d9b95640bd6b33fdb8c48962a9f8)).
- `rawr status` lists each Rex pane that has a Claude session with its title, its folder, and what its Claude is doing: Working, Needs input, Idle, Failed, or Stopped.
  rawr reads the Rex server through its control protocol instead of running the `rex` command ([`a3bb28e`](https://github.com/victor-software-house/rawr/commit/a3bb28e4293f9c8a5d4e8df47c5cbc78444fb660)).

## rawr 0.0.2

- Build on ctl-core 0.7.4, which words the `--color` and `--no-color` help differently and exits with the command's own code when a reader closes the pipe early, as `head -1` does ([`d520896`](https://github.com/victor-software-house/rawr/commit/d520896b5972e8055d49993375684033b5e7db04)).
- `rawr completion bash|zsh|fish` prints a shell completion script, which completes rawr's verbs and flags from the installed binary ([`80a75b1`](https://github.com/victor-software-house/rawr/commit/80a75b137665bc68d69cfda02a7c6e24b7647dde)).

## rawr 0.0.1

- First release: `rawr record` remembers each Claude Code session under its Rex pane, and `rawr pick` offers it again in that pane after a Rex server restart, resuming the chosen session in its own folder ([`91ecfe3`](https://github.com/victor-software-house/rawr/commit/91ecfe35bc031a731f75118ea909a5baa474be21)).
- While the picker is open, its Rex pane shows a needs-attention dot on its tab, so a restored pane in a background tab is easy to find ([`fc2161c`](https://github.com/victor-software-house/rawr/commit/fc2161c363ee1a91cf0fe949dc5c165b87fc88bd)).

