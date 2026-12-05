---
id: PR119-MACOS-PROC-SUSPEND-CONTINUE-EXIT-BUDGET
severity: P3
disposition: deferred
category: correctness
pr: 119
reviewed_sha:
location: src/agent/proc.rs:8202
provenance: undetermined
first_bad:
guard: project owner / the slice that next opens src/agent/proc.rs, once a controlled macOS environment can measure it
---

## Failure sequence

One macOS (`test (macos-latest)`) run failed `agent::proc::tests::terminal_suspend_and_continue_cover_the_isolated_tree` at the **exit wait after `SIGCONT`**, not at the suspension-coverage assertion the test exists for: `wait_for_exit(&mut helper.child, Duration::from_secs(10))` returned `None` and the `expect("continued helper completes normally")` at `src/agent/proc.rs:8202` panicked; `test result: FAILED. 1806 passed; 1 failed; 34 ignored; finished in 242.38s`. The same commit passed the same leg on a rerun in place. No rate has been measured and the test name appears in no earlier record

## What the change that takes this up should do

Owner, as the ledger records it: project owner / the slice that next opens `src/agent/proc.rs`, once a controlled macOS environment can measure it.

**Deferred; nondeterministic on that runner, cause not established.** **The failure.** Run `33798030529`, attempt 1, job `100790356980`, at `4094c57973ffd7f76a9868d634296be8b0f9a3f1` (PR #119). A normal assertion failure with a `failures:` section and a `test result:` line, so not the `PR43-MACOS-PROC-SIGNAL-FINGERPRINT` shape (`exit status: 143`, a different test) and not the C-004 SIGTERM shape. **The rerun.** `gh run rerun 33798030529 --failed` re-ran only the failed job at the byte-identical head: attempt 2, job `100810497995`, `test (macos-latest)` **success**, the test `ok`, `1807 passed; 0 failed; 34 ignored; finished in 288.63s`. One failed and one green attempt at one head prove nondeterminism on that runner and nothing else: not the absence of a defect in the head, and not its origin. That pair is not promoted to a rate. **What failed.** Not the suspension assertion the test exists for, which passed, but the test's own ten-second exit budget after `SIGCONT` (`wait_for_exit(&mut helper.child, Duration::from_secs(10))`, `src/agent/proc.rs:8201` at that head), which spans the helper's `SIGCONT` handler, a monitor thread polling every 10 ms, the worker's 50 ms poll of the `finish` file, the helper's own reap of it, and the helper's exit as a `cargo test` harness. On a `macos-latest` runner whose suite took 242 s, a fixed budget over that chain can expire under load; that is a reading of the code, not a measurement, and the cause is not established. **What addresses it: nothing yet.** Nothing in PR #119 touches `src/agent/`, and PR #125 changes only the forked helpers' startup `READY` waits, not this post-continue exit wait or the shutdown chain behind it; a helper can report `READY` promptly, pass the suspension assertions, and still take over ten seconds to exit. The test's exit budget is owed a load-tolerant fix of its own, by whoever next opens `src/agent/proc.rs`, and a measured rate is what would show whether that fix worked. **The guard is this row.** Whether the tests PR #119 adds to the same executable altered the scheduling this budget depends on is not argued either way.

Filed into `48f2af7a:reviews/FINDINGS.md` §2 from the PR #119 sweep as an unexplained macOS observation. The row carried no severity label; **P3** here is this migration's judgement from the consequence described above, not the reviewer's own word.

---

**2026-09-25: a second sighting, and the first pass/fail pair at one head that was not produced by a
targeted rerun.** PR #322 at `530360b6061585ae8b1d2c7286d4665729195c66`: `test (macos-latest)` **passed** in run
`36161615585` (job `108159324582`, 13m35s) and **failed** in run `36163224693` (job
`108164638316`, 12m45s) — two independent full runs of the same workflow at the byte-identical
head, one green and one red, rather than an attempt-2 rerun of the failed job.

The failure is this row's shape and no other: `agent::proc::tests::
terminal_suspend_and_continue_cover_the_isolated_tree`, panicking on `continued helper completes
normally`, at the exit wait after `SIGCONT` and not at the suspension assertions. It now reports at
`src/agent/proc/tests.rs:3064` rather than `src/agent/proc.rs:8202` — the module split moved the
line, and the `location` field above still names the pre-split path.
`test result: FAILED. 2752 passed; 1 failed; 70 ignored; finished in 643.66s`, against the 242 s
suite the row was filed on: the runner is now taking more than twice as long for the same fixed
ten-second budget, which is the direction the row's reading predicts.

**Still no rate.** Two sightings and one same-head pair are not one. What this adds is that the
nondeterminism survives a suite two and a half times longer, and that the pair no longer depends on
the rerun mechanism to produce it.

## A sighting in a merge-queue entry, 2026-12-03

This section records a sighting on native macOS CI, in the shape `findings/PROCESS.md` section 10
sets. The sections above are unchanged. It matches this file's test, assertion and message:
`agent::proc::tests::terminal_suspend_and_continue_cover_the_isolated_tree`, failing at the exit
wait after `SIGCONT`, `wait_for_exit(&mut helper.child, Duration::from_secs(10))`, whose
`expect("continued helper completes normally")` panicked. It now reports at
`src/agent/proc/tests.rs:3080`, where the 2026-09-25 sighting above gives `:3064`; the
frontmatter's `location` is unchanged.

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `47090857843` (`merge_group`), attempt 1 | `144199092318`, `test (macos-latest, 12 of 12)`, runner `GitHub Actions 1000017917` | a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261123.0526.1` (log lines 17-18) | 2026-12-03, 10:55:27Z to 11:06:57Z | #476 at `93c143be` | `943e5557` (log line 147), the queue's entry commit: parents `a8f97aab` and `93c143be`, tree `3c1fe6b6` |

Read from the job's log as GitHub's API serves it, with ANSI escape sequences removed
(`~/selfhost-findings6-20261204/evidence/logs-c/job-144199092318.plain.log`, SHA-256
`0613c321ea066ec23a977145612644629152e1d0b6b84e293d04d8f8c1e52088`). Fetched on 2026-12-04 at
20:44Z, it is byte-identical, raw, to the copy saved on 2026-12-03,
`~/selfhost-fix466-20261203/evidence/queue-47090857843/job-144199092318.raw.log`.

- Line 1059 (11:01:15Z):
  `test agent::proc::tests::terminal_suspend_and_continue_cover_the_isolated_tree ... FAILED`,
  the log's only `... FAILED` line.
- Line 3111: the panic at `src/agent/proc/tests.rs:3080:10`. Line 3112:
  `continued helper completes normally`.
- Line 3116: the `failures:` list names this test alone. Line 3118:
  `test result: FAILED. 2526 passed; 1 failed; 107 ignored; 0 measured; 1755 filtered out; finished in 378.23s`.
  Line 3121: `##[error]Process completed with exit code 101.`
- The job record (`~/selfhost-findings6-20261204/evidence/logs-c/run-47090857843-attempt-1-jobs.json`):
  step 6, the `cargo test` step, ran 10:55:51Z to 11:06:51Z and ended `failure`; steps 7 and 8 were
  `skipped`. 44 of the run's 46 jobs passed; the other failure was the aggregate `upstroke-ci`
  (job `144205675107`).

**What the test asserts, by line.** `src/agent/proc.rs` and the `src/agent/proc` directory are the
same at `943e5557`, at its first parent `a8f97aab` and at `master` `d62550f1`. In the test
(`src/agent/proc/tests.rs:3052`) the suspension assertions come first (lines 3061 and 3069); then
`finish` is written (line 3074), `SIGCONT` is sent to the group (line 3078), line 3079 waits up to
ten seconds for the helper to exit, and line 3080 is that wait's
`.expect("continued helper completes normally")`. The same message is at line 3180, in
`an_ignored_sighup_does_not_wake_a_suspended_tree` (line 3162); the panic line, log line 3111, names
`terminal_suspend_and_continue_cover_the_isolated_tree`.

**The same tree passed.** #476's unchanged head was enqueued again. The entry commit `19dd6a43` has
the same parents and tree as `943e5557`: `a8f97aab`, `93c143be`, `3c1fe6b6`. Its CI run
`47095166467` (`merge_group`), attempt 1, created 11:21:39Z, concluded `success`, 46 of its 46
jobs (`~/selfhost-findings6-20261204/evidence/logs-c/run-47095166467.json`). Its leg 12 of 12, job
`144214068222`, 11:21:41Z to 11:26:10Z, ran on image version `20261130.0538.1` (log line 18), a
later version than the red's, and checked out `19dd6a43` (line 111). Line 676 is the test `... ok`;
line 3063 is
`test result: ok. 2527 passed; 0 failed; 107 ignored; 0 measured; 1755 filtered out; finished in 169.10s`.
Its log: `~/selfhost-findings6-20261204/evidence/logs-c/job-144214068222.plain.log`, SHA-256
`3f805d7025c589d54c4d3367e14fda515568e47061fa6cab86fe51fc07dd8552`. #476 merged as `19dd6a43`, which
is on `master`.

- **Established:** in one hosted macOS job of a merge-queue entry, the test's ten-second wait for
  the helper to exit after `SIGCONT` ran out; the same tree's next entry passed the test on a later
  image version.
- **Not established:** whether the tree never resumed or resumed too slowly. The log records only
  the timeout.
- The log does not show the helper's or its worker's state when the wait ran out, or the runner's
  load. The red leg's library suite finished in 378.23 s, the passing entry's in 169.10 s.
- *Inferred, not established:* the helper exited only after the ten-second budget had run out, on a
  slower runner.
- *Inferred, not established:* the continued tree did not resume, and the helper would not have
  exited.
- These readings are not exhaustive.
- **Not established: the rate.**
