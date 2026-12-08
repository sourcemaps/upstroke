---
id: PR458-CONTAINMENT-CENSUS-OMITS-AMEND
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/engine/tests.rs:10356
provenance: introduced_by_feature
first_bad: 62abe6ddab824b6e080254a7c0d49fbf77c8da34
guard: a test-only change that adds the library entry and its notes row
---

# The library's containment census omits the dry run

## Failure sequence

1. The CLI's half of the containment census counts seven read-only commands.
2. The library's half still asserts six, and its message says "the same six `src/main.rs` counts".
3. `amend::dry_run` is in neither list of library entries.

Raised by #458's first review pair at `ba9669fc`,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens);
read, not run.

## On master

At `ee38957d`, `src/main.rs:940` asserts `skipped` is 7, "the seven read-only subcommands";
`src/engine/tests.rs:10356-10362` asserts `read_only.len()` is 6; the notes
(`docs/internals/engine/tests.md:2652-2653`) still say the CLI's test asserts `skipped == 6`.

## What the change that takes this up should do

Add `amend::dry_run` to the library's read-only list, make its count seven, and give it its row in
the notes, with the notes' count corrected. It is test code and notes only.
