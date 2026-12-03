## ADDED Requirements

### Requirement: The daemon admits a client by protocol

The daemon SHALL admit a client whose `hello` carries the daemon's protocol, whatever binary the client runs, and SHALL refuse a client with any other protocol, answering `refused` with its own.
A `hello` with no protocol SHALL read as protocol 0.

#### Scenario: Two builds, one protocol

- **WHEN** a client of build `/opt/rawr/1.2.3/bin/rawr` and a client of build `/opt/rawr/1.2.4/bin/rawr` both send `hello` with protocol 1 to a daemon of protocol 1
- **THEN** the daemon answers both `welcome`

#### Scenario: Another protocol

- **WHEN** a client sends `hello` with protocol 2, or with no protocol, to a daemon of protocol 1
- **THEN** the daemon answers `refused` with protocol 1 and admits no client

### Requirement: A refused client replaces an older daemon or leaves a newer one

A client refused by a daemon of an older protocol SHALL ask it to shut down, wait for its socket to go quiet, and start its own daemon.
A client refused by a daemon of a newer protocol SHALL NOT ask it to shut down, SHALL keep its reconnect backoff, and its window SHALL show a notice that a newer rawr runs and the window needs a restart.
The daemon SHALL act on `shutdown` from a refused client only when that client's protocol is newer than its own.

#### Scenario: A newer client, an older daemon

- **WHEN** a client of protocol 2 connects to a daemon that answers `refused` with protocol 1
- **THEN** the client sends `shutdown` and starts its own daemon once the old socket goes quiet

#### Scenario: An older client, a newer daemon

- **WHEN** a window of protocol 1 connects to a daemon that answers `refused` with protocol 2
- **THEN** the window sends no `shutdown`, shows the notice `a newer rawr runs; quit this window and open rawr again`, tries again after its backoff, and the daemon keeps running

#### Scenario: A resume reaches a stand-in of another build

- **WHEN** `rawr resume` asks a daemon of its own protocol and another build to tell the stand-in in block `block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e` to resume
- **THEN** the daemon answers that a window took the request, and no tab opens

#### Scenario: A resume with a newer daemon

- **WHEN** `rawr resume` asks a daemon of a newer protocol to tell a stand-in to resume
- **THEN** the daemon is not asked to shut down, `rawr resume` treats the pane as having no window, and a tab opens
