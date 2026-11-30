# Tasks

## 1. Check Rex

- [x] 1.1 Check how `rex do` treats a Lua action's arguments and errors on a second server.
  2026-11-30 UTC: the results are the design's points 1 to 5.

## 2. ctl-core 0.8

- [ ] 2.1 Move to ctl-core 0.8.0-rc.3 with `input-document`, `format-json` and `surface-model`, and drop `ellipsis_column` from `rawr status` (RAWR-027).
  Done when CI passes and `rawr status` wraps the title at 80 columns.

## 3. Resume

- [ ] 3.1 `rawr resume <session>` with `--pane`, `--tab` and `--show`, and the IDs in `rawr status` (decision 1).
  Done when the scenarios of "A resume by session ID needs no terminal" and "rawr status names what to resume" pass in CI.

## 4. Rex module

- [ ] 4.1 `rawr.lua` rendered from the command Surface, and `rawr setup rex` writing it (decision 2).
  Done when the scenarios of "The Rex actions match the commands" pass in CI, and `rex do rawr_resume` and `rex do rawr_status` run on a second Rex server.
