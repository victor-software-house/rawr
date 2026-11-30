---
rawr: patch!
---

`rawr held` is now `rawr status --sessions`, which lists every session the panes recorded, running or stopped, newest first in each pane, with its block ID and transcript path, and works while the Rex server is down.
Its JSON outcome is `sessions` instead of `held`, and the Rex action `rawr_held` is gone: `rawr_status` takes `sessions`.
