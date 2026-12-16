---
id: PR455-TEAR-REPORT-FALSE-POSITIVE
severity: P3
disposition: deferred
category: correctness
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: src/workspace.rs:5842
provenance: introduced_by_feature
first_bad: c3eca7c4a4973a5161d751bfbc932870dda6a576
guard: the change that takes up PR452-REGISTRATION-LINE-FRAMING, which reads the report's answer from the NUL-delimited fields and so removes both
---

# The tear test's report reads a name split by a newline as listed

## Failure sequence

1. Snapshot N is reclaimed.
2. Another worktree is registered elsewhere under a name that is N, a newline, then `backup`.
3. The tear test's failure report reads `git worktree list --porcelain` line by line and hands the
   line that ends in N to the comparison by name.
4. It prints `finds it listed: true`, where the cleanup's read of the NUL-delimited fields is false
   and master before #455 printed false.

Raised by the regression lens of #455's second review pair at `dd943df3`,
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289995618` (frontier),
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996140` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996757` (regression lens); graded
by ruling r153, and #455's ledger, merged with it as `b6605ce7`, carries it `deferred`. The line
split was run by #455's lane with Git 2.43.0
(`~/selfhost-store-path-20261130/evidence/round2-witnesses/r2-git.log`, lines 2 to 25). It is a
failure message only: no assertion changes. The comparison by name is `c3eca7c4`'s; the line-by-line
read is `PR452-REGISTRATION-LINE-FRAMING`'s, open on master.

## On master

At `ee38957d` the report splits the listing with `.lines()` and passes each `worktree ` line to
`git_path_field_matches` (`src/workspace.rs:5840-5845`).

## What the change that takes this up should do

Read the report's answer from the NUL-delimited fields the cleanup reads, in the change that takes
up `PR452-REGISTRATION-LINE-FRAMING`, which removes both.
