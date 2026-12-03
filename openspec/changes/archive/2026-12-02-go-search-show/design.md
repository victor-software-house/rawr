# Design

## Context

The app's operations that act outside its own window already have one function each: the daemon's `go_to` shows a pane ([actions.rs][actions]), its search thread runs the catalog functions ([server.rs][server]), and the window reads transcript facts from `app::facts` ([facts.rs][facts]).
[headless-resume][headless-resume] gave resume and status their commands.
The operator chose three more, and asked that the command line be the headless version of the app (operator, 2026-11-30).

## Decisions

### 1. The go-to code moves to `go.rs`, and the daemon calls it

`reveal`, `shown` and the window lookup leave `daemon::actions` for `go.rs`, with `show_pane`, which reveals the pane, asks the Rex app to show it and checks that Rex now draws it.
`go_to` for a window with no floating hand-off calls `show_pane` with the window's own Rex session as `near`, and `take_over` calls `reveal` and `shown`.
`rawr go` calls `show_pane` with the pane's Rex session as `near`, which is what `go_to` passes when `here` is none.
The daemon's calls and their order do not change.

`rawr go` finds the pane with `resume::locate`, and its Rex session with `resume::session_of`, which becomes crate-visible.
It talks to the Rex server and never to the daemon, so it needs no window.

Alternative: call `go_to` with no window and a made-up view number.
It lost: the function is private to the daemon, and the view number would name a hand-off that never happens.

### 2. `go` shows a pane and never resumes

The app's `g` on a closed pane resumes its session instead.
`rawr go` fails with the reason when no pane recorded the session, or no Rex session has the pane.
`rawr resume` is the command for a resume, and AGENTS.md rule 4 says nothing resumes without the user's choice (operator, 2026-11-30).

Alternative: fall back to a resume.
It lost: a command named `go` that starts `claude` would surprise a script.

### 3. `search` calls the daemon's catalog functions

`search::run` calls `catalog::load` with no live sessions, `terms`, `hits` and `deep`, in the daemon's order, with no matcher of its own.
`deep` takes the whole catalog at once, where the daemon feeds it four transcripts at a time to send results as they come, and its `stale` check never fires.
Words that are all blank find nothing, as the daemon answers an empty query, because `catalog::search` with no terms returns every session.
`--pane` ranks first the sessions `session::resumable` reads from that pane's index, as the feed builds each pane's sessions.
A pane with no index ranks nothing first.

Alternative: ask the daemon for the hits.
It lost: it needs a running daemon and a window's request ID, and the command must work with neither.

### 4. `show` reads the whole transcript with the daemon's reader

`show::run` reads the transcript with `Reading::catch_up` and `step_back` until every line is read, as the daemon's fact thread does, and lets the task list Claude Code keeps win over the calls', as it does.
The title comes from `session::transcript_title`, as `status` reads it.

The report has the fields the panel's overview and files tab show, and the transcript's path.
It leaves out the conversation and activity lists, which are the panel's other tabs and which the counts summarize.
JSON carries `files_changed` and `files_read` whole, each file with its count; the pretty view leaves a changed file out of the read list, as the files tab does, so it shows once.
Timestamps stay as the transcript writes them, since the app's relative times (`5m ago`) are view code and change on every run.

Alternative: serialize `Facts`.
It lost: `Facts` carries up to 600 conversation and tool entries, which a report of what the panel shows does not need.

### 5. The map from an action to its command has no wildcard arm

`app::commands::command` matches every `Action`: `Resume` to `resume`, `GoTo` to `go`, `Search` to `search`, `OpenFile` to `show`, and none for `None`, `Quit`, `FilterFolder` and `Wheel`, which change only the window's own view.
`OpenFile` maps to `show` because its file list names the files, and `open <path>` then opens one.
A new `Action` does not compile until it is listed.
Nothing calls the function outside tests, so it carries an expectation of `dead_code` in a non-test build, as `rex::events` does.
A test checks each name it returns against the Clap tree.

Alternative: a map in the test module only.
It lost: `cargo build` would pass with a new action unmapped.

### 6. The Rex actions come from the command line

`rex::module::ACTIONS` lists `go`, `search` and `show`.
`search`'s `words` is a required array: ctl-core 0.8.0-rc.3 turns a list for a positional with several values into the positional arguments after `--` (`app/document/encode.rs`).

## Repository rules that change

1. Rule 3: `rawr go`, `rawr search` and `rawr show` run with no terminal and write their result to stdout.

[actions]: ../../../../crates/rawr-daemon/src/actions.rs
[server]: ../../../../crates/rawr-daemon/src/server.rs
[facts]: ../../../../crates/rawr-core/src/facts.rs
[headless-resume]: ../2026-12-02-headless-resume/design.md
