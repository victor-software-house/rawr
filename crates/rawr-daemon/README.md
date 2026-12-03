# rawr-daemon

Shared Unix-socket daemon, single-thread `poll` client multiplexer, bounded LRU transcript cache, live Rex feed, headless session resume, and safe idle session suspension for [rawr](https://github.com/victor-software-house/rawr).

## Install

```sh
cargo add rawr-daemon
```

## Example

```rust
use std::time::Duration;

use rawr_daemon::suspend::{BusyPolicy, DraftPolicy, Mode, Options, idle};

let options = Options {
    busy: BusyPolicy::Refuse,
    draft: DraftPolicy::Skip,
    mode: Mode::DryRun,
    grace: Duration::from_secs(5),
};
let candidates = idle(Duration::from_hours(24), options)?;
println!("{} idle panes", candidates.len());
```

## Documentation

Full API documentation is published at [docs.rs/rawr-daemon](https://docs.rs/rawr-daemon).
