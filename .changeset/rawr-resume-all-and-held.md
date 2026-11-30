---
rawr: patch!
---

`rawr resume --all` resumes the newest session of every pane that has one, each in its own pane, and opens no tab.
It skips a pane whose session a running Claude holds, whose folder is gone, or whose shell is not at its prompt, reports every pane as resumed, skipped or failed, and exits non-zero when a resume failed.
`rawr held` lists every session the pane indexes hold, newest first in each pane, with its block ID and transcript path, and works while the Rex server is down.
`rawr status` colours its status words and mutes the placeholder title, which is now `Untitled`.
