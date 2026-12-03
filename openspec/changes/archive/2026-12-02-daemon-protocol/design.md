# Design

## Context

[app-daemon][app-daemon] decision 3 made the handshake compare the binary, and considered a protocol version and rejected it: a rebuilt binary keeps its version, and the old daemon would serve old code.
`daemon::Build` is the path, size and modification time of the executable, and `serve` refuses a `hello` whose build differs from its own ([server.rs][server]).
The client answers a refusal by comparing modification times: a newer daemon stays and the window shows a stale link, an older daemon is asked to stop ([link.rs][link]).

mise installs each release under a new path, so every release makes every running window differ from the daemon its predecessor started, or the reverse.
The CLI's `link::exec_in` is refused, `rawr resume` opens a tab instead of telling the stand-in to resume, and windows of the two releases stop each other's daemons in turn.

## Decisions

### 1. A protocol version replaces the build check

`const PROTOCOL: u32` in `src/daemon.rs` names the version of `ToDaemon` and `FromDaemon`.
It starts at 1 for the messages as they are on `main` (operator, 2026-11-30).
`ToDaemon::Hello` gains `protocol`, with a serde default of 0, so a hello from a binary of before this change reads as protocol 0.
The daemon admits any client whose protocol equals its own, whatever the client's build.

Alternative: compare the package version.
It lost: every release bumps it, so it refuses as often as the build check.

### 2. What a refused client does

`FromDaemon::Refused` carries the daemon's protocol, with a serde default of 0 (operator, 2026-11-30).

1. The client's protocol is newer: the client sends `shutdown`, waits for the socket to go quiet and starts its own daemon, as it does today.
   The daemon honours `shutdown` from a refused client only when that client's protocol is newer, so a client of before this change, which reads as 0, cannot stop it.
2. The client's protocol is older: it never stops the daemon.
   The window keeps its reconnect backoff, shows a notice that a newer rawr runs and the window needs a restart, and shows the link as stale.
   `link::exec_in` answers false, so `rawr resume` falls through to a tab as it does when no window of this release can be reached.

The notice is a new `Incoming::Notice` that the link delivers on each refused attempt, so the next key press does not clear what stays true until the window restarts.
The reason on a stale link is not drawn today, so the old refusal text never reached the user.

Alternative: draw the stale link's reason.
It lost: it changes the view for every stale link, and a notice is what the window already shows for a failure.

### 3. Build stays in the hello and the refusal

A daemon from before this change reads `build` from every hello, and closes the connection of one that lacks it.
A client of this release that dropped the field would then see the old daemon close the connection, never reach the refusal, and never replace it.
With `build` kept, the old daemon refuses the client with its build and no protocol, which reads as 0, and the client replaces it.

`refused` keeps `build` for the commands of before this change.
Their `rawr resume` parses a refusal, and `link::exec_in` answers false, so the resume opens a tab.
A refusal without `build` fails that parse, `exec_in` returns an error, and `resume::try_place` passes it on, so the old `rawr resume` exits with an error instead.

`welcome` loses `build`, since no client reads it: a client of before this change is refused, so never welcomed.
Nothing else reads `build` now.
It can go once no daemon or command of before this change can still run.

### 4. Bump PROTOCOL with the message

AGENTS.md rule 6 says to bump `PROTOCOL` in the same change whenever a `ToDaemon` or `FromDaemon` message changes shape or meaning, or the daemon stops doing something a client relies on.
A test serializes `hello` and `refused` and compares them to fixtures under `testdata/daemon/`, so a change of shape without an edit to `PROTOCOL` shows in review as a fixture change beside no change to the constant (operator, 2026-11-30).

The cost of decision 1 is that a rebuilt binary of the same protocol now meets the daemon of its predecessor, which serves the old code.
The rule is what keeps that safe, and a developer who changes the daemon's behaviour restarts it or bumps the version.

## Repository rules that change

1. New rule 6: the protocol version and when to bump it.

[app-daemon]: ../2026-12-02-app-daemon/design.md
[server]: ../../../../crates/rawr-daemon/src/server.rs
[link]: ../../../../crates/rawr-daemon/src/link.rs
