---
rawr: patch!
---

A resume no longer opens a new tab while the session's own pane still shows a rawr window.
`rawr resume` and the app's resume on a floating window ask the running daemon to tell the rawr window in that pane, such as the stand-in left after Claude exits, to replace itself with `claude --resume`.
`rawr resume --all` resumes such a pane instead of skipping it.
A pane that runs another program still gets a new tab, and `--all` still skips it.
