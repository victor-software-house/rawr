# rawr-core

Core domain logic for [rawr](https://github.com/victor-software-house/rawr): pane indexes, Claude Code session discovery, transcript facts parsing, search catalog, configuration, setup helpers, and daemon wire protocol types.

## Install

```sh
cargo add rawr-core
```

## Example

```rust
use rawr_core::index::BlockId;
use rawr_core::session::SessionId;

let block = BlockId::try_new("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08")?;
let session: SessionId = "11111111-2222-4333-8444-555555555555".parse()?;
println!("{} -> {}", block.file_name(), session);
```

## Documentation

Full API documentation is published at [docs.rs/rawr-core](https://docs.rs/rawr-core).
