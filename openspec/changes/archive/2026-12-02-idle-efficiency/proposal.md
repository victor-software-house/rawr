# Proposal

## Why

A `rawr --startup` stand-in waits idle in a Rex pane until the user focuses it and resumes the session.
Measured on macOS, each idle stand-in holds roughly 7.1 MiB of private dirty memory (`phys_footprint`) and 4 threads waking 5 times per second.
Across 23 panes, stand-ins consume over 160 MiB of dirty memory and wake 115 times per second while doing nothing.

`rawr daemon` compounds this cost: it spawns 5 OS threads per connected client (119 threads across 23 stand-ins), holds every viewed transcript in `hub.facts` until zero clients remain (36.6 MiB dirty, 75.2 MiB peak), scans `~/.claude/projects` every 15 seconds even when zero full windows are open, and broadcasts every Rex status change to all stand-ins, triggering repeated `ToDaemon::Facts` fetches from unfocused panes.

The user gains stand-ins that hibernate when unfocused (dropping dirty memory near the ~1.0 to 1.5 MiB process floor with zero idle wakeups) and a daemon that runs with a fixed thread count, bounded caches, scoped broadcasts, and zero background scanning when no full window is open.

## What Changes

1. Load syntax grammars and highlighting themes lazily in [src/app/markup.rs][markup] instead of spawning an eager startup thread on every window.
2. Track terminal focus (`Event::FocusGained` and `Event::FocusLost` over DECSET 1004, plus Rex `session.view` initial focus) in [src/app.rs][app] and [src/app/state.rs][state].
3. Hibernate unfocused windows: release `ratatui` double screen buffers without leaving the alternate screen, use a transient frame write buffer instead of a permanent 256 KiB `BufWriter`, drop markdown caches, layouts, and transcript histories, and release allocator pressure to the OS.
4. Remove the 200 ms `recv_timeout` polling loop in [src/daemon/link.rs][link] so idle windows block with zero timed wakeups.
5. Stop resetting `asked = None` in [src/app.rs][app] when a `Panes` update did not change the window's active transcript.
6. Bump `PROTOCOL` from 1 to 2 in [src/daemon.rs][daemon] to carry client `role` (`Full` or `StandIn { block }`) and `Visibility` updates (`Active` or `Idle`).
7. Refactor [src/daemon/server.rs][server] to multiplex client sockets with `poll` plus shared bounded workers instead of 5 threads per client, send stand-ins only changes to their own pane while active, pause `watch_closed` when no full window is connected, bound `hub.facts` with idle eviction, and avoid full-directory rescans on unchanged status events.

## Capabilities

### New Capabilities

- `idle-efficiency`: focus-aware stand-in hibernation, lazy syntax loading, zero idle wakeups, scoped daemon subscriptions, multiplexed daemon I/O, and bounded daemon caches.

### Modified Capabilities

- [daemon-protocol][protocol-change]: bump `PROTOCOL` from 1 to 2 to declare client role (`Full` or `StandIn`) and visibility state (`Active` or `Idle`).

## Impact

1. Client modules: [src/app.rs][app], [src/app/markup.rs][markup], [src/app/state.rs][state], [src/app/terminal.rs][terminal], [src/app/layouts.rs][layouts], [src/daemon/link.rs][link], and a small `src/memory.rs` helper for OS allocator trim.
2. Daemon and feed modules: [src/daemon.rs][daemon], [src/daemon/server.rs][server], [src/app/feed.rs][feed], [src/rex/control.rs][control], and protocol fixtures under `testdata/daemon/`.
3. Dependencies: enable `rustix`'s `event` feature in [Cargo.toml][cargo] for safe `poll(2)` multiplexing (no new crates added).

[markup]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/markup.rs
[app]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app.rs
[state]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/state.rs
[terminal]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/terminal.rs
[layouts]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/layouts.rs
[link]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon/link.rs
[daemon]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon.rs
[server]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon/server.rs
[feed]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/feed.rs
[control]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/rex/control.rs
[cargo]: https://github.com/victor-software-house/rawr/blob/3eaad0c/Cargo.toml
[protocol-change]: ../2026-12-02-daemon-protocol/proposal.md
