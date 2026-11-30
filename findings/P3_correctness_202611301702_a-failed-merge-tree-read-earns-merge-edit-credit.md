---
id: AUDIT-FAILED-MERGE-TREE-READ-EARNS-MERGE-EDIT-CREDIT
severity: P3
disposition: deferred
category: correctness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1170
provenance: pre_existing
first_bad:
guard: the audit sequence's refusal guard, which takes a merge-tree status for a conflict only after both parents resolve and refuses on any other failure; it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge; until it merges, MAINTAINING.md step 5's read of the whole delta, which a NEEDS-ATTEST row still requires
---

# A failed merge-tree read earns merge-edit credit in the readiness audit

## Failure sequence

1. For each merge since the review, `scripts/pr-ready-audit.sh:1170-1172` run
   `git merge-tree --write-tree` on its two parents and, on any status but 0, set `merge_edits` to
   that merge; the comment there reads "a conflict, or a git too old for --write-tree: fail
   closed".
2. `:1193-1194` then set `moved=merge-edits:` and the merge's id.
3. `:1400` counts `merge-edits:*` as a repair for every `fixed` row it reaches (a witnessed
   finding is blocked before it, at `:1328-1330`), so an unwitnessed `fixed` row raises no
   `fixed-but-head-unmoved` blocker, and `:532-533` print NEEDS-ATTEST.
4. `git merge-tree --write-tree` exits 1 for a conflict and also for an argument it cannot
   resolve. A read that failed for any reason but a conflict, where the movement read at `:1192`
   then succeeds, earns the credit a conflict resolution earns (read, not run); where that read
   fails too, as for want of trees, the audit exits 128 and gives none (below).

**How each step is known.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Read:** `:1170-1172`, `:1193-1194` and `:1400`.
- **Run at Git level:** the #433 design note's experiment E4, Git 2.43.0, a throwaway repository:
  a clean merge exits 0, a conflict 1, and an unresolvable argument 1
  (`~/selfhost-design-20261127/audit-movement-read-experiments/run.log:26-29`, SHA-256
  `dbb0d9b6cc47b3f5746a1bbae0d082d98f1679da67fc14b6cf08b40a1dff4309`).
- **Reported:** #433's round-four regression pass found that when trees are unavailable the audit
  at `3b04c1d7` exits 128, so that route gives no credit
  (`~/selfhost-auditgate-20261125/evidence/review-regression-9740f68.md:5`, SHA-256
  `d9f9e40e34a7a4960be678ddbcaa72656da68fa0818bbb02e4c41bf1c41d6060`). The credit needs
  `merge-tree` to fail alone.
- **Not run:** the audit under any failed `merge-tree`, a Git without `--write-tree` among them.

## Why P3 correctness

Graded by ruling r150: the credit needs `merge-tree` to fail while every other read succeeds;
for want of trees the audit exits 128 and gives none.

## What the change that takes this up should do

- Take a `merge-tree` status for a conflict only after both parents resolve, and refuse on any
  other failure.
- Keep a conflict resolution's NEEDS-ATTEST.
