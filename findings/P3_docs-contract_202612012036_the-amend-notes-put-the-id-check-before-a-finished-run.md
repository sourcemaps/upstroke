---
id: PR463-TERMINAL-ID-PRECEDENCE
severity: P3
disposition: deferred
category: docs-contract
pr: 463
reviewed_sha: 9e761beaf35f58c7de5ed099e58a21993c1f7a36
location: docs/internals/amend.md:20
provenance: introduced_by_feature
first_bad: PR463-TERMINAL-AMENDMENT-PRECEDENCE
guard: the next change to these notes, which says the id is judged only on a run that has not finished; no test pins the sentence
---

# The amend notes put the id check before a finished run

## Failure sequence

1. A run's log holds an applied amendment named `dry-run`, and the run finishes `halted`.
2. A valid edit is previewed with `upstroke amend <run> <file> --dry-run`.
3. The fold answers `RunIsOver` before it judges the id, where the notes say it refuses the record
   as `AlreadyApplied`.

Witnessed by #463's lane on its head: before the halt the repeat is refused `AlreadyApplied`, after
it the run is refused as over (`~/selfhost-amend-docs-20261201/evidence/triage-1/witness-head.diff`,
`witness-head-1.log`). Raised by #463's review pair at `9e761bea`,
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303894766` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303895199` and
`https://github.com/sourcemaps/upstroke/pull/463#issuecomment-7303896106` (frontier, its JSON
verdict, regression lens); the lane's triage
`~/selfhost-amend-docs-20261201/evidence/triage-1/table.md`, with `SHA256SUMS`. #463's ledger,
merged with it as `830403f5`, carries it `deferred` under the owner's exception of 2026-11-27. The
code the sentence describes is master's (`master-vs-head-code.txt` there: no path under `src`
differs). The regression lens's id for it, `PR463-TERMINAL-AMENDMENT-PRECEDENCE`, is the
`first_bad` above.

## On master

At `ee38957d`, `docs/internals/amend.md:19-21` says "if the run's log already holds an applied
amendment named `dry-run`, the fold refuses the record as `AlreadyApplied` before it reads an op";
the fold checks a finished run first (`src/topology/fold/start.rs:84`).

## What the change that takes this up should do

Say that the id is judged only on a run that has not finished. The lane's proposed text: "... but
the id is, as every amendment's is: if the log of a run that has not finished already holds an
applied amendment named `dry-run`, the fold refuses the record as `AlreadyApplied` before it reads
an op; a finished run is refused first, as over." It is a notes change only.
