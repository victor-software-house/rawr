## ADDED Requirements

### Requirement: Load syntax highlighting resources lazily

`rawr` SHALL defer initializing `syntect` syntax sets and highlighting themes until code highlighting is requested for a rendered block, and SHALL clear cached markdown lines on hibernation.

#### Scenario: Stand-in starts without decompressing syntax grammars

- **WHEN** `rawr --startup` opens in pane `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` and no code block is rendered
- **THEN** neither `two_face::syntax::extra_newlines()` nor `two_face::theme::extra()` is initialized

#### Scenario: First fenced code block loads syntax highlighting on demand

- **WHEN** a focused window renders a fenced Rust code block
- **THEN** `markup::code` initializes the syntax set and theme once and highlights the block

### Requirement: Hibernate unfocused windows and restore on focus

A `rawr` window SHALL track focus using DECSET 1004 (`Event::FocusGained` and `Event::FocusLost`) plus initial focus reported by the daemon, SHALL release screen buffers, histories, layout caches, and frame buffers when unfocused without leaving the alternate screen, and SHALL redraw immediately on focus or input.

#### Scenario: Stand-in hibernates on FocusLost

- **WHEN** a `rawr --startup` window receives `Event::FocusLost`
- **THEN** it drops its `ratatui` `Terminal` buffers, clears its `histories`, `layouts`, and markdown caches, invokes allocator reclamation, stops periodic animations, and keeps the alternate screen intact

#### Scenario: Hibernated stand-in wakes on FocusGained or input

- **WHEN** a hibernated `rawr --startup` window receives `Event::FocusGained`, a key press, or a mouse event
- **THEN** it recreates its `Terminal`, requests current transcript facts if stale, and draws a synchronized frame

#### Scenario: Background stand-in starts hibernated after initial frame

- **WHEN** `rawr --startup` starts in a Rex pane that is not the active window's `focused_block_id`
- **THEN** after drawing its initial summary frame, it enters hibernation and sends `ToDaemon::Visibility` with `Idle`

### Requirement: Zero timed wakeups on idle client connections

The daemon client link SHALL block on channel and socket I/O with no periodic `recv_timeout` polling loop while idle.

#### Scenario: Idle link wakes only on outbound message or disconnect

- **WHEN** a connected `rawr` window sends no requests and receives no messages from the daemon
- **THEN** its outbound writer thread blocks on `recv()` until a request is sent or shutdown is signaled

### Requirement: Scoped subscriptions, bounded caches, and fixed threads in `rawr daemon`

`rawr daemon` SHALL multiplex connected clients with a constant thread count independent of client count, SHALL send `StandIn` clients updates only for their own block when changed and active, SHALL pause closed-session scanning when no `Full` client is connected, and SHALL bound `hub.facts` memory with idle eviction.

#### Scenario: Unfocused stand-in receives no unrelated pane broadcasts

- **WHEN** a `StandIn` client for `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08` is `Idle` and another pane `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09` changes status
- **THEN** `rawr daemon` writes no `Panes` message to the stand-in's socket

#### Scenario: Closed-session scanner sleeps without Full clients

- **WHEN** only `StandIn` clients are connected to `rawr daemon`
- **THEN** `watch_closed` waits on its condition variable and performs no `~/.claude/projects` scans until a `Full` client connects

#### Scenario: Daemon evicts cached transcript readings when no active window remains

- **WHEN** all connected clients transition to `Idle` or disconnect
- **THEN** `rawr daemon` clears `hub.facts` and `hub.catalog` and reclaims allocator memory

### Requirement: Daemon protocol version carries client role and visibility

`PROTOCOL` in `src/daemon.rs` SHALL bump from `1` to `2`, `ToDaemon::Hello` SHALL declare client `role` (`Full` or `StandIn { block }`), `ToDaemon::Visibility` SHALL report `Active` or `Idle`, and `FromDaemon::Welcome` SHALL carry initial `focused` status when known.

#### Scenario: Protocol 2 handshake matches fixtures

- **WHEN** a client sends `ToDaemon::Hello` with `protocol: 2` and `role`
- **THEN** a protocol-2 daemon accepts it and responds with `FromDaemon::Welcome` including `view`, `carry`, and `focused`, matching `testdata/daemon/` fixtures
