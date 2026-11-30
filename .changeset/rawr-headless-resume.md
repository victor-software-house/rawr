---
rawr: patch!
---

`rawr resume <session>` resumes a Claude Code session by its ID with no terminal.
It types the resume into the pane that recorded the session when that pane's own shell waits at its prompt, else it opens a new tab that takes no focus.
`--pane` names the pane, `--tab` always opens a tab, and `--show` brings the tab into view.
It reports the session, the Rex session and the block it runs in, and fails when an agent already holds the session or another resume of it is running.
Each `rawr status` row now names its session ID and block ID.
