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

**Fifteen more sightings, 2026-12-22 to 2026-12-24.** The same assertion failed with the same message, at
`src/agent/proc/tests.rs:2828:10`, in fifteen more `test (ubuntu-latest, ...)` jobs, each in attempt 1 of its run. None of the
changes in front of them touches `src/agent/proc.rs` or its tests.

| Change | Run | Job and its part | Commit checked out | Failed at |
|---|---|---|---|---|
| #799 | 51138482682 | 157929602172, 3 of 4 | `4333bff0b0bdf7394d558a2fc6d9accde9e98ed4`, GitHub's merge of `715a95e1` into `fe5f2307` | 2026-12-22T18:41:55Z |
| #813, in the merge queue | 51260237259 | 158341598369, 4 of 4 | `5a9e83f32c2f075321700cbe136c58138de8f856`, the queue's merge of `0fbf1f4a` into `4cab7a9c` | 2026-12-23T05:55:44Z |
| #805, in the merge queue | 51285633164 | 158425024763, 1 of 4 | `7599e3f7991b1f853c6da1d0173f3e63c2d587ec`, the queue's merge of `5b4261d6` into `ce45a8f7` | 2026-12-23T08:24:56Z |
| #801 | 51304226965 | 158488578157, 1 of 4 | `fba852e7070b9513334aeb15a45b88ca9c5245bf`, GitHub's merge of `949e45ea` into `284e16c3` | 2026-12-23T10:04:31Z |
| push to `master`, the merge of #784 | 51307172325 | 158498350110, 1 of 4 | `0dec0f3c84fbf532b09588cbe5e10aa0cf7b1f3e` | 2026-12-23T10:19:12Z |
| #806 | 51409716012 | 158852360048, 1 of 4 | `07cd7e69ce4a765a91848ffb6fa6028317783d3b`, GitHub's merge of `04e89f73` into `cf25a646` | 2026-12-23T18:45:44Z |
| #806, in the merge queue | 51417131441 | 158877794684, 1 of 4 | `36c5be9bbde4065e2ecc8a789e2a3acc09317845`, the queue's merge of `04e89f73` into `7c324f27` | 2026-12-23T19:22:11Z |
| #828, in the merge queue | 51419899105 | 158887121415, 1 of 4 | `ba98e638a71c609b4bb869b999d7aa1c86705308`, the queue's merge of `63f011a4` into `7c324f27` | 2026-12-23T19:35:45Z |
| #809 | 51444792917 | 158972911295, 1 of 4 | `b7b97f81e19681dae004fe82c8e09b0b213dd41e`, GitHub's merge of `006f1c33` into `3c023f8c` | 2026-12-23T21:45:31Z |
| push to `master`, the merge of #831 | 51479849756 | 159090831702, 1 of 4 | `7dc066ddc278248e144914049d047e9a520ae15f` | 2026-12-24T01:13:29Z |
| #821, in the merge queue | 51487198366 | 159115250412, 1 of 4 | `beba686fb3fa340811d7f9cde52a582a71ec31de`, the queue's merge of `39d5f138` into `f7516a95` | 2026-12-24T02:02:00Z |
| #807 | 51492651820 | 159133394467, 1 of 4 | `232e64443a8505d52b061772bab254922e775778`, GitHub's merge of `f54832a2` into `694f4781` | 2026-12-24T02:37:55Z |
| #807 | 51503148183 | 159167714668, 1 of 4 | `c2d5ef700593e7474d5db2122911319b64f975c9`, GitHub's merge of `09843b1c` into `694f4781` | 2026-12-24T03:49:06Z |
| #834 | 51518980738 | 159219095793, 1 of 4 | `bfca00f711c1930252e78702c7626d2cd398d44a`, GitHub's merge of `99202512` into `8a418346` | 2026-12-24T05:38:27Z |
| #839 | 51559288141 | 159351767577, 1 of 4 | `a7c2a259835aed217196fce19209c621f367caf2`, GitHub's merge of `1da542b4` into `6053faa8` | 2026-12-24T09:53:20Z |

Each job's log is `actions/jobs/<job>/logs`. The table gives its lines, and its SHA-256 with the ANSI escape sequences removed.

| Job | Commit | `FAIL` and time | `test result: FAILED` | Panic and message | Summary | SHA-256 |
|---|---|---|---|---|---|---|
| 157929602172 | 96, 126 | 643, 10.084s | 654 | 658-659 | 1650: 1245 tests run, 1 failed | `ed708b880c2dbb4928220adce4d0254659e75b603cf442b30f2e7bf4d10779e2` |
| 158341598369 | 96, 110 | 625, 10.111s | 636 | 640-641 | 1670: 1280 tests run, 1 failed | `af87ae94b60e7ef98a775d93058398723a5ec12d47d1b267d5a484c4a81aab56` |
| 158425024763 | 96, 110 | 627, 10.113s | 638 | 642-643 | 1677: 1286 tests run, 1 failed | `4063f3fc2495d08cc3e7aed287659c2abceb7ac485774b687a514d227b77e186` |
| 158488578157 | 96, 126 | 645, 10.078s | 656 | 660-661 | 1704: 1298 tests run, 1 failed | `5a8881a114c19d74081a943df204d6612990ccf3e02ceee476b7c7e74de35722` |
| 158498350110 | 96, 110 | 624, 10.111s | 635 | 639-640 | 1678: 1288 tests run, 1 failed | `6be66a28a974902d5b3cf70a29810671e06e0520e6f2146b7d150da2124f1b81` |
| 158852360048 | 96, 126 | 647, 10.074s | 658 | 662-663 | 1700: 1295 tests run, 1 failed | `a9303ca63c9820bb0f08109caf8c0687d035690bccf24753f66100a675704175` |
| 158877794684 | 96, 110 | 627, 10.117s | 638 | 642-643 | 1685: 1296 tests run, 1 failed | `e6f5053d0b22b7091a3aa8d1691ee2866e8d0b68ad2bfa7c0f69ec192e2717f1` |
| 158887121415 | 96, 110 | 624, 10.107s | 635 | 639-640 | 1686: 1296 tests run, 1 failed | `7b23ac01edc25191fcd19a5eebf5d055edcb2e2596672ad51b3ad514e5cd5b84` |
| 158972911295 | 96, 126 | 645, 10.107s | 656 | 660-661 | 1722: 1310 tests run, 1 failed | `497c1285ee4b842474afcb1d5f8aa039c42f7a81ad42d1c90db185d48cd893b9` |
| 159090831702 | 96, 110 | 629, 10.115s | 640 | 644-645 | 1709: 1311 tests run, 1 failed | `11ad6ccb7fd61f5979a6225eff05873c4dc3ece2bce2e21e222d53fb76843f4b` |
| 159115250412 | 96, 110 | 629, 10.109s | 640 | 644-645 | 1706: 1313 tests run, 1 failed | `559f4e7a8988c7eb778fa5a44ec33612ac3e954f53f8e99bf3b3da63934c57af` |
| 159133394467 | 96, 126 | 656, 10.073s | 667 | 671-672 | 1730: 1322 tests run, 1 failed | `708fbc310f1d1a81c250e3cd25032b42ee44af7f53bbb08dfd4a908c72ac5a6f` |
| 159167714668 | 96, 126 | 654, 10.141s | 665 | 669-670 | 1734: 1322 tests run, 1 failed | `60a9c69e648417247a2fd30aa1fc075b5f8fcf96034821c37f0b59e96d8aaf7a` |
| 159219095793 | 96, 126 | 648, 10.103s | 659 | 663-664 | 1720: 1315 tests run, 1 failed | `a48161e7f842d0463457261ce2b3ea55a119b3c84bdc9057c9681bdcc6a2913c` |
| 159351767577 | 96, 126 | 647, 10.099s | 658 | 662-663 | 1725: 1316 tests run, 1 failed | `d25ecbf3b1d15d8d870e3940a0733692445555b4b3f29f15d97b6d8cfecc6c98` |

**The same trees' passes.** Attempt 2 of nine of these runs checked out the same commit, and the test passed there:

| Change | Job | Commit | `PASS` and time | SHA-256 |
|---|---|---|---|---|
| #799 | 157939434135 | 96, 126 | 470, 1.609s | `d0960cfa85c91ec279fe2c6959785fd4b288df8563f8101623b34daaf1b6bd74` |
| #801 | 158497169705 | 96, 126 | 483, 1.874s | `27255b8441eb82b3cad0363bc6a6ad23db6532856d592093e1f2c2dffe9669fa` |
| push to `master` | 158507097501 | 96, 110 | 462, 1.685s | `92014613c58090d9e6a32715c452861b4805557ca1de60f4d40d2d1e239c5336` |
| #806 | 158860454393 | 96, 126 | 508, 2.612s | `11adf363133322b37a2256694f6caa1b3b5e986c6f3244b6746c92708979223f` |
| #809 | 158979597489 | 96, 126 | 645, 5.660s | `f9dbab1c99d9caa68c6648d14a551619880f91d46dc987f14c49aa0378193662` |
| push to `master` | 159101440147 | 96, 110 | 459, 1.589s | `cee805e7a07cf52b9bc01c186cef421e2724a0292393d28f1736a8ee9163f3b1` |
| #807 | 159174015671 | 96, 126 | 465, 1.613s | `f8d040c89244ba63040925276c4c891808f956c0dc32d1f2f67a4d4139715655` |
| #834 | 159225288900 | 96, 126 | 465, 1.631s | `c110c0b11b5fe17310d278179c588559e3b5b5ad2ce4789b4a95383cd5330cee` |
| #839 | 159358845986 | 96, 126 | 466, 1.904s | `5e7d1ff26b1ce16219d3abb15cd460252a642fe1b4baea94f9a9c5cebd4ae4ee` |

These runs have one attempt each, so their trees have no second run of this job: #813 in the merge queue, #805 in the merge queue, #806 in the merge queue, #828 in the merge queue, #821 in the merge queue, #807.

**The rate.** 13 of 650 Ubuntu suites, 2026-12-17 to 2026-12-21:

- the population is every run of the `CI` workflow created from 2026-12-17T00:00Z to 2026-12-21T23:46Z, 642 runs, whatever
  its conclusion;
- a suite is one attempt of a run with at least one `test (ubuntu-latest, ...)` job that ended in success or failure;
- the failing runs, each in attempt 1, by the day the job ended:
  - 2026-12-17: 50176242103, 50182359039;
  - 2026-12-18: 50207161746, 50211015909, 50216342165, 50220180573, 50232192564, 50320627510;
  - 2026-12-19: 50418966911, 50420634500, 50428246117, 50433946114;
  - 2026-12-20: 50578252585.

All 13 logs show the same message, at `src/agent/proc/tests.rs:3053:10` in the commits that ran. The sixteen
sightings described above are later than this window and are not in the rate.

**Established:** in each of these 29 jobs the helper had not exited ten seconds after the SIGTERM.

**Not established:** why. That includes whether either form above took place in hosted CI.

**What the logs of the sixteen sightings do not show:**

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
