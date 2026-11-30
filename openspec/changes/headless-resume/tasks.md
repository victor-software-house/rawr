# Tasks

## 1. Check Rex

- [x] 1.1 Check how `rex do` treats a Lua action's arguments and errors on a second server.
  2026-11-30 UTC: the results are the design's points 1 to 5.

## 2. ctl-core 0.8

- [x] 2.1 Move to ctl-core 0.8.0-rc.3 with `input-document` and `input-json`, and drop `ellipsis_column` from `rawr status` (RAWR-027).
  Done when CI passes and `rawr status` wraps the title at 80 columns.
  2026-11-30 UTC: [#62][pr-62] passed [CI][run-62], with a test that renders a long title at 80 columns and finds every word.

## 3. Resume

- [x] 3.1 `rawr resume <session>` with `--pane`, `--tab` and `--show`, and the IDs in `rawr status` (decision 1).
  Done when the scenarios of "A resume by session ID needs no terminal" and "rawr status names what to resume" pass in CI.
  2026-11-30 UTC: [#63][pr-63] passed [CI][run-63]; tests cover the pane path against a fake Rex server, the tab choice, the refusal of a live session and the status IDs.

## 4. Rex module

- [x] 4.1 `rawr.lua` rendered from the Clap command tree, and `rawr setup rex` writing it (decision 2).
  Done when the scenarios of "The Rex actions match the commands" pass in CI, and `rex do rawr_resume` and `rex do rawr_status` run on a second Rex server.
  2026-11-30 UTC, partial: CI builds no macOS binary for a pull request, so the second server (Rex 0.1.0-preview.21) ran the `rawr.lua` that `rawr setup rex` wrote on a Linux build box.
  Its `bin` pointed at a stand-in script that echoes its arguments, stdin and `REX_SESSION`, and replays the JSON error rawr printed there for `session=not-a-uuid`.
  `rex do rawr_status` exited 0 with `status --input - --input-format json --format json`, and `rawr_resume id=x` exited 2 with `no argument named "id"`.
  `rawr_resume session=not-a-uuid` exited 1 with `<stdin> has 1 problem` and the session line, and `session=<uuid> tab=true` sent both keys and the action's session.
  2026-11-30 UTC: on macOS with the released 0.0.5 binary, `rawr setup rex` wrote `rawr.lua`; after a Rex config reload `rex do rawr_status` exited 0 with every pane's row, and `rex do rawr_resume session=not-a-uuid` exited 1 with `<stdin> has 1 problem` and the UUID message.

[pr-62]: https://github.com/victor-software-house/rawr/pull/62
[run-62]: https://github.com/victor-software-house/rawr/actions/runs/46340287027
[pr-63]: https://github.com/victor-software-house/rawr/pull/63
[run-63]: https://github.com/victor-software-house/rawr/actions/runs/46342794848
