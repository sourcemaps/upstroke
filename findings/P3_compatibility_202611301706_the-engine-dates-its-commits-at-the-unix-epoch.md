---
id: ENGINE-COMMITS-CARRY-THE-EPOCH-DATE
severity: P3
disposition: deferred
category: compatibility
pr: 446
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: src/workspace_manager.rs:7350
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the design decision on what date a commit the engine writes carries, recorded in DESIGN.md before code changes it; until then the selfhost kit's ship step re-dates engine-written commits before a push (ruling r121 item 9(c)), and a merge worker reads the head commit's own check runs
---

# The engine's workspace manager dates the commits it writes at the Unix epoch

## Failure sequence

1. `git_with_identity` (`src/workspace_manager.rs:7342-7357`) runs Git with `GIT_AUTHOR_DATE` and
   `GIT_COMMITTER_DATE` set to `@0 +0000` (`:7350`, `:7353`), so that "a commit-tree is a function
   of its inputs and not of the machine" (`:7345-7347`).
2. Every commit the engine writes this way carries 1970-01-01T00:00:00Z as both dates. On
   `master`, `git rev-list --count --before=1971-01-01 f1edf5c2` printed 245 on 2026-11-30 at
   16:35Z.
3. On #446, the head `2ed548a1` and its parent `01b12b68` were two such commits; both are now on
   `master`. Its merge worker found that `gh pr view --json statusCheckRollup` reported no checks,
   that GraphQL's `pullRequest(446).commits(last:1)` named `01b12b68`, not the head, and that the
   head's own rollup, read by its id, was SUCCESS with 48 contexts
   (`~/selfhost-docker-question-20261128/evidence/r110-enqueue.txt:446-453`, SHA-256
   `e7ae645fe1eacc32b37a46e57387aa4394f4d6e639478c65aebc85d2603bc5c5`).
4. That worker read this as "GitHub orders a pull request's commits by date" (`:451`); the record
   shows `commits(last:1)` at `01b12b68`.

**How each step is known.**

- **Read:** `src/workspace_manager.rs:7342-7357` at `f1edf5c2`. `git log -S` over the source tree
  names one commit for `GIT_COMMITTER_DATE` and for `@0 +0000`, `7a83e698`, this file's
  `first_bad`.
- **Run:** the count above, by its command, at `f1edf5c2`. The 241 in
  `RANGE-WALK-LISTS-A-TARGET-ANCESTOR-UNDER-CLOCK-SKEW` is `f71d591a`'s.
- **Reported:** #446's merge worker's record, by its lines above.

`RANGE-WALK-LISTS-A-TARGET-ANCESTOR-UNDER-CLOCK-SKEW`
(`findings/P3_correctness_202611290654_the-range-walk-lists-a-target-ancestor-under-committer-date-skew.md:72-74`)
records 241 commits on `master` dated at the epoch, sets them by the same lines, and says that date
is not that finding.

**Meanwhile.** From ruling r121 item 9(c), the kit's ship step re-dates engine-written commits
before a push, and merge workers read the head commit's own check runs. `master`'s commits are not
rewritten.

## Why P3 compatibility

Graded by ruling r150: the date is set on purpose (`:7345-7347`), and no design, docs or
standards text names either variable. `SWEEP-NAMES-008` has the same shape and grade: behaviour
with no design authority, guarded by the design. The one observed case failed closed.

## What the change that takes this up should do

- The design says what date a commit the engine writes carries, and keeps or replaces what
  `:7345-7347` states.
- `master`'s commits are not rewritten.
