# Tasks

## 1. Show a pane from the command line

- [x] 1.1 `go.rs` owns the go-to code, `daemon::actions` calls it, and `rawr go` shows the pane that recorded a session (decisions 1 and 2).
  Done when the scenarios of "`rawr go` shows the pane that recorded a session" pass in CI, and `rg "fn reveal\(" src` finds only `src/go.rs`.
  2026-11-30 UTC: a pre-push run of `mise run test` passed `go::tests`, which play fake Rex scripts for a pane in another window, a zoom over the pane with a minimized layer, a pane that does not come into view, a pane in no Rex session, and a session no pane recorded.
  Not verified: a live Rex app, whose Remote Control setting the fake server does not model.

## 2. Search from the command line

- [x] 2.1 `rawr search` calls the catalog functions in the daemon's order, with `--pane` (decision 3).
  Done when the scenarios of "`rawr search` prints what the app's search box finds" pass in CI.
  2026-11-30 UTC: a pre-push run of `mise run test` passed `search::tests`, which read the fixture under `testdata/claude/` for a prompt match, a folder match, a transcript-only match, the pane's sessions first, and blank words.

## 3. Show a session from the command line

- [x] 3.1 `rawr show` reads the transcript with the daemon's reader and prints the panel's facts (decision 4).
  Done when the scenarios of "`rawr show` prints what the app's session panel shows" pass in CI.
  2026-11-30 UTC: a pre-push run of `mise run test` passed `show::tests`, which compare the JSON of the fixture session field by field and check the order of the pretty view.

## 4. Map actions to commands and Rex actions

- [x] 4.1 `app::commands::command` maps every `Action` with no wildcard arm, and the Rex module lists the three commands (decisions 5 and 6).
  Done when the scenarios of "Every app action names the command that does the same" and "The Rex actions include the three commands" pass in CI.
  2026-11-30 UTC: a pre-push run of `mise run test` passed `app::commands::tests`, which check each name against the Clap tree, and `rex::module::tests`, which check the golden `rawr.lua` and the arguments of the three actions.
  Not verified: `rex do rawr_search` in a Rex server, which this change did not start.
- [x] 4.2 AGENTS.md rule 3, the README, the help text and the golden `rawr.lua`.
  Done when `mise run verify` passes in CI.
  2026-11-30 UTC: a pre-push run passed `mise run format`, `lint` and `test`, and `format:toml`, `lint:md`, `lint:typos`, `specs`, `specs:budget`, `check:features`, `deny` and `deps`.
