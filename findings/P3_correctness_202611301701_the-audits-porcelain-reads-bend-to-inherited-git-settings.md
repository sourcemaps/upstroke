---
id: AUDIT-PORCELAIN-READS-BEND-TO-INHERITED-GIT-SETTINGS
severity: P3
disposition: deferred
category: correctness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1230-1231 and :1239
provenance: pre_existing
first_bad:
guard: the audit sequence's plumbing reads, which replace the remaining porcelain `git diff` reads in the merge-in diff-hash check (`scripts/pr-ready-audit.sh:1230-1231`) and the gate-edit check (`:1239`); it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# The readiness audit's porcelain reads bend to Git settings inherited from the environment

## Failure sequence

1. Two reads in `scripts/pr-ready-audit.sh` still invoke porcelain `git diff`: the merge check's
   `git diff` of each side (`scripts/pr-ready-audit.sh:1230-1231`, formerly `:1176-1177` at
   `f1edf5c2`), and the gate-edit check's `git diff --name-only` (`:1239`, formerly `:1185`).
   *(The third read originally listed here — the porcelain `git log --no-merges --name-only`
   movement walk at `:1192` / `:1232` — was replaced with plumbing `git rev-list` + `git diff-tree`
   when `AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW` and `AUDIT-QUOTED-LEDGER-NAME-EARNS-REPAIR-CREDIT`
   were fixed.)*
2. Porcelain `git diff` output follows the configuration and environment of whoever runs the audit.
   A pull request cannot set them.
3. Under `GIT_EXTERNAL_DIFF=true`, the merge check's `git diff` output changes:

| setting | read | level | result, beside the default's |
|---|---|---|---|
| `GIT_EXTERNAL_DIFF=true` | `:1230-1231` (formerly `:1176-1177`) | run at Git level | `git diff` of one pair of revisions prints nothing and hashes to the empty blob's id, `e69de29b…`, where by default it hashes the patch (the note's E9, `run.log:57-63`); that both sides of the check then hash alike is read, not run. The `merge-tree` check still requires the merge's tree to be Git's own merge of its parents (read) |

**Where each run is.**

- **Run at Git level:** the #433 design note's experiments, Git 2.43.0, throwaway repositories
  (`~/selfhost-design-20261127/audit-movement-read-experiments/run.log`, SHA-256
  `dbb0d9b6cc47b3f5746a1bbae0d082d98f1679da67fc14b6cf08b40a1dff4309`).
- **Not run:** the gate-edit read at `:1239` (formerly `:1185`) under any setting; both remaining
  porcelain `git diff` reads (`:1230-1231` and `:1239`) also honour `diff.relative` when inherited
  from the environment or repository config (read, not run).

## Why P3 correctness

Graded by ruling r150, which files the note's porcelain reads and ruling r136's inherited settings
as this one finding: the settings are the environment of whoever runs the audit, and a pull request
cannot set them.

## Related, not the same

`AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW` (closed; formerly tracked under `findings/` and recoverable
from git history) and `AUDIT-QUOTED-LEDGER-NAME-EARNS-REPAIR-CREDIT` (closed together with it)
replaced the movement walk with plumbing `git rev-list` + `git diff-tree`.

## What the change that takes this up should do

- Read Git through plumbing whose output these settings do not change, in place of the remaining
  porcelain `git diff` reads at `:1230-1231` and `:1239`.
- Keep `GIT_EXTERNAL_DIFF=true` as a case.
