---
rawr: patch!
---

Unfocused `rawr --startup` stand-ins now hibernate their screen buffers, markdown caches, and transcript histories without leaving the alternate screen, load syntax highlighting lazily, and stop polling every 200 ms while idle.
`rawr daemon` multiplexes client sockets on a single `poll` loop with shared workers, scopes updates for stand-ins to their own pane when active, pauses closed-session scans when no full window is open, and evicts cached transcripts when idle.
The daemon protocol moves to version 2, so the first window of this release replaces the running daemon once.
