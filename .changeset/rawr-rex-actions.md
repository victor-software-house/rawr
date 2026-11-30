---
rawr: patch!
---

`rawr setup rex` writes `rawr.lua` beside Rex's `init.lua` and adds `require("rawr")` to it.
The module defines the Rex actions `rawr_resume` and `rawr_status`, rendered from the commands' own arguments, so `rex do rawr_resume session=<id>` takes what `rawr resume` takes and fails the same way.
