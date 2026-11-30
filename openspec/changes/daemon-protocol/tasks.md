# Tasks

## 1. Admit clients by protocol

- [ ] 1.1 `PROTOCOL`, the `protocol` fields of `hello` and `refused`, and the daemon's admission by protocol (decisions 1 and 3).
  Done when the scenarios of "The daemon admits a client by protocol" pass in CI.
- [ ] 1.2 A newer client replaces an older daemon, and an older client leaves a newer one and shows a notice (decision 2).
  Done when the scenarios of "A refused client replaces an older daemon or leaves a newer one" pass in CI.
- [ ] 1.3 AGENTS.md rule 6 and the fixtures that pin `hello` and `refused` (decision 4).
  Done when `mise run verify` passes in CI and the shape test fails when a field of `hello` or `refused` changes.
