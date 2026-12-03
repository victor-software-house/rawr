# Output links

## ADDED Requirements

### Requirement: Paths and pull request URLs are hyperlinks

Where the pretty output shows hyperlinks, `rawr status` SHALL link the folder of each pane, and `rawr status --sessions` SHALL link each transcript.
`rawr show` SHALL link the session's folder and transcript, each pull request URL, and each absolute path in Changed files and Read files.
A link SHALL carry the text it was printed with, and SHALL add no width.

#### Scenario: A folder in rawr status

- **WHEN** `rawr status` prints a pane whose folder is `/work/shop` with colour forced
- **THEN** the folder cell is the text `/work/shop` inside a terminal hyperlink to `file:///work/shop`

#### Scenario: A pull request in rawr show

- **WHEN** `rawr show` prints a session that opened `https://github.com/acme/shop/pull/42` with colour forced
- **THEN** that URL is the text of a hyperlink to itself

### Requirement: What cannot be linked stays text

A path that is relative, or whose link is too long, SHALL print as plain text, with no error and no warning.

#### Scenario: A relative changed file

- **WHEN** `rawr show` prints the changed file `src/relative.rs` with colour forced
- **THEN** the path is printed with no hyperlink around it

### Requirement: Other outputs are unchanged

Without colour, and in JSON, the output SHALL be what it was before the links.

#### Scenario: JSON and plain text

- **WHEN** `rawr show` prints with `--format json`, or with colour off
- **THEN** the output has no escape sequence, and the JSON fields and values are the same as before
