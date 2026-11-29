---
id: RANGE-WALK-LISTS-A-TARGET-ANCESTOR-UNDER-CLOCK-SKEW
severity: P3
disposition: deferred
category: correctness
pr: 431
reviewed_sha: f71d591ab28cbc5cde28f70b6310018d67b74be1
location: .github/scripts/findings-in-range.sh:261
provenance: pre_existing
first_bad:
guard: a pull request of its own that makes the range listing hold exactly the commits reachable from the head and not from the merge base whatever their committer dates, with the witness history as a fixture in test-pr-policy.sh; it edits .github/scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# Under committer-date skew, the finding listing's range walk lists an ancestor of the target

## Failure sequence

1. A pull request's history: a shared commit R holds a finding F; the target's seven commits T1 to
   T7 descend from R in a line, T1 deleting F, each with a committer date one second before R's;
   the pull request's own commit S, on R, deletes F; its head H merges S with T7, so T7 is the one
   merge base (`git merge-base --all`, `.github/scripts/findings-in-range.sh:161`).
2. `.github/scripts/findings-in-range.sh:261` builds the range listing with
   `git rev-list "$head" "^$merge_base"`. On that history it prints H, S and R. The commits
   reachable from H and not from T7, by two full walks, are H and S: R is an ancestor of T7.
3. `:263-265` list the findings in the tree of each commit of the range as `range-findings`, so F
   is listed, though neither T7, H nor S holds it.
4. `validate-pr-branch.sh` resolves a `fix-P<n>/` branch name against the merge-base, head and
   range listings (`.github/scripts/validate-pr-branch.sh:3268-3274`), which the policy workflow
   hands it (`.github/workflows/pr-policy.yml:161-178`). The name
   `fix-P3/correctness_the-retired-finding`, named for F, conforms, exit 0. On the same history
   with T1 to T7 dated in order after R, it is refused, exit 1: "names no finding anywhere in this
   pull request".
5. With S also filing a second finding of F's severity, category and description, the verdicts turn
   round: with the dates in order the name conforms, exit 0; under the skew it is refused, exit 1:
   "names 2 findings, which is ambiguous".

**How each step is known.**

- **Run:** steps 1 to 5, on Git 2.43.0, in throwaway repositories under an empty environment, with
  master's three scripts as `git show f71d591a:<path>` gives them, run unchanged:
  `findings-in-range.sh` blob `9ba8eacd`, `changed-in-range.sh` blob `a1465bdd`,
  `validate-pr-branch.sh` blob `9cb15f2b`
  (`~/selfhost-findings-20261129/evidence/repro-clock-skew/scripts.txt`). The two histories differ
  only in T1 to T7's author and committer dates, which the fixture's line 40 sets, for each commit,
  from one value: one second apart after R, or all one second before R
  (`~/selfhost-findings-20261129/scripts/repro-clock-skew.sh`, SHA-256
  `a1a5dad9b843820c83045c13ff2dba5aa01fa5a40d0a94c143b9b6b7539c42f9`). By log line, in
  `~/selfhost-findings-20261129/evidence/repro-clock-skew/`: under the skew, `case1-skew.log` lines
  16-18 print H, S and R for the walk and lines 20-21 H and S for the full walks; `range-commits`
  holds R (line 29) and `range-findings` F (line 33); the name conforms (lines 40-41). With the
  dates in order, `case1-control.log` lines 16-17 print H and S, `range-findings` is empty (lines
  30-31), and the name is refused (lines 37 and 90). In the second case the name conforms with the
  dates in order (`case2-control.log` lines 41-42) and is refused under the skew (`case2-skew.log`
  lines 44 and 94).
- In each case the listings `changed-paths`, `added-findings`, `merge-base-findings` and
  `head-findings` came out byte-identical under both dates; `merge-bases` differs, because T7's id
  changes with its date (`listings-compared.txt` in that directory).
- **Run, on master's own history:** each of the 320 merges on `master`'s first-parent line, with
  its first parent as the target and its second as the head: for each merge base, the walk at
  `:261` lists the same commits as the two full walks
  (`~/selfhost-findings-20261129/evidence/real-ranges/real-ranges.txt:2`, SHA-256
  `0c6f534b6e60331902241eaeec89020666b951c636463afee9266f634b27109c`; the script
  `~/selfhost-findings-20261129/scripts/real-ranges.sh`).
- **Reported:** #431's frontier pass measured this walk at its own validator's line,
  `validate-pr-commits.sh:227`, in a file not on `master`, on Git 2.43.0 and 2.56.1, with a commit
  graph written too (`~/selfhost-noclaude-20261125/evidence/review-frontier-b740185.md:3`,
  `:15-21`, SHA-256 `7748d7aae64f2a7ada96f1e630a8e028c11b8854cbf1d8ef53bcda8718d4d935`). Why Git's
  walk stops is that pass's citation, not read here.
- **Not run:** another Git, the hosted runner's among them; the workflow on GitHub; fewer than
  seven target commits; more than one merge base; the audit's walk at
  `scripts/pr-ready-audit.sh:1162`.
- **The dates.** 241 commits on `master` carry the epoch as their committer date
  (`git rev-list --count --before=1971-01-01 origin/master`); the engine sets it
  (`src/workspace_manager.rs:7350-7353`). That date is not this finding.

## Why P3 `correctness`

Graded by ruling r122:

- Only a `fix-P<n>/` name is resolved against the three listings
  (`.github/scripts/validate-pr-branch.sh:3268-3274`). The validator's other two listings,
  `added-findings`, which judges the files any pull request adds or renames under `findings/`
  (`:3311-3313`), and `changed-paths`, which confines a `findings/` branch to the ledger
  (`:3315-3321`), came out the same under both dates, so no path, diff or severity check moves.
- `PR269-R2-UNION-SCOPE-FALSE-REFUSAL`
  (`findings/P2_correctness_202609111806_the-merge-base-union-can-fail-a-pull-request-over-an-unchanged-finding.md`)
  is P2 because its refusal comes from those two listings (its `:16-19`).
- The acceptance grants a name the validator tells an author how to earn: "If this bug was never
  filed, file it in this pull request" (`.github/scripts/validate-pr-branch.sh:3256`).
- Each of the 320 merges on `master`'s first-parent line agrees with the full walks.
- The grade returns to a ruling if a range from this repository's history differs.

## Related, not the same

- `PR269-R2-UNION-SCOPE-FALSE-REFUSAL`
  (`findings/P2_correctness_202609111806_the-merge-base-union-can-fail-a-pull-request-over-an-unchanged-finding.md:16-19`):
  `changed-in-range.sh` unions its results over every merge base, and the changed-path and
  added-finding listings that union gives decide a refusal: another listing and another mechanism.
- `RANGE-HELPERS-STOP-ON-A-FILE-NAMED-THE-MERGE-BASE`
  (`findings/P3_correctness_202611290655_a-file-named-for-the-merge-base-stops-the-range-helpers.md`):
  the same line, `:261`, stops when the head tracks a file named for the merge base's full SHA.

## What the change that takes this up should do

`range-commits` holds exactly the commits reachable from the head and not from each merge base, on
a history whose committer dates are out of order, and the per-base union that
`.github/scripts/findings-in-range.sh:223-259` argues stays. The witness history, both cases,
becomes a fixture in `test-pr-policy.sh` that fails on master's line. The change runs the audit's
walk (`scripts/pr-ready-audit.sh:1162`) on that history and says what it lists. The command is that
change's choice; no repair was tried here.
