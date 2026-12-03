# rawr-app

Ratatui terminal user interface for [rawr](https://github.com/victor-software-house/rawr): live Rex panes, Claude session transcripts with `nishiki` syntax highlighting, smooth frame-paced scrolling, and low-footprint stand-in hibernation.

## Install

```sh
cargo add rawr-app
```

## Example

```rust
use rawr_app::{Mode, run};

if let Some(agent) = run(None, &Mode::Full)? {
    println!("resume {} in {}", agent.session_id, agent.cwd);
}
```

## Documentation

Full API documentation is published at [docs.rs/rawr-app](https://docs.rs/rawr-app).
