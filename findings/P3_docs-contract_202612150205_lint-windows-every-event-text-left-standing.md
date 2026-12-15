---
id: PR521-LINT-WINDOWS-EVERY-EVENT-TEXT-LEFT-STANDING
severity: P3
disposition: deferred
category: docs-contract
pr: 521
reviewed_sha: 5c5be97be109d07ff6be8fcfbd7e57024f608149
location: .github/workflows/ci.yml:493
provenance: introduced_by_feature
first_bad: 5c5be97be109d07ff6be8fcfbd7e57024f608149
guard: next `docs-contract` cleanup sweep touching `.github/workflows/ci.yml` and `docs/internals/effects/tests/`
---

## Failure sequence

On a finding-record-only `pull_request` classified `findings_only` by `classify`, `lint-windows` is skipped by `HEAVY_GATE_CONDITION` and `merge-gate` accepts `skipped`. Four remaining sites still state that `lint (windows)` runs on current stable "on every event":

- `.github/workflows/ci.yml:492-494`
- `docs/internals/effects/tests/ci_model.md:850-851`
- `docs/internals/effects/tests/workflow.md:806-807`
- `src/effects/tests/workflow.rs:1069-1070`

(Also noted by the PR #521 Pair 2 regression lens under `PR521-LINT-WINDOWS-EVERY-EVENT-CLAIM-LEFT-STANDING`.)

## What the change that takes this up should do

Narrow `"on every event"` to `"on every full run"` (or `"on every push, merge-queue entry, and non-findings-only pull request"`) at the four sites above so the comments, internals notes, and diagnostic message match `HEAVY_GATE_CONDITION`.
