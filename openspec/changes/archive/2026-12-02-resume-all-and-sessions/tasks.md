# Tasks

## 1. Resume every pane, list the recorded sessions, colour status

- [ ] 1.1 `rawr resume --all` (decision 1).
  Done when the scenarios of "A resume of every pane", "A pane that cannot take its resume is skipped", "One failure does not stop the others" and "--all takes nothing else" pass in CI.
- [ ] 1.2 `rawr status --sessions` (decision 2).
  Done when the scenario of "rawr status --sessions lists the recorded sessions" passes in CI.
- [ ] 1.3 The colours of `rawr status` and the `UNTITLED` constant (decisions 3 and 4).
  Done when the scenarios of "rawr status colours its words" and "A session with no title shows a hyphen" pass in CI.
- [ ] 1.4 The Rex action arguments `sessions` and `all` (decision 5).
  Done when the scenario of "The Rex actions follow the new commands" passes in CI, and the golden `rawr.lua` declares both.
