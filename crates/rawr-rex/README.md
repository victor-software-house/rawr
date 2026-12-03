# rawr-rex

Rex WebSocket control protocol client (`rex.control.v1`, API revision 13), event stream, pane status queries, prompt-box draft detection, and pane navigation helpers for [rawr](https://github.com/victor-software-house/rawr).

## Install

```sh
cargo add rawr-rex
```

## Example

```rust
use rawr_rex::{Client, Endpoint};

let endpoint = Endpoint::from_environment()?;
let mut client = Client::connect(&endpoint)?;
for session in client.sessions()? {
    let blocks = client.blocks(&session)?;
    println!("{}: {} blocks", session.id, blocks.len());
}
```

## Documentation

Full API documentation is published at [docs.rs/rawr-rex](https://docs.rs/rawr-rex).
