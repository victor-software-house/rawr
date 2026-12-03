# Design

## Context

Profiling live `rawr` processes on macOS 27.2 (`footprint`, `vmmap`, `heap`, and `sample`) against commit [3eaad0c][head] pinpointed six concrete sources of idle memory, wakeups, and thread bloat:

1. [src/app.rs][app] calls `markup::load()` on every startup, spawning a thread that forces `two_face::syntax::extra_newlines()` and `two_face::theme::extra()` (decompressing all bat themes only to clone `MonokaiExtended`), costing ~2.4 MiB live heap and ~2.9 MiB of fragmented dirty pages (`49%` malloc fragmentation) in every stand-in.
2. [src/app/terminal.rs][terminal] permanently holds a 256 KiB `BufWriter<Stderr>` plus two `ratatui` screen buffers (~544 KiB total).
3. Every stand-in fetches up to `KEEP = 300` log entries and `300` activity entries immediately and keeps rendered lines in thread-local `DRAWN` (`CACHE = 4096`) and `app.layouts` forever.
4. `Screen::enter` enables `EnableFocusChange` (DECSET 1004), yet [src/app.rs][app] only clears hover on `Event::FocusLost` and ignores `Event::FocusGained`; unfocused windows never hibernate and re-request `ToDaemon::Facts` on every broadcast because `asked` resets to `None`.
5. [src/daemon/link.rs][link] runs a writer thread calling `outbox.recv_timeout(200ms)`, causing 5 wakeups per second per idle stand-in.
6. [src/daemon/server.rs][server] spawns 5 OS threads per connected client (reader, writer, facts, pages, searches), never evicts `hub.facts` while any client stays connected, broadcasts all panes to stand-ins on every status event, and scans `~/.claude/projects` every 15 seconds even when zero full windows are open.

## Decisions

### 1. Load syntect grammars and themes lazily

Remove eager `markup::load()` from [src/app.rs][app].
`SYNTAXES` and `THEME` initialize on first `markup::code()` call only when a fenced code block is actually highlighted for an active view.
Clear and shrink the thread-local `DRAWN` cache on hibernate.

- Alternative: move syntax highlighting into `rawr daemon` and serialize styled spans over the socket.
  Rejected because serializing per-token RGB styles bloats daemon JSON traffic and complicates width-dependent wrapping while lazy loading already eliminates 100% of syntax heap in unfocused stand-ins.

### 2. Hibernate unfocused windows without leaving the alternate screen

Track focus via a dedicated `Visibility` enum (`Active` or `Idle`), updated on `Event::FocusGained` and `Event::FocusLost` (plus user key, mouse, paste, or resize events).
A `Screen` keeps its `Terminal` in an `Option<Terminal<FrameWriter>>` where `FrameWriter` buffers one frame into a temporary `Vec<u8>` during `draw()` and drops it right after flushing to `stderr`.
When a window transitions to `Visibility::Idle`:

1. Drop `Terminal` (freeing both `ratatui` cell buffers) without calling `leave()`, so Rex keeps the last drawn screen visible in tabs and thumbnails.
2. Clear and shrink `histories`, `app.layouts`, and `markup`'s `DRAWN` cache.
3. Call OS allocator trim (`malloc_zone_pressure_relief(NULL, 0)` on macOS, `malloc_trim(0)` on glibc) behind a safe `memory::reclaim()` helper so freed pages return to the kernel.
4. Suppress periodic spinner/fade timers and defer incoming pane updates until `Visibility::Active` returns.

On `Visibility::Active`, the window recreates `Terminal`, queues `Clear(ClearType::All)` inside `BeginSynchronizedUpdate` so the empty diff baseline matches the real screen with no stale glyphs, requests fresh facts if needed, and draws one synchronized frame.
Untouched stopped stand-ins that have not yet received `FocusGained` or user input also transition to `Visibility::Idle` after a 5-second grace period so panes in background Rex sessions that never receive `FocusLost` hibernate automatically.

- Alternative: keep `Terminal` and `BufWriter` allocated across idle periods and drop only `histories`.
  Rejected because the permanent 256 KiB `BufWriter` and two 272 KiB `ratatui` cell buffers alone account for ~800 KiB of dirty heap per stand-in.
- Alternative: leave the alternate screen while hibernating.
  Rejected because leaving the alternate screen flashes the underlying shell prompt in Rex tab previews and multi-pane layouts.

### 3. Eliminate timed polling in the client daemon link

Replace `outbox.recv_timeout(200ms)` in [src/daemon/link.rs][link] with a blocking `recv()` loop over an explicit `Outbound` enum (`Send(ToDaemon)` or `Stop`).
When the reader exits, it sends `Outbound::Stop` to wake the writer immediately, reducing idle wakeups per stand-in from 5 per second to 0.

- Alternative: keep `recv_timeout` with a longer interval such as 5 seconds.
  Rejected because any polling timer still wakes every stand-in periodically and delays reconnect cleanup; `rust-projects` requires event-driven blocking with zero polling.

### 4. Bump `PROTOCOL` from 1 to 2 for client role and visibility

Extend `ToDaemon::Hello` in [src/daemon.rs][daemon] with `role: Role` (`Full` or `StandIn { block }`) and add `ToDaemon::Visibility { visibility: Visibility }`.
Extend `FromDaemon::Welcome` with `focused: Option<bool>` derived from Rex `session.view` (`active_window_id` and `focused_block_id`) when `here` is present, so a stand-in launched in a background tab starts hibernated immediately after its first frame instead of waiting for a `FocusLost` event that never arrives.
Update `testdata/daemon/` fixtures and unit tests per `AGENTS.md` rule 6.

- Alternative: keep `PROTOCOL = 1` with optional defaulted serde fields.
  Rejected because `AGENTS.md` rule 6 requires bumping `PROTOCOL` whenever a `ToDaemon` or `FromDaemon` message changes shape or meaning, ensuring newer stand-ins replace an older daemon that lacks scoped routing.

### 5. Replace 5-threads-per-client in `rawr daemon` with `poll` multiplexing and shared bounded workers

Refactor [src/daemon/server.rs][server] to:

1. Multiplex all accepted client `UnixStream` sockets (non-blocking reads, bounded per-client outbound queues, writable interest only while queued bytes remain) on a single `poll` thread using `rustix::event::poll` (version `1.1.6` is already in [Cargo.toml][cargo]; enable its `event` feature alongside `process`) woken via a non-blocking socket pair when background workers enqueue replies.
2. Run a fixed shared worker set (facts worker, pager worker, search worker) instead of spawning 3 worker threads per connected client, dropping daemon thread count from `5 * N + 4` to a constant ~7 threads regardless of pane count.
3. Scope broadcasts by `Role`: a `StandIn { block }` client receives only its own `Pane` (1 element, only when changed, deferred while `Visibility::Idle`); a `Full` client receives the complete pane list.
4. Pause `watch_closed()` on a `Condvar` whenever zero `Full` clients are connected, waking immediately when a `Full` window connects.
5. Evict `hub.facts` entries with a bounded LRU cap (16 entries) and clear all cached readings plus `hub.catalog` when zero `Visibility::Active` windows remain.
6. In [src/app/feed.rs][feed], cache `live_sessions()` by the modification time of `~/.claude/sessions` and refresh pane index files only when their block changed or file metadata advanced.

- Alternative: adopt `tokio` for async daemon I/O.
  Rejected because [Cargo.toml][cargo] has no async runtime today, `tokio` adds substantial binary size and compile time, and `rustix::event::poll` solves Unix-socket multiplexing with zero new dependencies.

## Risks / Trade-offs

- **macOS `malloc_zone_pressure_relief` and glibc `malloc_trim` require `unsafe` FFI:** Confine both extern calls to a small `src/memory.rs` module with item-level `#[expect(unsafe_code, reason = "...")]` and `// SAFETY:` comments, keeping zero `unsafe` in application or daemon logic.
- **Protocol bump restarts older daemons once on upgrade:** Existing protocol-1 stand-ins will display the standard restart notice when a protocol-2 window replaces the daemon, matching the documented contract in `AGENTS.md` rule 6.
- **First frame after waking a hibernated stand-in redraws from scratch:** Dropping `Terminal` discards `ratatui`'s previous-frame diff buffer, so waking sends one full synchronized frame (~5 to 15 KiB) to Rex; this is imperceptible inside `BeginSynchronizedUpdate`/`EndSynchronizedUpdate` and saves 544 KiB per idle pane.

[head]: https://github.com/victor-software-house/rawr/commit/3eaad0c
[app]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app.rs
[terminal]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/terminal.rs
[link]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon/link.rs
[server]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon/server.rs
[daemon]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/daemon.rs
[feed]: https://github.com/victor-software-house/rawr/blob/3eaad0c/src/app/feed.rs
[cargo]: https://github.com/victor-software-house/rawr/blob/3eaad0c/Cargo.toml
