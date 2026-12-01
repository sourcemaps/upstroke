---
id: PR458-READ-GUARD-TEST-MISSES-CWD
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: docs/internals/main.md:383
provenance: introduced_by_feature
first_bad: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
guard: a test-only change that makes the guard's order observable
---

# The amend read-guard test cannot see the current-directory read

## Failure sequence

1. The current-directory read in the `amend` arm is moved above the guard that refuses without
   `--dry-run`.
2. Where the directory resolves, the refusal text is unchanged.
3. The test the notes cite for the order still passes.

Run by #458's lane on its head `ba9669fc` as a mutation: with `current_dir()` above the guard,
`amend_without_dry_run_refuses_before_it_reads` passes
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/mutation-k-cwd-before-guard.diff` and `.log`).
Raised by #458's first review pair,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens).

## On master

At `ee38957d` the guard is `src/main.rs:469-473` and `current_dir()` follows at `:474`. The test
(`:1166`) asserts only that the error names `--dry-run` and names neither the run nor the file;
`docs/internals/main.md:394` says it "holds the order".

## What the change that takes this up should do

Make the order observable, for example with a current directory that cannot be read, so that the
test fails when a read comes before the guard. It is test code only.
