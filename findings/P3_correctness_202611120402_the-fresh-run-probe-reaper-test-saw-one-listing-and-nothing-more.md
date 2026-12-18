---
id: LOCAL-RUN-FRESH-P4-PROBE-REAPER-ONE-LISTING
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 47986d013001373cec29f530f75e14f26671e578
location: src/engine/topology/create/tests/reaper.rs:126
provenance: undetermined
first_bad:
guard: the change that establishes why the creator's reaper stopped after its first listing in this test, and either repairs the reaper if it gave up wrongly or makes the test's setup immune to what stopped it, keeping the four-call assertion
---

# The fresh-run probe reaper test saw one listing and nothing more

## Failure sequence

The test is
`engine::topology::create::tests::a_fresh_runs_p4_probe_container_is_killed_by_its_reaper_before_run_started`,
at `src/engine/topology/create/tests.rs` line 4922 at the reviewed commit (now
`engine::topology::create::tests::reaper::a_fresh_runs_p4_probe_container_is_killed_by_its_reaper_before_run_started`
at `src/engine/topology/create/tests/reaper.rs:126`). It
does not use Docker: it uses the fake runtime with a shell stand-in for
`docker` that a real reaper process executes. It starts a creator child, waits
up to 120 seconds for the creator to have one running container, kills the
creator, waits up to 120 seconds for the reaper's calls, and asserts that they
were exactly four: a listing, a kill, a removal, and a second listing that
finds nothing.

It has been seen to fail twice, both times on the operator's build machine
and not in CI. The first was a full local run of the test suite on 2026-11-12 at about 01:25 UTC, at commit
`65f87b62` (a documentation-only change on pull request #368's branch), while
other builds and a Windows guest were using the machine. The suite's result
was 3736 passed, 1 failed, 204 ignored, in 245.73 s.

The panic was at `src/engine/topology/create/tests.rs:5032:5`, with the
message beginning:

> the creator's reaper listed its P4 probe by the run's private root and this
> incarnation, killed and removed it, and listed again to find nothing:

followed by the calls recorded. One call only was recorded: the first listing
(`ps --all --quiet --no-trunc` with the two label filters). No kill, no removal
and no second listing were recorded. The suite's log shows the test had been
running for over sixty seconds, which fits the test waiting out its bound for
calls that never came.

The same commit's suite passed when run again an hour later (3737 passed, 0
failed). No rate can be given, since passing local runs were not counted. The
test exists from commit `4bc56d21` (2026-10-01); among the operator's retained
logs of failed local suite runs since then, it failed in two: the run above
and the one below.

The second sighting was a pre-push baseline of pull request #381's branch at
commit `7b2f7e64`, on 2026-11-14 at about 09:53 UTC. The suite's log shows the
test running for over sixty seconds, then the panic at the same place,
`src/engine/topology/create/tests.rs:5032:5`, with the same message, and again
one call only recorded: the first listing (`ps --all --quiet --no-trunc` with
the two label filters). The suite's result was 3761 passed, 1 failed, 203
ignored, in 215.51 s. The test, the reaper and the fake runtime it uses
(`src/engine/topology/create/tests.rs`, `src/agent/proc.rs`,
`src/runner/container/fake.rs`) are byte-identical between `65f87b62` and
`7b2f7e64`. A later baseline of the same commit, on 2026-11-14 at about 20:54
UTC, passed.

Why the reaper stopped after its first listing is not established. From
reading the reaper (`reclaim_labeled_containers` in `src/agent/proc.rs`), it
can return after its first listing without another call in these ways, and
they are candidates only:

- The listing reads empty.
- The listing is not empty, but the reaper does not establish its exclusion.
  It checks three things in this order, and returns at the first that fails:
  - the worktree's admission lock (`take_the_worktree`): one non-waiting
    `F_SETLK`, which fails if the lock is held by another process or the lock
    file is missing. This check does not wait.
  - the run's lock (`lock_has_no_holder`): one `F_GETLK` check that requires
    `<public>/run.lock` to have no holder. This check does not wait either.
    The creator holds that lock from its step P2, so a creator that died
    holding it gives the same kind of race as the worktree lock.
  - the cleanup leases (`hold_leases`): each is retried up to
    `BEFORE_ACTING_LOCK_TRIES`, 300 times, about 10 ms apart. This is the only
    check that waits, for about three seconds.
- The exclusion is established, but the listing held no newline-terminated
  container id, so nothing is killed and the reaper returns
  (`if settled == 0 { return; }`).

Which of these happened, or whether it was something else, the record does
not show: the test's scratch tree was gone.

## What the change that takes this up should do

- On the next sighting, capture the reaper's own diagnostics and the
  stand-in's record before the scratch tree is removed, and record which of
  the returns above the reaper took: the empty listing, which of the three
  exclusion checks failed, or the listing with no complete id.
- Decide from that whether the reaper gave up wrongly under load, which would
  be a defect of the reaper and graver than P3, or the test's setup raced it.
- Keep the four-call assertion; do not retry or skip the test.
