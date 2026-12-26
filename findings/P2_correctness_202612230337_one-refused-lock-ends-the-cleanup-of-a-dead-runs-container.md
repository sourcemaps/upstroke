---
id: CONTAINER-REAPER-STOPS-AT-ONE-REFUSED-LOCK
severity: P2
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 8c7d791ca994af7335b6ee5b94048a3d51d042e2
location: src/agent/proc.rs:4915
provenance: pre_existing
first_bad: 47fad28c858fd30b0f0d4c2b6bce7adc995dc599
guard: the change that next edits reclaim_labeled_containers (src/agent/proc.rs:4888) or the exclusion it takes before it acts
---

# One refused lock ends the cleanup of a dead run's container

On Unix, a small helper process, the reaper, stops and removes the containers of a coordinator that
has died. If a lock it needs is held at the one moment it asks, it ends without doing so.

## Failure sequence

    a coordinator dies while one of its containers runs
    -> its reaper lists the containers labeled with that private root and incarnation, and finds one
    -> another process holds the worktree lock or the run lock at that moment, and lets go
       milliseconds later without starting a run
    -> `reclaim_labeled_containers` asks for each of the two locks once (src/agent/proc.rs:4915-4917),
       is refused, and the reaper ends
    -> the container runs on, with nothing left that watches it

The cleanup leases are treated differently: `hold_leases` (src/agent/proc.rs:4968) asks for them up
to 300 times more, 10 ms apart.

**What ends it.** The startup census of the next topology `upstroke run` or `upstroke resume` with the
same private root removes the container (`run_startup_census`, src/runner/container/census.rs:434).
Until then it stays, unless its own process ends.

## What is proven

Each lock was tried once, on Linux, with the test suite's stand-in for the container runtime. The
dead coordinator's reaper was held after its listing (`ProbeSchedule::HeldAtItsListing`,
src/engine/topology/coordinator/tests/reaper.rs:116). The test itself then took the lock, let the
reaper go, and gave the lock back about 20 ms later.

- **The worktree lock held:** one listing, no `kill` and no `rm`. The container still ran six seconds
  after the lock was free, and nothing held the run any more.
- **The run lock held:** the same.
- **After each:** a resume of that run removed the container in its census.

The holder was made by the test. No real command was shown to do this.

*By reading, not run:* a real command can. `upstroke run` takes the worktree lock and only then
refuses a dirty tree (src/engine/coordinator.rs:158 and :174), or a plan or configuration that has
changed (src/engine/topology/entry.rs:316, before the census at :339).

## What the design wants

Stopping is right when the holder is a new engine that goes on to its census. That engine owns the
dead incarnation's cleanup, and the comment on `BackstopHold::BeforeActing`
(src/agent/proc.rs:4801) says so. The gap is a holder that never reaches a census.

## What is not known

`BOX-FLAKE-PRE-FLIGHT-PROBE-REAPER-KILLED-NOTHING`, retired on 2026-12-20, records a test that failed
with one listing and no `kill` or `rm`. **The cause of that failure is not known, and this finding
does not explain it.** The reaper leaves no trace of why it ended, so a failed test's log cannot show
whether a lock was refused.

## What the change that takes this up should do

- First, leave a trace of why the reaper ended: which lock was refused, or that nothing was listed.
- Then ask for the two locks again for a bounded time, as `hold_leases` does. This changes who may
  clean up when, so the approach is decided before the code is written.
- Keep the order: worktree lock, run lock, leases. Keep the stop when an engine keeps the lock.
- Test both locks as above: with a short hold the container is removed, with a lasting one the
  reaper stops.
- Keep the assertions of the two tests that watch the reaper, with no retry, skip or weaker
  assertion. A bounded wait alone does not show that the failure above is repaired.
