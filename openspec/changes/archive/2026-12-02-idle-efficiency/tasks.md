# Tasks

## 1. Lazy syntax highlighting and OS allocator reclamation

- [x] 1.1 Remove eager `markup::load()` from `src/app.rs` so `SYNTAXES` and `THEME` load lazily on first `markup::code()` call, and add `markup::clear_cache()` to clear and shrink `DRAWN`.
  Verify: unit tests in `src/app/markup.rs` confirm `clear_cache()` empties cached entries and `mise run verify` passes in CI.
  Evidence (2026-12-02 UTC): implemented in [PR 89][rawr#89] (`f017726`, `e94f8bd`); `verify / Verify` passed in [run 46979552041][run-89].
- [x] 1.2 Add `src/memory.rs` wrapping `malloc_zone_pressure_relief` (macOS) and `malloc_trim` (Linux glibc) behind a safe `reclaim()` function with `#[expect(unsafe_code, reason = "...")]` and `// SAFETY:` comments.
  Verify: unit test invokes `memory::reclaim()` safely and `mise run verify` passes in CI.
  Evidence (2026-12-02 UTC): implemented in [PR 89][rawr#89] (`f017726`); `memory::tests::reclaim_runs_without_error` passed in [run 46979552041][run-89].

## 2. Focus-aware client hibernation and zero-polling link

- [x] 2.1 Replace the permanent 256 KiB `BufWriter<Stderr>` in `src/app/terminal.rs` with a transient per-frame `FrameWriter`, and add `Screen::hibernate()` / lazy `Terminal` recreation without leaving the alternate screen.
  Verify: unit tests in `src/app/terminal.rs` verify `FrameWriter` flushes whole frames and drops its buffer capacity after flush, and `hibernate()` leaves `HELD` true.
  Evidence (2026-12-02 UTC): implemented in [PR 89][rawr#89] (`f017726`) with post-drop cursor hide in [PR 90][rawr#90] (`a23bbfa`); `verify / Verify` passed in [run 46981813516][run-90].
- [x] 2.2 Track `Visibility` (`Active` or `Idle`) in `src/app.rs` and `src/app/state.rs` on `Event::FocusGained`, `Event::FocusLost`, and user input; drop `histories`, `layouts`, `markup` cache, and `Screen` buffers on hibernate; stop resetting `asked = None` when the active pane's transcript did not change.
  Verify: unit tests in `src/app.rs` cover `FocusLost` hibernation, `FocusGained` wake, and unchanged `Panes` updates not re-requesting `Facts`.
  Evidence (2026-12-02 UTC): implemented in [PR 89][rawr#89] (`f017726`) and refined in [PR 90][rawr#90] (`a23bbfa`); `verify / Verify` passed in [run 46981813516][run-90].
- [x] 2.3 Replace the 200 ms `recv_timeout` polling loop in `src/daemon/link.rs` with a blocking `recv()` loop over an explicit `Outbound` channel enum (`Send` or `Stop`).
  Verify: existing and new tests in `src/daemon/link.rs` pass with zero polling timeouts in `src/daemon/link.rs`.
  Evidence (2026-12-02 UTC): implemented in [PR 89][rawr#89] (`f017726`, `e94f8bd`); `pump_exits_promptly_when_the_peer_closes_without_polling` passed in [run 46979552041][run-89].

## 3. Protocol v2, multiplexed daemon, scoped broadcasts, and bounded caches

- [x] 3.1 Bump `PROTOCOL` from `1` to `2` in `src/daemon.rs`, add `Role` (`Full` or `StandIn`), `Visibility` (`Active` or `Idle`), `ToDaemon::Visibility`, and `FromDaemon::Welcome { focused }`, and update `testdata/daemon/` fixtures and shape tests.
  Verify: protocol shape tests in `src/daemon.rs` pass in CI.
  Evidence (2026-12-02 UTC): implemented in [PR 90][rawr#90] (`a23bbfa`); protocol shape and round-trip tests passed in [run 46981813516][run-90].
- [x] 3.2 Refactor `src/daemon/server.rs` to multiplex client sockets on one `rustix::event::poll` loop plus shared bounded workers, scope broadcasts to `StandIn` clients' own block only when active, pause `watch_closed` via `Condvar` when zero `Full` clients are connected, bound `hub.facts` with LRU and idle eviction, and detect initial focus from Rex `session.view`.
  Verify: daemon unit tests verify scoped stand-in delivery, idle broadcast suppression, `hub.facts` eviction, and `watch_closed` pause; `mise run verify` passes in CI.
  Evidence (2026-12-02 UTC): implemented in [PR 90][rawr#90] (`a23bbfa`, `src/daemon/cache.rs` and `src/daemon/server.rs`); all unit tests and `verify / Verify` passed in [run 46981813516][run-90].
- [x] 3.3 Cache `session::live_sessions()` by `~/.claude/sessions` directory mtime in `src/app/feed.rs` and refresh pane indices incrementally instead of re-reading every pane file on every status event.
  Verify: unit tests in `src/app/feed.rs` and `mise run verify` pass in CI.
  Evidence (2026-12-02 UTC): implemented in [PR 90][rawr#90] (`a23bbfa`); `live_cache_reuses_within_ttl_and_refreshes_past_ttl` and `verify / Verify` passed in [run 46981813516][run-90].
- [x] 3.4 Add a `.changeset/` patch fragment summarizing the stand-in memory reduction and daemon thread/CPU optimization.
  Verify: `mise run check:versions` and `mise run verify` pass in CI.
  Evidence (2026-12-02 UTC): `.changeset/rawr-idle-efficiency.md` added in [PR 90][rawr#90] (`a23bbfa`); `check:versions` and `verify / Verify` passed in [run 46981813516][run-90].

[rawr#89]: https://github.com/victor-software-house/rawr/pull/89
[rawr#90]: https://github.com/victor-software-house/rawr/pull/90
[run-89]: https://github.com/victor-software-house/rawr/actions/runs/46979552041
[run-90]: https://github.com/victor-software-house/rawr/actions/runs/46981813516
