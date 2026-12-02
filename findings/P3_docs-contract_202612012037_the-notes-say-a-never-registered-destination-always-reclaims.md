---
id: PR455-NEVER-REGISTERED-SUCCESS-OVERSTATED
severity: P3
disposition: deferred
category: docs-contract
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: docs/internals/workspace.md:989
provenance: introduced_by_feature
first_bad: 320b17f7a22d3137bda9fd082e70966c2bcce67b
guard: a docs-only change that gives the sentence its condition, that no listed worktree has that name
---

# The notes say a destination never registered always reclaims

## Failure sequence

1. An intent is copied into a second store while the original snapshot is still registered.
2. The second store's destination was never registered.
3. The removal fails, and the list names the original, whose last component is the same name.
4. The reclaim refuses and keeps the copied intent, where the notes say that for a destination
   never registered no field ends in its name and the attempt succeeds as before.

Run by the regression lens of #455's second review pair at `dd943df3`,
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289995618` (frontier),
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996140` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996757` (regression lens); graded
by ruling r153, and #455's ledger, merged with it as `b6605ce7`, carries it `deferred`. On the same
case master before #455 returned 1 and #455's head refused. #455's body lists the case under Not
covered.

## On master

At `ee38957d`, `docs/internals/workspace.md:989-991` says "for a destination never registered no
field ends in its name, and the attempt succeeds as before".

## What the change that takes this up should do

Give the sentence its condition: that no listed worktree has that name. It is a notes change only.
