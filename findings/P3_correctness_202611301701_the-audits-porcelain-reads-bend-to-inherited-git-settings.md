---
id: AUDIT-PORCELAIN-READS-BEND-TO-INHERITED-GIT-SETTINGS
severity: P3
disposition: deferred
category: correctness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1192
provenance: pre_existing
first_bad:
guard: the audit sequence's plumbing reads, which replace the porcelain reads at lines 1176-1177, 1185 and 1192; it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# The readiness audit's porcelain reads bend to Git settings inherited from the environment

## Failure sequence

1. The audit reads Git through porcelain commands: the movement read,
   `git log --no-merges --name-only` (`scripts/pr-ready-audit.sh:1192`), the merge check's
   `git diff` of each side (`:1176-1177`), and the gate-edit check's `git diff --name-only`
   (`:1185`).
2. Porcelain output follows the configuration and environment of whoever runs the audit. A pull
   request cannot set them.
3. Under each setting in the table below, a read's output changes, and with the movement read the
   audit's result changes too.

| setting | read | level | result, beside the default's |
|---|---|---|---|
| `core.quotePath=false` | `:1192` | run on the audit | adding `findings/P3_correctness_202611290200_naïve-note.md` reads READY `moved=ledger-only` (`results.md:33`); by default NEEDS-ATTEST `moved=repairs` (`:21`). With an unrelated `fixed` row: NOT-READY with `fixed-but-head-unmoved` (`:34`); by default NEEDS-ATTEST, no blocker (`:22`) |
| `diff.renames=false` | `:1192` | run on the audit | a source file moved into the ledger is listed by both ends, `findings/lib.md` and `src/lib.rs` (`results.md:97-99`); by default by its destination alone (`:89-90`). #451's harness, with `master`'s audit in place of its own, passes, exit 0 (`:104`); by default it fails five fixture lines, exit 1 (`:103`) |
| `diff.relative=true`, the audit run from the ledger directory | `:1192` | run at Git level; reported on the audit | a finding addition is listed by its bare name, `new.md` (the note's E2, `run.log:15`). #433's round-four regression pass reported that the audit at `3b04c1d7` "required attestation" for a valid finding addition (`review-regression-9740f68.md:11`) |
| the same, on a commit that touches only a path outside the ledger | `:1192` | run at Git level, by this record's lane | the read lists nothing and exits 0 (`scratch-diff-relative/run.log:5-6`, below). An empty list reads `merges-only` (`:1195-1196`), read, not run |
| `GIT_EXTERNAL_DIFF=true` | `:1176-1177` | run at Git level | `git diff` of one pair of revisions prints nothing and hashes to the empty blob's id, `e69de29b…`, where by default it hashes the patch (the note's E9, `run.log:57-63`); that both sides of the check then hash alike is read, not run. `:1173` still requires the merge's tree to be Git's own merge of its parents (read) |

**Where each run is.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Run on the audit:** #451's round-one witnesses ran `f71d591a`'s audit on throwaway
  repositories, with GitHub stubbed, on 2026-11-29 from 13:27:00Z to 13:28:14Z
  (the times: `~/selfhost-audit-rename-20261129/evidence/round1-triage.md:7-8`; the results:
  `~/selfhost-audit-rename-20261129/evidence/round1-witnesses/results.md`; its `SHA256SUMS` checks
  OK on 2026-11-30). Part A holds the `core.quotePath` rows and Part B the `diff.renames` listings
  and harness runs.
- **Run at Git level:** the #433 design note's experiments, Git 2.43.0, throwaway repositories
  (`~/selfhost-design-20261127/audit-movement-read-experiments/run.log`, SHA-256
  `dbb0d9b6cc47b3f5746a1bbae0d082d98f1679da67fc14b6cf08b40a1dff4309`).
- **Run at Git level, by this record's lane:** on 2026-11-30 at 16:54:24Z, Git 2.43.0,
  a throwaway repository, `diff.relative=true` inherited through `GIT_CONFIG_COUNT`, the movement
  read run from the ledger directory on a reviewed commit followed by one that changes only
  `src/lib.rs` (`~/selfhost-findings-20261130/evidence/scratch-diff-relative/run.log`, SHA-256
  `6cfe9a9f401663691a42a9c5391b8494bcf3f8846cbbb719f2d7b6cf461ca5a2`; its script
  `~/selfhost-findings-20261130/scripts/scratch-diff-relative.sh`): from the top, and from the
  ledger directory with no setting, it lists `src/lib.rs` (`:3-4`).
- **Reported:** #433's round-four regression pass
  (`~/selfhost-auditgate-20261125/evidence/review-regression-9740f68.md`, SHA-256
  `d9f9e40e34a7a4960be678ddbcaa72656da68fa0818bbb02e4c41bf1c41d6060`).
- **Not run:** the read at `:1185` under any setting; the read at `:460` under any setting but
  `diff.renames=false`. Under that one, #451's harness, which calls `finding_file_count` and so
  makes the read at `:460` (`c5f6e395:.github/scripts/test-pr-ready-audit.sh:7818-7819`), passed
  with `master`'s audit in place of its own (`results.md:104`).

## Why P3 correctness

Graded by ruling r150, which files the note's porcelain reads and ruling r136's inherited settings
as this one finding: the settings are the environment of whoever runs the audit, and a pull request
cannot set them.

## Related, not the same

`AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW`
(`findings/P2_security-trust_202611280753_a-push-that-moves-a-file-into-the-finding-ledger-keeps-the-review.md`):
with no setting, the same read lists only a rename's destination.

## What the change that takes this up should do

- Read Git through plumbing whose output these settings do not change, in place of the reads at
  `:1176-1177`, `:1185` and `:1192`.
- Keep each setting above as a case.
