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

## A sighting on resume with an edit file (#466), 2026-12-01

#466 gave the offer that `upstroke resume <run> --amend <file>` prints a write that returns its
error. On master `d62550f1`, `print_offer` (`src/main.rs:286`) writes and flushes with the context
`printing the offer` (`src/main.rs:288`), and the resume arm calls it (`src/main.rs:462`). #466's
lane ran it on its head `d9153fa1`, on a copy of a run with stdout's reader closed, once with an
empty and once with a valid edit file: each exited 1 with
`error: printing the offer: Broken pipe (os error 32)`, and the run's files were unchanged, byte
for byte (`~/selfhost-amend-writer-b-20261201/evidence/triage-2/cli/c1-closed-stdout.out`,
lines 1 to 6). The offer's panic it replaced was raised by #466's first review pair as
`PR466-OFFER-STDOUT-PANIC` (`~/selfhost-amend-writer-b-20261201/evidence/triage-2/summary.md:16`).

The other prints stand. In the same lane, `upstroke amend <run> <file> --dry-run` with stdout's
reader closed exited 101 with a panic of the main thread in the standard library's print
(`stdio.rs:1166:9`), with an empty and with a valid edit file, on master `ee38957d` and on the
head `d9153fa1` (`~/selfhost-amend-writer-b-20261201/evidence/triage-2/cli/stdout-compare.out`,
lines 1 to 4; listed in `~/selfhost-amend-writer-b-20261201/evidence/triage-2/SHA256SUMS`). That
file does not hold the panic's message, so it is not established here that the message is this
finding's "failed printing to stdout: Broken pipe (os error 32)"; the exit code and the panic
match its failure sequence. On master `d62550f1` the dry run's arm still prints with
`print!("{}", report.render())` (`src/main.rs:541`).

The notes on `print_offer` say that a standard stream reports a descriptor it cannot write
(`EBADF`) as success, so this write, like every print there, says nothing of an offer such a
stdout lost (`docs/internals/main.md:340-343`).

## What the change that takes this up should do

Write each arm's output through one writer whose error ends the command with an exit code and no
panic, for every arm; with a test that closes stdout before a command prints.
