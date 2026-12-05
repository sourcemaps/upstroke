---
id: BOX-REAL-DOCKER-TESTS-FOUND-CONTAINER-NAMES-IN-USE
severity: P3
disposition: deferred
category: correctness
pr: 470
reviewed_sha: 9d3d6049c14c2c2e9dbb9f559414fcd0c8eb2334
location: src/runner/container/tests.rs:6733
provenance: undetermined
first_bad:
guard: the change that next edits real_docker_prints_the_transcribed_removal_in_progress_diagnostic, real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently or real_docker_returns_both_streams_of_a_container_separately in src/runner/container/tests.rs, keeping their assertions, with no retry, skip or weaker assertion
---

# Three real-Docker tests failed in one build-box baseline, two on a container name already in use

## Failure sequence

1. The build machine's pre-push baseline for #470 at `9d3d6049`, try 1, started at 08:46:46Z on
   2026-12-02, runs `cargo test --all-targets --all-features` with `UPSTROKE_REQUIRE_DOCKER=1`, so
   the tests that need the machine's Docker daemon run against it.
2. `real_docker_prints_the_transcribed_removal_in_progress_diagnostic`, in a loop of up to four
   rounds (`src/runner/container/tests.rs:6717`), removes any container named
   `upstroke-r3b-removal-race`, ignoring the result (line 6718), and creates one by that name
   (lines 6719-6733). The daemon refuses the create: the name is already in use by another
   container (log line 4954). The test panics at its `.expect("created")` (line 6733).
3. `real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently` launches a container
   whose name is built from fixed constants, `name_for(RUN_A, INCARNATION_1, &invocation)`
   (line 5027; the constants at lines 244, 245 and 247). The runtime refuses its `create` with
   the same conflict on that name (log line 4959). The test panics at line 5070.
4. `real_docker_returns_both_streams_of_a_container_separately` removes, creates and starts a
   container named `upstroke-f1-two-streams` (lines 5194 and 5211-5217), waits for it to end
   (line 5218) and collects its result (line 5220). The collect fails: the container is gone
   (log line 4964). The test panics at its `.expect("collected")`.
5. The library suite ends with these three tests failed and 4269 passed (log line 4972).

## The sighting

The build machine's own pre-push baseline, in the shape `findings/PROCESS.md` section 10 sets
for one. The note this record comes from records that ruling r188, operator point 4, ordered it
(`~/selfhost-kit/evidence-unfiled/pr470-push3-baseline-real-docker-names-in-use-20261202.md`).

| date | machine and platform | head (pull request) | command |
|---|---|---|---|
| 2026-12-02, baseline try 1, started 08:46:46Z (load 3.96) | the operator's build machine, Linux | `9d3d6049` (#470) | `upstroke-build cargo test --all-targets --all-features` (`~/bin/upstroke-eight:53`), the third of the nine commands `~/selfhost-kit/baseline.sh` runs through `~/bin/w1-eight-iso`, with `UPSTROKE_REQUIRE_DOCKER=1` (`~/selfhost-kit/baseline.sh:29`) |

The machine's own log of that command, as the baseline kept it:
`~/selfhost-plan-prompt-20261201/pr2/evidence/baseline-9d3d604-try1/03-test.log`, SHA-256
`b0d0db2b373198462fa45e5fb5b119559bff9ce6c92a3ae1c26ace04e1395489`, as that directory's
`SHA256SUMS` lists it; the note records it was copied from
`~/eight-logs/9d3d604-failed-20261202T085247Z/`. The baseline's record is
`~/selfhost-plan-prompt-20261201/pr2/logs/baseline-run-9d3d604.log`: line 1
`baseline try 1 at 08:46:46, load 3.96`, and line 2 names the three tests as failed.

- Lines 3492, 3496 and 3547: `... FAILED` for
  `runner::container::tests::real_docker_prints_the_transcribed_removal_in_progress_diagnostic`,
  `runner::container::tests::real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently`
  and `runner::container::tests::real_docker_returns_both_streams_of_a_container_separately`, the
  log's only three `... FAILED` lines.
- Line 4953: the panic at `src/runner/container/tests.rs:6733:14`. Line 4954:
  `created: Failed { operation: Create, … }`, whose detail is the daemon's "Conflict. The
  container name" `/upstroke-r3b-removal-race` "is already in use by container" `6bf432f4c571…`.
- Line 4958: the panic at `src/runner/container/tests.rs:5070:13`. Line 4959: "the real runtime
  refused the launch: the container runtime refused `create`: Error response from daemon:
  Conflict. The container name", the name
  `/upstroke-0123456789abcdef-01KZRN48A4ZK3AEDST3RJ8HMA4-01KZTAAAAAAAAAAAAAAAAAAAAA-1a8e276b273887c0`,
  "is already in use by container" `8d1a7e355c33…`.
- Line 4963: the panic at `src/runner/container/tests.rs:5220:42`. Line 4964:
  `collected: Failed { operation: Collect, … }`, whose detail is "`upstroke-f1-two-streams` is
  gone, so its exit status cannot be collected".
- Lines 4967-4970: the `failures:` list names these three tests. Line 4972:
  `test result: FAILED. 4269 passed; 3 failed; 207 ignored; 0 measured; 0 filtered out; finished in 235.59s`.

**What the tests assert, by line.** The `src/runner/container` directory is the same at
`9d3d6049` and at `master` `d62550f1`, so the lines above are both. #470's diff from its merge
base `a35414ea` changes `src/review.rs` and `docs/internals/review.md` only. Each name is fixed
in the source: `upstroke-r3b-removal-race` at line 6715, `upstroke-f1-two-streams` at line 5194,
and the launch's name from `REPO_KEY`, `RUN_A` and `INCARNATION_1`, which the name in log line
4959 holds.

## The same head passed

The baseline's retry pattern names `::real_docker_[a-z0-9_]+$` (`~/selfhost-kit/baseline.sh:28`),
so it ran a second try at the same head, started at 09:03:37Z (load 7.18; the record's line 3).

- Its log, `~/selfhost-plan-prompt-20261201/pr2/evidence/baseline-9d3d604-try2/03-test.log`,
  SHA-256 `ba3c65d22150aa75963e08db654ee021ef9f7968aca638d70c3b7ec24e3574d6`: lines 3529, 3556
  and 3561 are the three tests `... ok`, and line 4946 is
  `test result: ok. 4272 passed; 0 failed; 207 ignored; 0 measured; 0 filtered out; finished in 205.62s`.
- The record ends `baseline rc=0 head=9d3d6049c14c2c2e9dbb9f559414fcd0c8eb2334 tries=2` (line 4)
  and `BASELINE OK 9d3d604` (line 7).
- #470's CI run `46848787618` (`pull_request`) at `9d3d6049` concluded `success` on attempt 1
  (its run record, read from the API on 2026-12-04). Whether its legs ran these three tests was
  not read.

## What is and is not established

- **Established:** in one build-box baseline at `9d3d6049`, two real-Docker tests could not
  create a container because the daemon answered that its name was already in use by another
  container, and a third found its container gone when it collected the result; the next try at
  the same head passed all three.
- **Not established:** what created or held the containers `6bf432f4c571…` and `8d1a7e355c33…`,
  or what removed `upstroke-f1-two-streams`.
- The log does not show which other Docker clients ran on the box during the try, or which
  containers existed when each test began. The note records other lanes' test runs on the box at
  the time
  (`~/selfhost-kit/evidence-unfiled/pr470-push3-baseline-real-docker-names-in-use-20261202.md`);
  that was not re-read here.
- *Inferred, not established:* another test run on the box used the same Docker daemon at the
  same time and created or removed containers of the same fixed names (the note's reading, which
  names the box guidance on concurrent runs, `R5-SEAMS-006`).
- *Inferred, not established:* containers of those names left by an earlier run on the box were
  still being removed when these tests began.
- These readings are not exhaustive.
- **Not established: the rate.**
- The note records no grade. P3 here is this record's, as
  `BOX-FLAKE-PRE-FLIGHT-PROBE-REAPER-KILLED-NOTHING`
  (`findings/P3_correctness_202611250653_the-pre-flight-probe-reaper-killed-nothing-on-the-build-box.md:3`)
  files a build-box baseline red whose next try passed.

## What the change that takes this up should do

Keep the three tests' assertions, with no retry, skip or weaker assertion. Make observable, when
one of them fails, which containers of its name existed when it began, and what created or
removed them.
