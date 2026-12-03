---
rawr: patch!
---

Replaced `syntect`, `two-face`, and C `onig_sys` with pure-Rust `nishiki = "=0.2.0-rc.1"` (`all`, `themes`, `grammars`, `detect`), using pre-baked static `MONOKAI` tables in `.rodata` with zero runtime theme decompression and dropping the `RUSTSEC-2025-0141` (`bincode`) advisory exception.
