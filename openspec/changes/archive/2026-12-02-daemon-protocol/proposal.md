# Proposal

## Why

A release breaks every running window.
The daemon admits a client only when the client's binary has the daemon's exact path, size and modification time ([server.rs][server], [link.rs][link]).
mise installs each release under a new path, so after every release the running stand-ins are refused.
`rawr resume` then fails to reach the stand-in in a pane and opens a tab instead.
Windows of the old release and of the new one also shut each other's daemons down in turn.

## What Changes

1. A protocol version, `PROTOCOL` in `src/daemon.rs`, replaces the build check.
   It starts at 1 for the messages as they are on `main`.
   `hello` carries it, and the daemon admits any client that sends its own, whatever binary the client runs.
2. `refused` carries the daemon's protocol.
   A client with a newer protocol asks the daemon to stop and starts its own.
   A client with an older protocol never stops a newer daemon: its window keeps its reconnect backoff and shows a notice that a newer rawr runs and the window needs a restart, and `rawr resume` opens a tab as it does with no window.
3. AGENTS.md gains a rule: bump `PROTOCOL` in the same change that alters a message or stops the daemon doing something a client relies on.
   A test pins the serialized shape of `hello` and `refused`.

## Capabilities

### New Capabilities

- `daemon-protocol`: which clients the daemon admits, and what a refused client does.

### Modified Capabilities

None.
[app-daemon][app-daemon] decision 3 and its requirement that a different binary replaces the daemon give way to this change: the binary no longer decides.

## Impact

1. Modules: `src/daemon.rs`, `src/daemon/link.rs`, `src/daemon/server.rs` and `src/app.rs` (the notice).
2. `testdata/daemon/`, the fixtures that pin the message shapes.
3. `AGENTS.md`, a new rule 6.
4. A running daemon of the release before this change compares builds, so the first windows of this release replace it once, as an upgrade does today.

[server]: ../../../../crates/rawr-daemon/src/server.rs
[link]: ../../../../crates/rawr-daemon/src/link.rs
[app-daemon]: ../2026-12-02-app-daemon/design.md
