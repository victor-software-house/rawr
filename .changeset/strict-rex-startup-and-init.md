---
rawr: patch!
---

`rawr --startup` now requires a positive Rex terminal environment (`TERM_PROGRAM=rex`, `REX_BLOCK`, `REX_SESSION`, and no IDE terminal markers) and verifies through Rex that the current process belongs to that pane's PTY before claiming the terminal.
Added `rawr init <bash|zsh|fish>` via `ctl-core` so each supported shell loads the guarded startup hook from one line.
