---
id: PR488-WAITING-AND-DETACHED-WAIT-STDERR-PANIC
severity: P2
disposition: deferred
category: correctness
pr: 488
reviewed_sha: 2e9980feeb7b9fca0805a24c4fc11a56dccb76dd
location: src/interaction.rs:237
provenance: pre_existing
first_bad: dc564758ae90f179b93d915aa28d785d11eacb63
guard: the change that writes the waiting line and the detached wait's two lines with writeln!, returning the failed write from resolve and discarding it on purpose in waiting, with a closed standard error test for each path in the form of pr488_run_survives_lost_notifier
---

# `waiting` and the detached wait print through `eprintln!`, which panics when a write to standard error fails

## Failure sequence

1. The reader of a run's standard error goes away, for example the far end of a pipe exits.
2. The run then writes one of three lines with `eprintln!` (lines at `2e9980fe`, #488's reviewed
   head): `CliNotifier::waiting` (`src/interaction.rs:237`), which the run calls to say it is
   waiting for a known reset (`src/engine/topology/run.rs:1981`), or the detached wait,
   `EventLogAnswers::resolve`, which prints the question with its `upstroke answer` command (`:396`)
   and, when its budget runs out, the line saying no answer arrived (`:411`).
3. `eprintln!` panics when its write to standard error fails. The note records this; for `ask`,
   #488's test `engine::tests::pr488_run_survives_lost_notifier`, run by lane C's triage on master
   `486a43f5` (the test added to that tree), saw it: "closed=true exit status: 101" and "failed
   printing to stderr: Broken pipe (os error 32)"
   (`~/selfhost-fix-notifier-20261207/evidence/triage-r2b/master-f6.log` lines 12 and 16, SHA-256
   `f4178986f232c0c237a6848acee623bb8c893c382046acdcebc438e8f4abef35`).
4. *Inferred from the code, not run for these three calls:* the panic unwinds the run where a
   warning or a returned error could go on. `waiting` returns nothing; `resolve` returns a `Result`
   (`src/interaction.rs:389`) whose error path these prints do not use.

## What #488 changed, and what it left

At master `486a43f5` the four calls were all `eprintln!`: `waiting` at `src/interaction.rs:237`,
`eprintln!("{line}");`, `ask` at `:247`, and the detached wait at `:391` and `:405`. #488 filed the
failure in `ask` as `PR488-NOTIFIER-STDERR-PANIC` (P2, `correctness`, first_bad `ecc6ca99`) and
fixed it (`~/selfhost-findings8-20261208/scratch/pr488-body.md:69`). At `b87a43ac`, `ask` writes
with `writeln!` to standard error and returns a failed write as an error
(`src/interaction.rs:252-258`), which the engines record as a run warning, "notifier ... could not
deliver question" (`src/engine/topology/run.rs:114-116`, `src/engine/coordinator.rs:1180-1183`);
the test is `engine::tests::pr488_run_survives_lost_notifier` (`src/engine/tests.rs:32106`).

At `b87a43ac` the other three calls are still `eprintln!`: `waiting` at `src/interaction.rs:249`,
now `eprintln!("{}", waiting_shown(line));`, and the detached wait at `:416` and `:431`. `waiting`
is still called at `src/engine/topology/run.rs:1981`, in `announce_reset_wait` (`:1974`). #488's
body puts them out of its scope: "`waiting` and the detached wait keep `master`'s `eprintln!`"
(`~/selfhost-findings8-20261208/scratch/pr488-body.md:8`).

## Why #488 left them

Ruling r231, #488's merge decision, in its words
(`~/selfhost-rulings-20261113/r231-pr488-merge-decision/decision.md:26`):

> **What stays, my reading; the owner may undo it.** `waiting` (`:237`) and the detached wait
> (`:396`, `:411`) keep `eprintln!`, as master has. §7's `MUST` names `unwrap`, `expect`, `panic!`
> and their kin, not `eprintln!`; no finding names these lines, and `waiting` returns nothing, so
> its repair needs a tested best-effort discard outside point 4's bound.

That reading of §7 is r231's. #488's ledger called the same failure in `ask` "a `MUST` deviation,
standard 07 section 7" (`~/selfhost-findings8-20261208/scratch/pr488-body.md:69`). r231 gives its
confidence on leaving `waiting` as medium (`:51` there) and orders this note (step 6, `:41`). P2
here is the grade #488's ledger gave the same failure in `ask`.

The note also names `:341` at `2e9980fe`, "the attached prompt's "could not read an answer" line",
which "is also `eprintln!`, as on master at `:333`", and records that no finding or ruling names it
(`~/selfhost-kit/evidence-unfiled/pr488-eprintln-left-in-waiting-and-detached-wait.md`). It is
`src/interaction.rs:361` at `b87a43ac`. This record names it as the note does; it is not one of the
three calls this finding covers.

## History

The detached wait's two calls came with `dc564758` ("Step 8: event log, resume, status, ledger, and
cross-process answers"; `src/interaction.rs:358` and `:372` at that commit). `waiting`'s came with
`5a8b6d88` ("upstroke: run-waits-for-a-known-reset attempt 1"). Found with `git log -S` at
`2e9980fe`: "Nobody is attached to this run" gives `dc564758`, and `fn waiting(&self, line: &str)`
gives `5a8b6d88`. first_bad is the earlier, `dc564758`, an ancestor of `5a8b6d88`.

## What the change that takes this up should do

A change that writes `waiting`'s line and the detached wait's two lines with `writeln!`, and either
returns the failed write (`resolve` returns a `Result`) or discards it on purpose (`waiting`
returns nothing), with a test for each path that closes the run's standard error, in the form of
`engine::tests::pr488_run_survives_lost_notifier`. It keeps what `ask` does at `b87a43ac`.
