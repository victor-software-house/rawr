# Tasks

## 1. Check Rex

- [x] 1.1 Check how `rex do` treats a Lua action's arguments and errors on a second server.
  2026-11-30 UTC: the results are the design's points 1 to 5.

## 2. ctl-core 0.8

- [x] 2.1 Move to ctl-core 0.8.0-rc.3 with `input-document` and `input-json`, and drop `ellipsis_column` from `rawr status` (RAWR-027).
  Done when CI passes and `rawr status` wraps the title at 80 columns.
  2026-11-30 UTC: [#62][pr-62] passed [CI][run-62], with a test that renders a long title at 80 columns and finds every word.

## 3. Resume

- [ ] 3.1 `rawr resume <session>` with `--pane`, `--tab` and `--show`, and the IDs in `rawr status` (decision 1).
  Done when the scenarios of "A resume by session ID needs no terminal" and "rawr status names what to resume" pass in CI.

## 4. Rex module

- [ ] 4.1 `rawr.lua` rendered from the Clap command tree, and `rawr setup rex` writing it (decision 2).
  Done when the scenarios of "The Rex actions match the commands" pass in CI, and `rex do rawr_resume` and `rex do rawr_status` run on a second Rex server.

[pr-62]: https://github.com/victor-software-house/rawr/pull/62
[run-62]: https://github.com/victor-software-house/rawr/actions/runs/46340287027
