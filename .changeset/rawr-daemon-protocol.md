---
rawr: patch!
---

From this release on, a rawr release that keeps the daemon protocol leaves the running rawr windows connected, so `rawr resume` still reaches a stand-in left open across the upgrade.
The first windows of this release replace the running daemon once.
A window of an older protocol shows a notice to restart and never stops a newer daemon; a window of a newer one replaces an older daemon.
