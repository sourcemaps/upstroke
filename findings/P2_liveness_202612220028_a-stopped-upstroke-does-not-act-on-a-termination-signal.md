---
id: STOPPED-PARENT-DEFERS-TERMINATION
severity: P2
disposition: deferred
category: liveness
pr: TBD
reviewed_sha: 2b7a8d163c3bc26aa8f8c78ddbdc6368e80a8716
location: src/agent/proc.rs:2273
provenance: pre_existing
first_bad: 5b3578ba4f605bd6a79ad678c2f95850e7952094
guard: deferred: one process alone has to stop and resume the run, and it has to leave the thread that took a termination signal time to run its handler
---

## Failure sequence

An operator suspends Upstroke with Ctrl-Z. The guard helper then resumes the stopped process four times a second, so that
a termination signal sent to its process id alone is seen. Each time, the thread that runs the SIGCONT handler looks for a
termination signal and, when it finds none, stops the process again with SIGSTOP. That stop is made in the wrong place, and
it goes wrong in two forms.

**First form: a termination signal is not acted on.** The operator sends SIGTERM by process id. A second thread takes it off
the queue but has not had the processor yet, so its handler has not run: the signal is neither pending nor recorded. The
first thread stops the process again before the second one runs, and the next resume repeats it. On a busy machine Upstroke
stays stopped after `kill` for as long as the second thread loses that race. The agent's process group stays stopped with
it, and is not killed.

**Second form: a resumed run stops again.** While the handler of one thread is between its look and its SIGSTOP, the
operator resumes the run. The resume is recorded, and the guard sends its one SIGCONT and disarms. The SIGSTOP comes after
it, and nothing resumes the process again until the operator does. The same happens when the probe helper is slow and its
SIGCONT arrives after the operator's.

## What was measured

First form, on an Ubuntu build machine, 2026-12-22, unmodified commit 56820b0d, with the test
`pid_directed_termination_kills_a_suspended_tree_without_continue`, which allows ten seconds:

- idle: 0 of 8 runs failed;
- eight runs at once on four processors that also ran eight busy loops: 26 of 80 failed. In each failed run the stopped
  process's context switches rose with the guard's resumes, and one of its threads had SIGTERM blocked with no signal
  pending, which is a handler that was set up and never ran;
- the same load with a scratch build that waited before the SIGSTOP: no wait, 23 of 80 failed; 1 ms, 0 of 80; 5 ms,
  0 of 80. At twice the load per processor, 1 ms and 5 ms: 0 of 60 each.

This is how the race was told apart from a machine that is only slow: the same load passes every time once the thread has
a millisecond to run in. It is established for the build machine only. The reds of the same test in hosted CI have a section
of their own below, and their cause is not established.

Second form, on the same machine, 2026-12-22, unmodified code, with resumes aimed at the half millisecond around the
guard's first wake-up: 20 of 500 left the run stopped, and 60 of 385 on two processors shared with four busy loops. For a
resume at a random moment on an idle machine that is about 1 in 12,500.

## The same test in hosted CI

The test is `agent::proc::tests::pid_directed_termination_kills_a_suspended_tree_without_continue`. It is recorded here because
this record's build-machine runs fail in the same test, at the same assertion and with the same message.

**What the log and the source show.** The test stops a helper Upstroke and its agent with SIGTSTP, waits until the helper is
stopped, and sends SIGTERM to the helper's process id alone. The helper had not exited ten seconds later.

**What the test asserts** (`src/agent/proc/tests.rs:2826-2828` at `42fba9d2`): after that SIGTERM the helper exits within ten
seconds. The message is "PID-directed termination did not release the stopped Upstroke process".

**Sighting of 2026-12-22.** Run 51126784279, attempt 1, job 157888730823, `test (ubuntu-latest, 3 of 4)`, pull request #786, whose
change does not touch `src/agent/`. The job checked out GitHub's merge commit
`42fba9d23a4aba642cd844a02995e428d6ff9efe`, which merges `e5acbfc6` into `31ba522d`. Its log is
`actions/jobs/157888730823/logs`; with the ANSI escape sequences removed, its SHA-256 is
`e19d39394803e6a47d1c316c561023b26eeaa743646927e7508801f4e98d1f44`.

| Line | What it shows |
|---|---|
| 96, 123 | the commit checked out |
| 643 | `FAIL [  10.084s] ( 259/1245)` and the test's name |
| 654 | `test result: FAILED. 0 passed; 1 failed`, `finished in 10.07s` |
| 658-659 | the panic at `src/agent/proc/tests.rs:2828:10`, and the message |
| 1649 | `1245 tests run: 1244 passed, 1 failed, 3945 skipped` |

**The same tree's pass.** Attempt 2 of that run, job 157897398794, checked out the same commit (lines 96 and 123 of its log), and
the test passed in 1.871 s (line 474). That log's SHA-256, made the same way, is
`86c8568a2970e104fabc3dcf9a26885e44432bb2d461feb14b4885f87f98b5d4`.

**The rate.** 13 of 650 Ubuntu suites, 2026-12-17 to 2026-12-21:

- the population is every run of the `CI` workflow created from 2026-12-17T00:00Z to 2026-12-21T23:46Z, 642 runs, whatever
  its conclusion;
- a suite is one attempt of a run with at least one `test (ubuntu-latest, ...)` job that ended in success or failure;
- the failing runs, each in attempt 1, by the day the job ended:
  - 2026-12-17: 50176242103, 50182359039;
  - 2026-12-18: 50207161746, 50211015909, 50216342165, 50220180573, 50232192564, 50320627510;
  - 2026-12-19: 50418966911, 50420634500, 50428246117, 50433946114;
  - 2026-12-20: 50578252585.

All 13 logs show the same message, at `src/agent/proc/tests.rs:3053:10` in the commits that ran. The sighting of 2026-12-22 is
later than this window and is not in the rate.

**Established:** in each of these 14 jobs the helper had not exited ten seconds after the SIGTERM.

**Not established:** why. That includes whether either form above took place in hosted CI.

**What the log of 2026-12-22 does not show:**

- whether the SIGTERM was pending, blocked or taken by a thread;
- whether the guard resumed the helper, and how often;
- how busy the hosted machine was.

**Candidate readings:**

- *Inferred, not established:* the first form took place, and the thread that took the SIGTERM did not run before each new stop.
- *Inferred, not established:* the hosted machine gave the helper or its guard too little processor time in those ten seconds.
- *Inferred, not established:* the guard did not resume the stopped helper.

These readings are not exhaustive.

## What the change that takes this up should do

Let one process alone decide between stopping and resuming the run, so that a stop cannot follow the resume it should have
come before, and give the thread that took a signal time to run before the process is stopped again. The run is then awake
for longer at each wake-up. The kernel hangs up a job that loses its last shell only when a process of the job is stopped at
that moment, so the change must also keep one stopped while the run is awake.
