---
id: PR433-NONREGULAR-ADDITION-KEEPS-REVIEW
severity: P2
disposition: deferred
category: correctness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1218
provenance: pre_existing
first_bad:
guard: the audit sequence's additions-only change, under which only a regular file is a finding addition (ruling r121 item 2, answer 4); it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge; until it merges, the operator's rule (rulings r20 step 6, r104 and r150) that a ledger-only delta is enqueued only where git diff --raw --no-renames shows additions alone, all under findings/, each a regular file
---

# A symlink added at a vacated finding's name keeps the review

## Failure sequence

1. A pull request's reviewed commit deletes a regular finding file that its base has.
2. A push after the review adds a symlink at the vacated name.
3. Over the whole pull request the path's type changes, so the added-findings listing, which takes
   additions and renames (`.github/scripts/changed-in-range.sh:181`, `--diff-filter=AR`), holds no
   entry for it, and the branch validator exits 0.
4. The audit's read (`scripts/pr-ready-audit.sh:1192`) lists the path; `:1218` counts it as ledger
   by its prefix, whatever its mode; `:1222` sets `moved=ledger-only`, and the audit prints READY:
   the review is kept.
5. The audit's own count of finding files takes only modes `100644` and `100755` (`:472`), so the
   symlink files nothing.

**How each step is known.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Reported, not re-run here:** #433's round-four frontier pass, reviewing against the merge base
  `3b04c1d7`, gave this sequence, "The reviewed commit deletes a regular finding that exists on the
  base -> the follow-up adds a symlink at the vacated name -> the whole-PR diff is a type change,
  so the added-findings policy has no entry to check -> movement accepts the post-review addition
  by status and prefix and retains the review.", and this witness: "git ls-tree reported
  mode 120000. The added-findings listing was empty, the branch validator exited 0, and both audit
  dry runs printed READY with moved=ledger-only."
  (`~/selfhost-auditgate-20261125/evidence/review-frontier-9740f68.md:60-61`, SHA-256
  `4cfc8014fce084b82512e6dc1a4b0f6e3c83b9554e6da106370ff12d584b6101`).
- **Read:** `master`'s `:1218`, `:472` and `.github/scripts/changed-in-range.sh:181`.
- **Not run:** this record's lane ran nothing for it.

**Meanwhile.** The operator's check of rulings r20 step 6 and r104 enqueues a ledger-only delta
only where `git diff --name-status --no-renames` shows additions alone, all under the ledger; this
push passes it, since the symlink is an addition. Ruling r150 adds that
`git diff --raw --no-renames` between the reviewed commit and the head must show new mode `100644`
on every line.

## Why P2 correctness

Raised P2 by #433's round-four frontier pass, which gives no category; `correctness` by ruling
r150. A severity moves only by a deliberate reclassification (`findings/README.md:24-25`).

## What the change that takes this up should do

- Count only a regular file as a finding addition (ruling r121 item 2, answer 4).
- Keep the pass's witness as a case: a symlink added at a vacated finding's name.
