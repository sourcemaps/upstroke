---
id: CI-FLAKE-MACOS-TERMINAL-QUIT-LEFT-THE-AGENT-TREE-ALIVE
severity: P3
disposition: deferred
category: correctness
pr: 457
reviewed_sha: 9995462283e6daefd6b387a634409297374fb8e2
location: src/agent/proc/tests.rs:2823
provenance: undetermined
first_bad:
guard: a recurrence on any hosted macOS leg, or the change that makes this test's failure report what of the isolated tree was alive and when the marker was written
---

# A terminal quit's test found the worker's marker 1.3 s after the helper exited, on a hosted macOS runner

Recorded under ruling r160 step 2. Log line numbers are those of the stripped logs named below.

## Failure sequence

1. `agent::proc::tests::terminal_quit_kills_the_isolated_tree` (`src/agent/proc/tests.rs:2837`)
   calls `assert_termination_kills_the_isolated_tree(libc::SIGQUIT, "quit")` (`:2838`).
2. `spawn_signal_helper` (`:2811`) starts the test executable as a helper in a process group of its
   own (`:2633-2641`), and the helper runs a shell under Upstroke's supervision (`:2476`). The
   shell starts a worker that sleeps 1 s and then writes the marker (`:2458`), reads its own and
   the worker's process groups with `ps` (`:2459-2460`), and writes them to its `ready` file
   (`:2461`). The test waits up to 10 s for that file (`:2712-2720`).
3. The test sends `SIGQUIT` to the helper's process group (`:2815`) and waits up to 10 s for the
   helper to exit (`:2816-2818`).
4. The helper exits within that time, the test sleeps 1.3 s (`:2820`), and the marker exists
   (`:2821`).
5. The assertion at `:2823-2826` fails: "signal 3 terminated Upstroke but left its isolated agent
   tree alive". Signal 3 is `SIGQUIT`.

## What the test asserts

`src/agent/proc/tests.rs` is the same file at #457's head, `99954622`, and at the `master` it was
merged into for the run, `b6605ce7`, so it is that file at the checkout, `5cbfe684`. It is
unchanged on master `ee38957d`, where the lines below are the same.

`assert!(!leaked, …)` at `src/agent/proc/tests.rs:2823-2826` asserts that the worker's marker does
not exist 1.3 s after the helper exited following the signal. The panic names `:2823:5`, the first
line of the multi-line `assert!`. `helper.complete()` (`:2822`) runs before the assertion. The
message names neither what was alive nor when the marker was written.

## The sighting

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `46532055504` (`pull_request`), attempt 1 | `142248489870`, `test (macos-latest, 12 of 12)` | a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261123.0526.1` | 2026-11-30, 22:57:36Z to 23:08:16Z | #457 at `99954622` | `5cbfe684`, GitHub's merge of `99954622` into `b6605ce7` |

The job log was fetched from `actions/jobs/142248489870/logs` with `--allow-escape-sequences`. Two
copies are saved:
`~/selfhost-lane-c-docs-20261130/evidence/ci-red-46532055504/job-142248489870.stripped.log`, with
ANSI escape sequences and the leading timestamps removed, SHA-256
`c538f6ed2ecfce6482a5a99bc255c773a643c97cdec7493bc2fbe40453978bc4`; and the response as served,
beside it as `job-142248489870.raw.log`, SHA-256
`11b2e7c5afc95d0aceb2b3c279a9ba129e187962e5fe9ce306701734da2a1774`. Both are listed in that
directory's `SHA256SUMS`. With only its ANSI escape sequences removed and its timestamps kept, as
`findings/PROCESS.md` section 10 hashes a job log, the response is
`~/selfhost-findings-20261201/evidence/ansi-only/job-142248489870.ansi-removed.log`, SHA-256
`296d6e68d39ee3d8d1bed0a7690a4ad49569a6b7810d3e35d1cea82f14fb8db7`, with the same line numbers.

**Facts by line:**

- Lines 17-18: image `macos-26-arm64`, version `20261123.0526.1`.
- Line 107:
  `HEAD is now at 5cbfe68 Merge 9995462283e6daefd6b387a634409297374fb8e2 into b6605ce76f9a5c174ee5de1bc68723d884a57eae`;
  line 110: `5cbfe684f08da866b9938f882e28aab78e1f7a54`.
- Line 681: `test agent::proc::tests::terminal_quit_kills_the_isolated_tree ... FAILED`, the only
  test line in the log that reads `... FAILED`.
- Lines 2987-2988: the panic at `src/agent/proc/tests.rs:2823:5`, *"signal 3 terminated Upstroke
  but left its isolated agent tree alive"*.
- Line 2994:
  `test result: FAILED. 2441 passed; 1 failed; 107 ignored; 0 measured; 1740 filtered out; finished in 343.82s`.

From the run's attempt-1 job list, not the log
(`~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/eligibility-20261201T000859Z/jobs-attempt-1.json`,
SHA-256 `e35b193a7ee7adff9f06f6a5e2827fdd3898753c84a408bee01a311751a76190`): 44 of the run's 46
jobs succeeded, and the two failures were this job and the aggregate `upstroke-ci` (job
`142254359152`). The aggregate's log, beside the list, reads `TEST_MACOS_RESULT: failure` at line
51, and each of the other six gates at lines 46-52 reads `success`
(`job-142254359152-attempt-1.stripped.log`).

`git diff --name-only b6605ce7...99954622` lists two paths, none under `src/`:
`docs/internals/topology/census.md` and `docs/internals/topology/registry.md`.

## The same tree's passes

The run's two re-runs of its failed jobs checked out the same commit, `5cbfe684` (each log's lines
107 and 110), so the same tree. Each ran the same leg, and in each this test passed:

- Attempt 2, under ruling r160 step 1: job `142285691720`, 2026-12-01 00:09:31Z to 00:18:37Z; line
  683 `test agent::proc::tests::terminal_quit_kills_the_isolated_tree ... ok`. The job failed on
  another test, `kill_tree_settles_the_whole_unix_group_before_it_returns` (line 675), recorded as
  a sighting in `PR281-MACOS-KILL-TREE-SETTLE-ONLY-THE-DIRECT-CHILD`'s file. Log:
  `~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/attempt-2/job-142285691720.stripped.log`,
  SHA-256 `52bc269f37aee4ef8aa5dd31e55884ea87ddd1c34807bf90465e80e49a821527`; with only its ANSI
  escape sequences removed,
  `~/selfhost-findings-20261201/evidence/ansi-only/job-142285691720.ansi-removed.log`, SHA-256
  `43df7feb8d285e5db9a6281b6a9d48fee8914c0f74f8ce22728e030ba0a9ad9e`.
- Attempt 3, under ruling r160 continuation 2: job `142296066374`, 2026-12-01 00:30:45Z to
  00:41:03Z, `success`; line 682 the test `... ok`; line 2984
  `test result: ok. 2442 passed; 0 failed; 107 ignored; 0 measured; 1740 filtered out; finished in 335.11s`.
  Log: `~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/attempt-3/job-142296066374.stripped.log`,
  SHA-256 `a8e0b9938538ee254c6a0746bd96d24acb6f40600c5c5ad155a354b4a35ccba7`; with only its ANSI
  escape sequences removed,
  `~/selfhost-findings-20261201/evidence/ansi-only/job-142296066374.ansi-removed.log`, SHA-256
  `cbd4336611a2c1bc8d5b2956b37d4cf52c4b97b0f7cbc577697617bdd56955ab`.

## What is established, and what is not

- **Established:** in one job on a hosted macOS runner, the helper exited after a `SIGQUIT` to its
  process group, and 1.3 s later the worker's marker existed. The test failed on that assertion,
  and it was the job's only failure.
- **Established:** #457's diff changes no file under `src/`.
- **Established:** the same checkout passed the test in both re-runs of the job.
- **Not established:** whether any member of the isolated tree was alive when Upstroke exited.
- **Not established:** when the marker was written, relative to the signal and to Upstroke's exit.

## What the log does not show

- Which processes of the isolated tree were alive at the assertion.
- When the marker was written.
- Which other tests were running at the same time as this one. The lines libtest prints are
  completions.

## Candidate readings

- *Inferred, not established:* the kill of the isolated tree that the quit should cause did not
  reach the worker, which outlived Upstroke and wrote the marker.
- *Inferred, not established:* the worker's one-second timer, which starts before the shell's two
  `ps` calls and its `ready` file, ran out before the signal was sent.
- *Inferred, not established:* the timer ran out after the signal was sent and before the
  supervisor killed the group.

These readings are not exhaustive.

## The rate

Not established: the rate.

## Another finding

`CI-FLAKE-MACOS-TERMINAL-INTERRUPT-LEFT-THE-AGENT-TREE-ALIVE`
(`findings/P3_correctness_202611220300_a-terminal-interrupt-left-the-agent-tree-alive-on-hosted-macos.md:14`)
records the same assertion failing in the `SIGINT` test,
`terminal_interrupt_kills_the_isolated_tree`, on a hosted macOS runner.

## What the change that takes this up should do

Keep the assertion that the marker does not exist after the quit, with no retry, skip or weaker
assertion. Make observable, when it fails, what of the isolated tree was alive and when the marker
was written, relative to the signal's submission and to Upstroke's exit.
