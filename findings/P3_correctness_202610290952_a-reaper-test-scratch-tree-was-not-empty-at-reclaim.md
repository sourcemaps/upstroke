---
id: PR345-REAPER-TEST-SCRATCH-TREE-NOT-EMPTY-AT-RECLAIM
severity: P3
disposition: deferred
category: correctness
pr: 345
reviewed_sha: ff6ada29b3b1d65a2f92c8f20418db8190251228
location: src/agent/proc/tests.rs:3348
provenance: undetermined
first_bad:
guard: a follow-up change that establishes what still wrote into `unix_reaper_kills_labeled_containers`' bare-dies scratch tree when the tree was reclaimed, and orders that reclaim after it, with the scratch guard's reclaim panic kept
---

## Failure sequence

Observed once, and not reproduced. PR #345's CI run 40847264881, job 123358376584 (`test (macos-latest)`), ran at
`ff6ada29` through the merge `bf3dc0da`, on runner image macos-26-arm64 20261013.0424.1.

1. **The test failed in the lib harness.** `agent::proc::tests::unix_reaper_kills_labeled_containers` printed
   `... FAILED`. Its failure block reads: "panicked at src/rundir/scratch_tree.rs:761:21: scratch tree
   /var/folders/n6/hn37q6pj7sj_9dmqqc2113800000gn/T/upstroke-bare-dies-2SC531W24P was not reclaimed: Directory not
   empty (os error 66)".
2. **The lib summary** is `3423 passed; 1 failed; 131 ignored`, finished in 1502.92 s. Cargo exited 101, so main and probe
   did not run.
3. **The panic is the reclaim's, not an assertion's.** Read from the source at `ff6ada29`:
   - each of the test's three cells holds a scratch tree (`src/agent/proc/tests.rs:3348`);
   - the cell's docker stub appends every invocation's arguments to `argv.log` in that tree before it acts, and its
     `kill` and `rm` create `killing` and `removed` there (`:3356` to `:3360`);
   - when the cell ends, the tree's guard reclaims it with `fs::remove_dir_all` (`src/rundir/scratch_tree.rs:335`);
   - a failed reclaim panics only on the arm for a thread that is not unwinding (`:761`). So every assertion of the
     bare-dies cell had passed before the reclaim failed, and the path-dies and path-lives cells did not run.
4. **Nothing in the cell waits for the reaper process** (whose pid it reads at `:3409`), or for that process's docker-stub
   children, to end before the tree is reclaimed.
5. **A candidate mechanism, not established:** a process still writing into the tree while `remove_dir_all` ran left it
   not empty for the final directory removal. Neither the writer nor the cause is identified.

**Kept separate:**
- **Every earlier result** in the retained native logs is `... ok`. On macOS that is runs 40797944126, 40806319069,
  40815706494, 40820327439 and 40831274212, and the merge-queue runs 40834103792 and 40838006947; on Ubuntu it is every
  run. The test is `cfg(unix)`, so Windows does not run it.
- **The PR changes no path under `src/agent/` or `src/rundir/`.** `src/agent/proc/tests.rs`, `src/agent/proc.rs` and
  `src/rundir/scratch_tree.rs` are byte-identical at master `478592e0` and at `ff6ada29`. That establishes no cause and
  does not exclude an interaction.
- **Nothing is claimed beyond this one observation:** no flake, no pre-existing cause, no product regression, no
  harmlessness. The 45-minute budget played no part, because the job ended in 27 min 38 s.

## What the change that takes this up should do

- **Establish the writer** from a reproduction or from the reaper's own record, not from this one log.
- **If it is the reaper or its stub children,** make the cell wait for them to end before its tree is reclaimed. Keep the
  reaper's assertions unchanged.
- **If it is the reaper's own docker calls,** judge them against the reaper's contract before changing the test. The
  reaper's existing findings are `PR328-REAPER-DOCKER-WAIT-HAS-NO-DEADLINE-AFTER-SIGKILL` and
  `PR172-REAPER-ROUNDS-STUB-NEVER-RAN`.
- **Keep the scratch guard's panic on a failed reclaim:** a leaked tree must still fail the test.

## A Linux sighting of the same test, 2026-11-10

1. **The test failed in a local run, not in CI.** In a full local run of the test suite on the operator's build machine,
   on Linux, on 2026-11-10 at about 22:00 UTC at commit `62ecddd`, `unix_reaper_kills_labeled_containers` failed. It
   panicked at `src/rundir/scratch_tree.rs:761:21`, the scratch guard's reclaim, with "scratch tree
   /tmp/upstroke-bare-dies-AS947RAKZF was not reclaimed: Directory not empty (os error 39)".
2. **The platform and the error number differ from this finding's sighting; the step and the meaning do not.** That
   sighting was on macOS, with `os error 66`. Both are the platform's "directory not empty", raised at the same reclaim
   of the test's bare-dies scratch tree.
3. **No rate is given.** The number of local runs that passed was not counted.

The same reclaim failure in `a_stopped_container_reaper_ends_its_caller_rather_than_releasing_it` is filed as
`LOCAL-RUN-STOPPED-REAPER-SCRATCH-NOT-EMPTY-AT-RECLAIM`.

## A hosted macOS sighting in the path-dies cell, 2026-12-02

This section records a sighting on native macOS CI, in the shape `findings/PROCESS.md` section 10
sets. The sections above are unchanged. It matches this file's test, panic and message:
`agent::proc::tests::unix_reaper_kills_labeled_containers`, panicking at
`src/rundir/scratch_tree.rs:761:21` with "scratch tree … was not reclaimed: Directory not empty
(os error 66)". One difference: the tree is the test's path-dies cell's, where both sightings above
were its bare-dies cell's.

| run | job | platform | date | pull request | checkout |
|---|---|---|---|---|---|
| `46804904202` (`pull_request`), attempt 1 | `143200548665`, `test (macos-latest, 12 of 12)`, runner `GitHub Actions 1000016216` | a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261123.0526.1` (log lines 17-18) | 2026-12-02, 03:45:59Z to 03:55:15Z | #471 at `bce6e682` | `505a5048` (log line 110), GitHub's merge of `bce6e682` into `master` `4c58f99f` (line 107) |

Read from the job's log as GitHub's API serves it, with ANSI escape sequences removed
(`~/selfhost-findings6-20261204/evidence/logs-c/job-143200548665.plain.log`, SHA-256
`19f223e5aa2e905d4dde1db8b8ef4aed0b212caa5fcfe18f8afc86b18543a44a`). Fetched on 2026-12-04 at
20:44Z, it is byte-identical, raw and stripped, to the copies saved on 2026-12-02 under
`~/selfhost-codex-batch-20261202/evidence/ci-red-46804904202/`.

- Line 1014 (03:50:31Z): `test agent::proc::tests::unix_reaper_kills_labeled_containers ... FAILED`,
  the log's only `... FAILED` line.
- Line 3015: the panic at `src/rundir/scratch_tree.rs:761:21`. Line 3016:
  `scratch tree /var/folders/q2/p1t6rgxj5fj32g1dc7dmd49r0000gn/T/upstroke-path-dies-QH0T50MCHC was not reclaimed: Directory not empty (os error 66)`.
- Line 3022:
  `test result: FAILED. 2469 passed; 1 failed; 107 ignored; 0 measured; 1747 filtered out; finished in 312.98s`.
  Line 3025: `##[error]Process completed with exit code 101.`
- The job record (`~/selfhost-findings6-20261204/evidence/logs-c/run-46804904202-attempt-1-jobs.json`):
  step 6, the `cargo test` step, ran 03:46:16Z to 03:55:08Z and ended `failure`; steps 7 and 8 were
  `skipped`. 44 of the run's 46 jobs passed; the other failure was the aggregate `upstroke-ci` (job
  `143204331689`).

**What the test asserts, by line.** `src/agent/proc.rs`, the `src/agent/proc` directory and
`src/rundir/scratch_tree.rs` are the same at `4c58f99f`, at `bce6e682` and at `master` `d62550f1`,
and #471 changes no path under `src` or `tests`, nor `Cargo.toml`, `Cargo.lock` or `build.rs`,
against `4c58f99f` (`git diff --quiet 4c58f99f bce6e682` over those paths exits 0). The test
(`src/agent/proc/tests.rs:3291`) runs three cells in the order bare-dies, path-dies, path-lives
(lines 3342-3346), each holding a scratch tree (line 3348). A failed reclaim of a tree panics with
"was not reclaimed" only on the arm for a thread that is not unwinding
(`src/rundir/scratch_tree.rs:760-762`); the unwinding arm reports
"was not reclaimed while unwinding" (line 752) and does not panic. Read with the source, the log
shows that the bare-dies cell ended without a panic, that every assertion of the path-dies cell had
passed before its tree's reclaim failed, and that the path-lives cell did not run.

**The same checkout passed.** Attempt 2 of the same run re-ran the leg as job `143205780111`,
03:58:51Z to 04:07:15Z, on the same image version (log line 18) and the same checkout, `505a5048`
(lines 107 and 110). Line 1014 is
`test agent::proc::tests::unix_reaper_kills_labeled_containers ... ok`; line 3010 is
`test result: ok. 2470 passed; 0 failed; 107 ignored; 0 measured; 1747 filtered out; finished in 268.67s`.
Its log: `~/selfhost-findings6-20261204/evidence/logs-c/job-143205780111.plain.log`, SHA-256
`4bab300e6cf06eba6988ea04f02f999e73afa3316d9c5ecaa697c2ad0b3a88c5`, byte-identical, raw and
stripped, to the copies saved under `~/selfhost-codex-batch-20261202/evidence/ci-red-46804904202/`.
Attempt 2 ended with all 46 jobs `success`
(`~/selfhost-findings6-20261204/evidence/logs-c/run-46804904202-attempt-2-jobs.json`).

- **Established:** in one hosted macOS job, the reclaim of the test's path-dies scratch tree failed
  with `Directory not empty (os error 66)` after the bare-dies cell had ended; a re-run of the job
  on the same checkout passed the test.
- **Not established:** what was in the tree, or what wrote into it, when the reclaim ran.
- The log does not show the tree's contents, or any process of the cell still running when its tree
  was reclaimed.
- *Inferred, not established:* a process still writing into the path-dies tree while
  `remove_dir_all` ran left it not empty for the final directory removal.
- These readings are not exhaustive.
- **Not established: the rate.**
