---
id: RANGE-HELPERS-STOP-ON-A-FILE-NAMED-THE-MERGE-BASE
severity: P3
disposition: deferred
category: correctness
pr: 431
reviewed_sha: f71d591ab28cbc5cde28f70b6310018d67b74be1
location: .github/scripts/findings-in-range.sh:261
provenance: pre_existing
first_bad:
guard: the change that takes up RANGE-WALK-LISTS-A-TARGET-ANCESTOR-UNDER-CLOCK-SKEW, which rewrites the same line, or a change of its own that ends the revisions of both commands with a double dash; it edits .github/scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# A tracked file named for the merge base stops both of master's range helpers

## Failure sequence

1. The pull request's head is checked out, and tracks a file at the top level whose name is its
   merge base's full SHA.
2. `.github/scripts/findings-in-range.sh:261` runs `git rev-list "$head" "^$merge_base"`, with no
   `--` after the revisions. Git stops with "fatal: ambiguous argument '<the SHA>': both revision
   and filename", and the helper exits 1, its range listing empty.
3. `.github/scripts/changed-in-range.sh:103`,
   `git diff --no-renames --name-only "$merge_base" "$head"`, has no `--` either, and stops with
   the same message: exit 1, its listing empty.
4. `.github/scripts/findings-in-range.sh:212` and `.github/scripts/changed-in-range.sh:181` end
   their revisions with `--`.

**How each step is known.**

- **Run:** steps 1 to 3, on Git 2.43.0, in a throwaway repository under an empty environment, with
  master's two helpers as `git show f71d591a:<path>` gives them, run unchanged
  (`~/selfhost-findings-20261129/scripts/repro-filename-ambiguity.sh`, SHA-256
  `0de1de0499b31d06f5046985912f205dec7efaefc9cb03398e54fb79eedf8153`; its log
  `~/selfhost-findings-20261129/evidence/repro-filename-ambiguity/run.log`, SHA-256
  `c12b8b751f2c93325e0947abf6821e500b8a9cd30280bab1f9229a1d89fc113c`): each helper, run alone,
  exits 1 after Git's message, its listing empty (lines 4-8 and 10-14); each command alone exits
  128 (lines 16-25). A trace of each helper (`trace.log` beside the log, SHA-256
  `44d7988d9d70cec21ffcfad8f2c6bf318f2cec6464a268de815c3bc883a84e4a`) shows the command at
  line 261, and at line 103, as the last Git call before Git's message. Nothing was accepted, and
  `validate-pr-branch.sh` was not run after.
- **Read, not run:** one `shell: bash` step runs `findings-in-range.sh` first and
  `changed-in-range.sh` after it (`.github/workflows/pr-policy.yml:137`, `:161`, `:170`).
- **Reported:** #431's frontier pass, of its own validator's line: "The pre-existing workflow
  range helpers also reject this filename"
  (`~/selfhost-noclaude-20261125/evidence/review-frontier-b740185.md:31-37`, SHA-256
  `7748d7aae64f2a7ada96f1e630a8e028c11b8854cbf1d8ef53bcda8718d4d935`).
- **Not run:** the workflow's own checkout, which for a `pull_request` run is GitHub's merge
  commit; a file of that name that the target tracks, or an untracked one; the two lines with `--`
  added; another Git.

## Why P3 `correctness`

Graded by ruling r122. Both helpers fail closed: each exits 1 and nothing is accepted. It is one
defect, with one fix shape, at two lines, so it is one finding.

## Related, not the same

- `RANGE-WALK-LISTS-A-TARGET-ANCESTOR-UNDER-CLOCK-SKEW`
  (`findings/P3_correctness_202611290654_the-range-walk-lists-a-target-ancestor-under-committer-date-skew.md`):
  the same line, `:261`, lists an ancestor of the target when the committer dates are out of order,
  and the branch name's verdict turns.

## What the change that takes this up should do

Both commands end their revisions with `--`. A fixture in `test-pr-policy.sh` holds such a file.
The change says whether any other Git call in the policy job takes a revision without one.
