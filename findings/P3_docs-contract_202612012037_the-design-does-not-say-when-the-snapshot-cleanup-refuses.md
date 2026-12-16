---
id: PR455-RECLAIM-REFUSAL-MISSING-FROM-DESIGN
severity: P3
disposition: deferred
category: docs-contract
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: design/15_design_event_log_resume_run_layout.md:527
provenance: introduced_by_feature
first_bad: c3eca7c4a4973a5161d751bfbc932870dda6a576
guard: a docs-only change that states in design/15 when the cleanup refuses
---

# The design does not say when the snapshot cleanup refuses

## Failure sequence

1. A durable store is moved after a snapshot's add.
2. Git keeps the registration at the old path.
3. The reclaim of the moved store refuses until `git worktree prune`, where master before #455
   returned 1.
4. The design's paragraph on a legacy attempt the registry refused says only that the list decides
   the removal.

Run on both revisions by the regression lens of #455's second review pair at `dd943df3`,
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289995618` (frontier),
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996140` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996757` (regression lens); graded
by ruling r153, and #455's ledger, merged with it as `b6605ce7`, carries it `deferred`. The
standard it cites, `standards/13_standards_documentation_and_observability.md:24-26`, carries no
MUST (r153). The limit is in the notes and under #455's Not covered.

## On master

At `ee38957d`, the paragraph of `design/15_design_event_log_resume_run_layout.md` that starts at
line 527 names "a snapshot's removal together with the `git worktree list` that decides it"
(`:529-530`) and does not say when the cleanup refuses.

## What the change that takes this up should do

State in design/15 when the cleanup refuses: wherever Git lists the snapshot's name, including a
registration left where the store has moved from. It is a design text change only.
