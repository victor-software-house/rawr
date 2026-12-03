---
rawr: patch!
---

Split `rawr` into five publishable Cargo workspace crates under `crates/` (`rawr-core`, `rawr-rex`, `rawr-daemon`, `rawr-app`, and `rawr-cli` shipping the `rawr` binary) with `cargo-deny` wrapper bans isolating transport, terminal, syntax highlighting, and CLI dependencies.
