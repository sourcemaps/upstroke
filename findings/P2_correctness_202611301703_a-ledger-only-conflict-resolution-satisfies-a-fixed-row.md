---
id: PR433-LEDGER-ONLY-MERGE-SATISFIES-FIXED-ROW
severity: P2
disposition: deferred
category: correctness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1193
provenance: pre_existing
first_bad:
guard: the audit sequence's merges change, under which merge edits earn no repair credit (ruling r121 item 2, answer 7); it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge; until it merges, MAINTAINING.md step 5's rule that a merge with a conflict resolution is reviewed again
---

# A merge that resolves a conflict confined to one finding file satisfies a fixed row

## Failure sequence

1. A pull request's branch and its base each edit the same existing finding file.
2. Merging the base into the branch resolves a conflict in that file alone.
3. `scripts/pr-ready-audit.sh:1170-1173` find that the merge is not Git's own clean merge and set
   `merge_edits`, and `:1193-1194` set `moved=merge-edits:` and its id before any path is
   classified.
4. `:1400` counts that as a repair for every `fixed` row it reaches (a witnessed finding is blocked
   before it, at `:1328-1330`), so an unrelated, unwitnessed `fixed` row raises no
   `fixed-but-head-unmoved` blocker: NEEDS-ATTEST, though the merge changed only the ledger.

**How each step is known.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Reported, not re-run here:** #433's round-four frontier pass, reviewing against the merge base
  `3b04c1d7`, gave this sequence, "The branch and base edit the same existing finding -> the merge
  resolves only that file -> the audit assigns merge-edits before classifying the paths -> an
  unrelated unwitnessed fixed row receives repair credit despite the ledger-only rewrite.", and
  this witness: "The reviewed-to-head diff contained one M under findings/. Both audit revisions
  reported NEEDS-ATTEST with moved=merge-edits and no fixed-but-head-unmoved blocker for the
  unrelated row." (`~/selfhost-auditgate-20261125/evidence/review-frontier-9740f68.md:44-45`,
  SHA-256 `4cfc8014fce084b82512e6dc1a4b0f6e3c83b9554e6da106370ff12d584b6101`).
- **Read:** `master`'s `:1193-1194` and `:1400`.
- **Not run:** this record's lane ran nothing for it.

## Why P2 correctness

Raised P2 by #433's round-four frontier pass, which gives no category; `correctness` by ruling
r150. A severity moves only by a deliberate reclassification (`findings/README.md:24-25`), and the
trigger, two branches editing one finding file, is ordinary work.

## What the change that takes this up should do

- Give merge edits no repair credit (ruling r121 item 2, answer 7).
- Keep the pass's witness as a case: a conflict resolution confined to one finding file, beside an
  unrelated `fixed` row.
