---
id: RUN-LOCK-ACQUIRE-CREATES-THE-LOCK-FILE
severity: P3
disposition: deferred
category: correctness
pr: 435
reviewed_sha: d62550f1f7779ac683594f003b1b9d931f1d82bc
location: src/rundir/locks.rs:227
provenance: pre_existing
first_bad:
guard: a test that restores a run without its lock files, has a command take the lock and refuse, and asserts that no file was created in the checkout
---

# Taking a run's lock creates its lock files in the checkout

## Failure sequence

1. A run's public directory is present without its lock files: a restored or copied run, its log
   and frozen plan only.
2. A command takes the run's lock. `RunLock::acquire` (`src/rundir.rs:2348-2350`) calls
   `acquire_hooked`, which opens `<public>/run.lock` (`lock_file`, `src/rundir.rs:2167-2169`) with
   `File::options()` and `.create(true)` (`src/rundir.rs:2369-2374`).
3. On Unix it then takes the cleanup lease: `cleanup::take` (`src/rundir.rs:2395`) opens
   `<public>/cleanup.lock` with `.create(true)` (`src/rundir.rs:2788-2791`; the path,
   `src/rundir.rs:2310-2311`).
4. The command then refuses on a check of its own.
5. `run.lock`, and on Unix `cleanup.lock`, now exist under `.upstroke/runs/<id>/` in the checkout
   (`runs_root`, `src/rundir.rs:250-252`).

## Where it was seen

#435 (`upstroke decide`, closed unmerged on 2026-11-29), round four, frontier pass at its head
`4ab46b80`, witness `round4_offline_refused_checkout_writes`: `run.lock` omitted from the fixture,
an absent question requested, the new public lock file found after the refusal
(`~/selfhost-d1-20261125/evidence/review-frontier-4ab46b8.md:133`). The note records that the
regression pass reproduced it with a parked run's log and frozen plan restored without lock files,
and the triage that it observed both `run.lock` and `cleanup.lock`. #435's triage named it
`PR435-REFUSAL-CREATES-CHECKOUT-LOCK`, P3 at the frontier and P2 at the regression pass
(`~/selfhost-d1-20261125/evidence/round4-triage.json`, `distinct[15]`, SHA-256
`3cb3366dd866bd56fa8506d9065efc13a6cb688f7f2ba5ba7601eec119a6530f`). Ruling r182's design note
lists it among master's own, filed and not fixed
(`~/selfhost-rulings-20261113/r182-research-agents-design-note/decision.md:199`); its records
worker wrote it up on master `a35414ea`, and every line cited here is the same at `d62550f1`.

## What is established, and what is not

- Established on master `d62550f1`: taking a run's lock creates `run.lock` if it is absent, and on
  Unix `cleanup.lock` (the lines above).
- Established on #435's head: a refusing command left those files in the checkout.
- Not established: a master command that takes the lock and then refuses with a claim that nothing
  was written. *Inferred, not established:* `resume` takes the lock in recovery
  (`src/engine/topology/recover.rs:272`) and in the legacy path (`src/engine/resume.rs:162`) before
  checks that can refuse; what those refusals say was not read.
- Not the cleanup-lock row. `SWEEP-RESIDUE-AUTHORITY-002`
  (`findings/P3_docs-contract_202609061331_no-row-accounts-for-the-cleanup-lock-file.md`) records
  that the effect row of the site that creates `cleanup.lock` cannot account for the file; it does
  not name `run.lock`, or a refusal that leaves either file in the checkout.
- Graded P3 here. The note leaves master's grade to the findings pull request; no master refusal
  that claims to have written nothing is established.

## What the change that takes this up should do

Either take the lock without creating its file where the run's directory lacks it, and refuse that
run as not this checkout's, or state in `RunLock::acquire`'s documentation that taking a run's lock
may create its lock files and keep every refusal after the lock from saying nothing was written;
with a test that restores a run without its lock files, has a command take the lock and refuse, and
asserts what the checkout then holds.
