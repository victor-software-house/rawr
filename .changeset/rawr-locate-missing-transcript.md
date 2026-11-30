---
rawr: patch!
---

`rawr show`, `rawr resume` and `rawr go` no longer pick a session's newest pane-index entry when its transcript file does not exist.
They use the newest entry whose transcript exists, then the transcript Claude Code wrote under `projects`, and only then the newest entry.
