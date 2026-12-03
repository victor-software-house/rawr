# Proposal

## Motivation

`rawr status` and `rawr show` print folders, transcript files and pull request URLs.
A reader copies them into a file manager or a browser.
The maintainer asked for them to be clickable in the terminal (operator, 2026-11-30).

ctl-core 0.8.0-rc.4 added hyperlinks to its documents in [ctl-core PR 362][ctl-core-362].
So rawr only has to say which text is a link.

## Changes

1. The folder cell of `rawr status` links to the folder.
2. The transcript cell of `rawr status --sessions` links to the transcript file.
3. `rawr show` links its Folder and Transcript rows, each pull request URL, and each path in Changed files and Read files when the path is absolute.
4. A path that cannot be linked, such as a relative one, prints as plain text, as it does today.
5. `Cargo.toml` pins ctl-core `=0.8.0-rc.4`.

## Capabilities

### New Capabilities

- `output-links`: which text of rawr's pretty output is a hyperlink.

### Modified Capabilities

None.

## Impact

1. Modules: `src/status.rs`, `src/status/sessions.rs`, `src/show.rs`, and two helpers in `src/session.rs`.
2. No change to the JSON output, the app, the daemon or the stored state.

[ctl-core-362]: https://github.com/victor-software-house/ctl-core/pull/362
