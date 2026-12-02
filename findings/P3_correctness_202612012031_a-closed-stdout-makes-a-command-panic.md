---
id: PR458-STDOUT-ERROR-PANICS
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/main.rs:462
provenance: pre_existing
first_bad:
guard: a fix of its own for every command arm
---

# A closed stdout makes a command panic

## Failure sequence

1. The reader of a command's stdout is gone.
2. The command's `print!` fails.
3. The process panics, "failed printing to stdout: Broken pipe (os error 32)", and exits 101.

Witnessed on master `b6605ce7` by #458's lane: `status` with its stdout's read end closed exits 101
with that panic, and #458's dry run the same
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/cli/brokenpipe-master.txt` and
`brokenpipe-head.txt`, with `SHA256SUMS`). Raised by #458's first review pair at `ba9669fc`,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens); #458's
ledger, merged with it as `39d97d6f`, carries it `deferred` as master's own.

## On master

At `ee38957d` the command arms print with `print!` and `println!`, for example the dry run's
`print!("{}", report.render())` (`src/main.rs:476`), which panic when the write fails.

## What the change that takes this up should do

Write each arm's output through one writer whose error ends the command with an exit code and no
panic, for every arm; with a test that closes stdout before a command prints.
