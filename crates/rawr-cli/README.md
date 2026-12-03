# rawr-cli

Command-line binary (`rawr`) for [rawr](https://github.com/victor-software-house/rawr): brings Claude Code agents back into their Rex panes after a Rex server restart and suspends idle panes into low-footprint stand-ins.

## Install

Install with Cargo, Homebrew, or mise:

```sh
cargo install rawr-cli
```

```sh
brew install victor-software-house/tap/rawr
```

```sh
mise use -g github:victor-software-house/rawr
```

## Shell hook and setup

Wire Claude Code's `SessionStart` hook and optional Rex actions once:

```sh
rawr setup claude
rawr setup rex
```

Add the guarded startup hook to your shell configuration (`zsh`, `bash`, or `fish`):

```sh
eval "$(rawr init zsh)"
```

## Commands

| Command | Purpose |
|:--|:--|
| `rawr` | Open the three-column TUI across all Rex panes and local session search |
| `rawr --startup` | Open a single-pane stand-in when run inside a Rex terminal pane |
| `rawr status` | List live Rex panes and their Claude Code status (`--sessions` reads state only) |
| `rawr resume <session>` | Resume a session in its recorded pane or a new tab (`--all` resumes every pane) |
| `rawr suspend <target>` | Stop an idle Claude Code pane and replace it with a stand-in (`--idle <duration>` batches) |
| `rawr go <session>` | Focus the Rex window and pane that recorded a session |
| `rawr search <words...>` | Search local Claude Code prompt history |
| `rawr show <session>` | Print transcript summary facts for one session |
| `rawr init <shell>` | Print the guarded first-prompt startup hook for `bash`, `zsh`, or `fish` |

## Configuration

Optional settings live in `$XDG_CONFIG_HOME/rawr/config.yaml` (default `~/.config/rawr/config.yaml`).
See [the repository README](https://github.com/victor-software-house/rawr#readme) for the full configuration reference.

## Workspace library crates

- [rawr-core](https://docs.rs/rawr-core): pane index, sessions, transcript facts, configuration, and daemon protocol
- [rawr-rex](https://docs.rs/rawr-rex): Rex WebSocket control protocol client and prompt-box draft detection
- [rawr-daemon](https://docs.rs/rawr-daemon): shared Unix-socket daemon, live Rex feed, resume, and idle suspension
- [rawr-app](https://docs.rs/rawr-app): Ratatui terminal interface and stand-in hibernation
