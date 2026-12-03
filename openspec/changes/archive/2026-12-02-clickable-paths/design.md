# Design

## Context

ctl-core 0.8.0-rc.4 lets a span point to a [`Link`][link].
The pretty output writes the span as a terminal hyperlink when colour is forced.
It does the same when the stream is a terminal that shows them.

Every other format prints the text alone.
`Text::file_link` builds a `file://` link from an absolute path, and refuses a relative or too long one.

## Decisions

### 1. Two helpers in session.rs

`session::path_text` and `session::url_text` return the `Text` of a path or a URL, linked when ctl-core accepts the link and plain otherwise.
The three modules that print paths call them, so the fallback is written once.

Alternative: call `file_link` in each cell.
It lost: three copies of the same fallback.

### 2. A refused link is plain text

A relative path or a link over the length limit prints as it did before (operator, 2026-11-30).
It raises no error and no warning, because the text is still the information, and only the click is missing.

Alternative: fail the command.
It lost: a missing link must not hide a session's facts.

### 3. The JSON output stays as before

The links live in the document, never in the serialized result, so the JSON tests do not change.

## Tests

The tests build the documents from the fixture session under `testdata/`, force colour, and compare the hyperlink sequences around the text.

[link]: https://docs.rs/ctl-text/0.8.0-rc.4/ctl_text/struct.Link.html
