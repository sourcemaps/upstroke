---
id: PR455-MOVED-STORE-PRUNE-GUIDANCE-MISSES-LOCKS
severity: P3
disposition: deferred
category: docs-contract
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: docs/internals/workspace.md:993
provenance: introduced_by_feature
first_bad: 320b17f7a22d3137bda9fd082e70966c2bcce67b
guard: a docs-only change that names a locked registration and its recovery
---

# The notes' prune guidance misses a locked registration

## Failure sequence

1. A snapshot's registration is locked (`git worktree lock`) before its store is moved.
2. `git worktree prune`, even with `--expire=now`, keeps a locked registration.
3. The reclaim keeps refusing, where the notes say it refuses only until `git worktree prune` takes
   that registration.

Raised as item 4 of tooling-r159d's proof pass, one regression pass on `dd943df3` that was not
posted
(`~/selfhost-orch/workers/tooling-r159d/proof/realpass/kit/evidence/review-regression-dd943df.full.md`);
this pull request's driver read it against master, as its note asks. The pass gave a Linux witness:
the old registration stayed after the prune, and `git worktree repair` at the moved path then
`git worktree unlock` let the reclaim return 1. The witness was not run here. Filed by reading:
Git's manual (`git-worktree`, `lock`) says a lock keeps a worktree's administrative files from
being pruned, and master runs no `git worktree lock` of its own, so the case is an operator's lock.

## On master

At `ee38957d`, `docs/internals/workspace.md:993-995` says the reclaim of a snapshot whose name Git
lists where the store has moved from "refuses until `git worktree prune` takes that registration".

## What the change that takes this up should do

Say that a locked registration is not pruned, and name its recovery: unlock it, or repair it at the
moved path and unlock it. It is a notes change only.
