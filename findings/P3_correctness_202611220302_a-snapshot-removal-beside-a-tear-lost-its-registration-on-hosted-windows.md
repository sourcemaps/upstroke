---
id: CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: fe2b9bc58af6c3eae0d0a9da64ac25a159db374f
location: src/workspace.rs:5821
provenance: undetermined
first_bad:
guard: "a red of this test after the merge of the pull request that repairs FUD-FULL-NONCANONICALSTORE: it is recorded here with the values its report printed and goes to a ruling; or, with no such red recorded, the findings pull request after the hundredth finished push run of CI on master since that merge, which deletes this file with a fixed row naming that pull request and the count"
---

# A snapshot's removal beside a tear its writer finished left the snapshot registered on a hosted Windows runner

## Failure sequence

    the test makes a gate snapshot and plants a torn foreign registration beside it
    -> a writer thread waits for the registry access to fail once on the tear, then finishes the tear
    -> the snapshot is dropped, and its removal runs as a tolerant registry access
    -> the writer finished (the removal failed on the tear at least once), and the snapshot's directory is gone
    -> `git worktree list --porcelain` still lists the snapshot, as prunable
    -> the assertion at `src/workspace.rs:5821` fails: "the snapshot's registration is gone"

`workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`
(`src/workspace.rs:5797`) is T-L4 of follow-up D (`docs/internals/workspace.md`, the note on this
test). It:

1. makes a gate snapshot in a private store (`:5803-5806`);
2. plants a torn registration, `foreign-remove`, in the repository's `.git/worktrees/`: a `gitdir`
   and an empty `commondir`, with no `HEAD` (`plant_a_torn_registration`, `:5548`);
3. starts `OnceContended` (`:5564`), a thread that polls `contended_attempts` every 1 ms, for up to
   60 s. Once the count moves, meaning one registry access has failed and decided to attempt again,
   it finishes the tear: it writes `HEAD` and then `commondir` (`finish_the_registration`, `:5559`);
4. drops the snapshot (`:5812`) and joins the writer (`:5813`);
5. asserts, in this order: the writer finished (`finished.is_some()`, `:5814`); the snapshot's
   directory is gone (`:5818`); `git worktree list --porcelain` lists no `upstroke-gates-` entry
   (`:5821`); the store's `intents` directory is empty (`:5825`).

The drop is `impl Drop for GateWorkspace` (`:2664`). It calls `cleanup_gate_workspace` (`:2467`)
and **discards its result**: an `Err` only skips the ephemeral store's removal. The cleanup runs
the removal and its list as one attempt of `tolerant_registry_access`
(`src/workspace_manager.rs:2512`), with a veto that always answers `Again::Attempt`. The attempt
runs `git worktree remove --force <path>` and then `git worktree list --porcelain -z`. It succeeds
when the list does not register the path (`worktree_is_registered`, `:2593`), whatever the
removal's exit status. Only after the access succeeds does the cleanup run `remove_dir_all` on the
snapshot's directory and remove its intent (`:2508-2519`). In test builds the access's deadline is
**500 ms** (`src/workspace_manager.rs:9502`); in production it is 10 s (`:2319`).

The assertion takes a listed `upstroke-gates-` entry to mean that the removal did not take the
snapshot's registration. Its message prints the listing. It does not print the cleanup's result,
how many attempts the access made, what each removal said, or when the writer finished the tear
relative to those attempts. The drop has already discarded the cleanup's result, so the test cannot
print it today.

## The sighting

| run | job | platform | date | pull request | head |
|---|---|---|---|---|---|
| `44983136029` (`pull_request`) | `137087841949`, `test (windows-latest, 10 of 10)` | a GitHub-hosted `windows-latest` runner | 2026-11-22 | #399 | `2e72fba8`, an empty commit whose tree is `144485c7`'s |

Read from the job's log as GitHub's API serves it, with ANSI escape sequences removed (`evidence/job-137087841949.log`, SHA256
`ec4fa44094f98ccde842958734d710f5256eb2b53f721253665dbe84bac29ea2`):

- Line 2410: `test
  workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration
  ... FAILED`.
- Line 2461: the test panicked at `src\workspace.rs:5821:9`. Lines 2462-2474 give the message in
  full:

      the snapshot's registration is gone: worktree C:/Users/runneradmin/AppData/Local/Temp/upstroke-legacy-remove-tear-SZGYRRRJ3T/repo
      HEAD 959e2a3c9b42b007f492676aa77daef00b111197
      branch refs/heads/main

      worktree C:/Users/runneradmin/AppData/Local/Temp/upstroke-legacy-remove-tear-SZGYRRRJ3T/gate-store/worktrees/upstroke-gates-7068-01M80Q6Z1BYBCG32G15T2J4HWF
      HEAD 9430a5f7270444ad7b8897dbe33de740099a200f
      detached
      prunable gitdir file points to non-existent location

      worktree C:/Users/RUNNER~1/AppData/Local/Temp/upstroke-legacy-remove-tear-SZGYRRRJ3T/foreign-remove-checkout
      HEAD 959e2a3c9b42b007f492676aa77daef00b111197
      detached
      prunable gitdir file points to non-existent location

- Line 2482: `test result: FAILED. 2020 passed; 1 failed; 39 ignored; 0 measured; 1607 filtered
  out; finished in 468.68s`. This test was the job's only failure.

What the listing shows:

- **The snapshot is still registered, and its directory is gone.** Its entry is marked `prunable
  gitdir file points to non-existent location`: the registration in `.git/worktrees/` remains, and
  the checkout its `gitdir` names does not. That agrees with the assertion at `:5818`, which passed.
- **The tear was finished.** The foreign entry has a `HEAD`, which only the writer writes, and
  `finished.is_some()` at `:5814` passed. So at least one removal attempt failed and the access
  decided to attempt again. The foreign entry is prunable because the fixture never makes its
  checkout; that is expected, and the assertion does not look at it.
- **Two spellings of the temp root.** The foreign entry is spelled `C:/Users/RUNNER~1/…`, the 8.3
  short name the fixture wrote into its `gitdir` (`:5551-5554`). The repository and the snapshot
  are spelled `C:/Users/runneradmin/…`. The log does not show how Upstroke spelled the snapshot's
  path.

**The same tree passed this test twice.** In CI run 44968824584's job 137043887481, `test
(windows-latest, 10 of 10)` on `144485c7`, it passed. In CI run 44975798003's job 137065317614, the
same leg on `fe4bfa4e` (an empty commit on that tree), it passed too; that job failed on another
test, recorded as `CI-FLAKE-DISPATCH-SAMPLER-NO-KILL-WHILE-WRITING`
(`findings/P3_correctness_202611220301_the-dispatch-sampler-landed-no-kill-while-writing-on-hosted-windows.md`).
`2e72fba8` is an empty commit whose tree is `144485c7`'s.

**#399 does not touch `src/workspace.rs`** (ruling r36).

The test source was read at `fe2b9bc5`, where the assertion is at line 5821, the line the panic
names.

## What is and is not established

**Established.** In one job on a hosted Windows runner, a gate snapshot's drop beside a torn
registration ended with the snapshot's directory gone and its registration still listed. The
removal had failed at least once and the writer had finished the tear. The test failed on that
assertion, and it was the job's only failure. #399 does not touch `src/workspace.rs`, and the same
tree passed this test in the two runs before.

**Not established: why the registration stayed.** There are two readings. Each is inferred, read
from the source, and not run. The log does not tell them apart.

Both start from one fact of the source. The cleanup removes the snapshot's directory itself only
after the access succeeds (`:2508`). So either the access failed and Git's own removal took the
directory and not the registration, or the access succeeded while Git still registered the path.

1. **The access refused at its 500 ms deadline, and the drop discarded the refusal.** *Inferred,
   read from source, not run.* A `git worktree remove --force` deleted the snapshot's directory but
   not its entry in `.git/worktrees/`: it failed on the tear after the directory was gone, or it
   could not delete the entry on Windows. Each attempt spawns two Git children, and the writer
   finishes the tear only after the first failed attempt is counted. If one or two attempts used the
   500 ms, the access returned `RegistryRefused` (`src/workspace_manager.rs:2562-2570`) before an
   attempt ran past the finished tear. Or the later attempts could not take a registration whose
   directory was already gone. The drop discarded the refusal (`:2672`), and the cleanup never
   reached the intent. The log does not say how long this test's Git children took. Which step of Git's
   removal the tear fails, and whether Git removes a registration whose directory is gone, were not
   read here.
2. **The access succeeded while Git still registered the snapshot.** *Inferred, read from source,
   not run.* An attempt's list did not match the snapshot's path, so the attempt counted as success,
   and the cleanup then removed the directory with `remove_dir_all` and removed the intent. Then
   the test's own list found the entry. On Windows, `git_path_field_matches` (`:2634-2638`) compares
   Git's field, with `/` turned into `\`, to the path as Upstroke spelled it, and the listing shows
   two spellings of the temp root on this runner. *Against it:* the test passed on this tree twice,
   and a removal attempt failed at least once in this run (`:5814`). A list that never matches would
   have counted the first attempt as success, the writer would never have fired, and the test would
   have failed at `:5814`. So this reading needs a match that failed only on some attempts, or a
   first attempt that failed with the list's own error. Nothing in the log shows either.

If the second reading holds, Upstroke deleted a registered checkout's directory and left its
registration behind, in production code. Severity should then be reconsidered.

**What would establish each.** The failure would print the cleanup's result: `Ok`, or the refusal
with its attempt count and last failure. The drop discards that result today. It would also print,
for each attempt, the removal's exit status and stderr, and whether its list matched the snapshot's
path. It would print when the writer finished the tear, relative to those attempts and to the
access's deadline, and the snapshot's path as Upstroke spelled it. Under the first reading the
cleanup returned a refusal, the intent remains, and a removal's stderr names the failure. Under the
second, the cleanup returned `Ok`, the intent is gone, and an attempt's list did not match a path
Git still listed. The intent assertion at `:5825` would separate the two on its own. It runs after
the failed assertion, so this run never reached it.

**Not established: the rate.** One sighting. Other runs of this test were not counted.

## Related, not the same

- **`PR329-LEGACY-RUNS-IN-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`**
  (`findings/P1_correctness_202610020230_legacy-runs-in-linked-checkouts-race-the-shared-worktree-registry.md`)
  is the finding this test guards. It names it among follow-up D's regression tests for (e1) and
  (e2), a write in flight (`:169-174`), and names `cleanup_gate_workspace` among the accesses that
  died on a half-written entry (`:25`). This sighting is the regression test failing once on a
  hosted runner, not a recurrence that finding records. It is a relative, not a parent.
- **`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`**
  (`d431d220:findings/P3_correctness_202611211600_an-add-refused-at-once-took-three-seconds-on-hosted-windows.md`)
  records one whole `add_worktree` call taking 3.39 s, in another job on 2026-11-20, against the same 500 ms test deadline. It marks as inferred, not established, that the time was spent in the `git worktree add` attempt. That is a different test, with a different assertion: a wall-time bound on
  an add. Whether the two share a cause is not established.

Both ids were found as written. No other finding names this test or its tear fixture.

## A second sighting, 2026-11-25

| run | job | platform | date | pull request | head |
|---|---|---|---|---|---|
| `45706576310` (`merge_group`), attempt 1 | `139529985410`, `test (windows-latest, 4 of 22)` | a GitHub-hosted `windows-latest` runner, image `windows-2025-vs2026` version `20261116.315.1` (log lines 17-18) | 2026-11-25, 21:41:05Z to 21:47:17Z (the job's record; inside the leg's 40-minute limit, `.github/workflows/ci.yml:581`) | #432, in the merge queue | `a630311e`, the queue's merge of #432's head `4a774970` into `master` `d5aff4f5` (log line 96) |

Read from the job's log as GitHub's API serves it, with ANSI escape sequences removed
(`~/selfhost-findings-20261128b/evidence/job-45706576310-139529985410.log`, SHA256
`fa0e7a2ffeaf3ace1d8778f9f06324d829bd1be0e95438b49072406e841d567d`, the bytes of the copy saved on
2026-11-25, `~/selfhost-kit/evidence-unfiled/windows-reds-20261125/job-139529985410.log`; `cmp`):

- Line 414:
  `test workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration ... FAILED <1.423s>`.
  It is the only test line in the log that reads `... FAILED`.
- Line 466: the test panicked at `src\workspace.rs:5821:9`. Lines 467 to 479 give the message,
  "the snapshot's registration is gone:", and then the listing.
- In the listing, the snapshot is the entry at line 471,
  `C:/Users/runneradmin/AppData/Local/Temp/upstroke-legacy-remove-tear-83V93CZTSM/gate-store/worktrees/upstroke-gates-2532-01M8AAT1CV07BVCJAMHP3YXV9E`,
  with `detached` (line 473) and `prunable gitdir file points to non-existent location` (line 474).
- The foreign entry is at line 476, spelled
  `C:/Users/RUNNER~1/AppData/Local/Temp/upstroke-legacy-remove-tear-83V93CZTSM/foreign-remove-checkout`,
  with `HEAD c6e49ebb967c2c4d54009cfad15bfe746c248203` (line 477), `detached` (line 478) and
  `prunable gitdir file points to non-existent location` (line 479). The repository, at line 467, is
  spelled `C:/Users/runneradmin/AppData/Local/Temp/upstroke-legacy-remove-tear-83V93CZTSM/repo`.
- Line 487:
  `test result: FAILED. 88 passed; 1 failed; 4 ignored; 0 measured; 3821 filtered out; finished in 185.79s`.

Read from the run's attempt-1 job list as GitHub's API serves it, not from the log
(`~/selfhost-findings-20261128b/evidence/job-records/run-45706576310-attempt-1-jobs.json`, SHA256
`b8362aa05b26da050e3dfa66faa5487e871d2534373ddc5e8b7988c084243f63`): 44 of the run's 46 jobs
succeeded, and the two failures were this job and the aggregate `upstroke-ci` (job `139535023330`).

**What the test asserts**, by line at `a630311e`. There `src/workspace.rs` is the same as at
`fe2b9bc5`, where this file's first sighting read it, and it is unchanged at `master` `d431d220`.
The test is at line 5797, and the assertions this file lists are at their lines:
`finished.is_some()` (`:5814`), the directory gone (`:5818`), and the listing with no
`upstroke-gates-` entry (`:5821`), the one that failed; the first two run before it, so they held.

**What #432 changed:** two finding files (`git diff --name-only d5aff4f5 a630311e`).

**The same tree passed.** Run `45704197515` (`pull_request`, #432 at `4a774970`), job
`139524514740`, the same leg, 21:30:32Z to 21:38:42Z, on image version `20261123.321.1` (line 18),
checked out `94347fd` (line 109:
`HEAD is now at 94347fd Merge 4a774970ee0b77cfffa9cba22bd7f2b5a456db27 into d5aff4f54cc4b84368a39c395cc994bea29852f6`),
whose tree is `a630311e`'s (`84c7c4ec`). Line 431 logs the test `... ok <1.878s>`, line 479 reads
`test result: ok. 89 passed; 0 failed; 4 ignored; 0 measured; 3821 filtered out; finished in 221.53s`,
and line 481 reads "shard 4 of 22 reported 92 passing tests; its floor is 40". Its log:
`~/selfhost-findings-20261128b/evidence/job-45704197515-139524514740.log`, SHA256
`75f3f0e4b2e3d5a8110ac1895f38627e9220c690e324e629bc4f381f9738d04d`, the bytes of the copy saved on
2026-11-25 beside the red's (`cmp`). #432 merged at 2026-11-25T22:21:52Z.

**It passed on the same tree three times more.** Run `45709568289` (`pull_request`, #432 at
`4a774970`), job `139540165422`, the same leg, 22:01:17Z to 22:08:42Z, on image version
`20261116.315.1` (line 18), checked out `94347fd` (line 109): line 431 logs the test
`... ok <1.702s>`, and line 479 reads
`test result: ok. 89 passed; 0 failed; 4 ignored; 0 measured; 3821 filtered out; finished in 200.55s`.
The merge-queue run `45711166772`, job `139545654825`, the same leg, 22:12:13Z to 22:19:47Z, on
image version `20261123.321.1` (line 18), checked out `34604508` (line 96), a merge of `4a774970`
into `d5aff4f5` like `a630311e` and with its tree, `84c7c4ec`: line 415 logs the test
`... ok <1.739s>`, and line 463 reads
`test result: ok. 89 passed; 0 failed; 4 ignored; 0 measured; 3821 filtered out; finished in 203.97s`.
The push run `45712585657` of that commit to `master`, job `139550490130`, the same leg, 22:21:57Z
to 22:29:49Z, on image version `20261116.315.1` (line 18), checked it out too (line 96): line 415
logs the test `... ok <1.784s>`, and line 463 reads
`test result: ok. 89 passed; 0 failed; 4 ignored; 0 measured; 3821 filtered out; finished in 218.24s`.
Their logs, as GitHub's API serves them with ANSI escape sequences removed:
`~/selfhost-findings-20261128b/evidence/job-45709568289-139540165422.log`, SHA-256
`52893340a55eecf73589ee8ede6f995f86c1d33a1c59fb9d1f7245c7a11644cb`;
`~/selfhost-findings-20261128b/evidence/job-45711166772-139545654825.log`, SHA-256
`1b93a96d7145b5eba71d43488ca8f1ad7b33c8ef024e17da8b20ad6a1d5066e0`; and
`~/selfhost-findings-20261128b/evidence/job-45712585657-139550490130.log`, SHA-256
`76fa70865138a73a026ea90d7a4db957fe8369900621ddb68ad2e5e8433176bf`, each fetched for this record on
2026-11-28.

**What is and is not established for this sighting.**

- **Established:** the same assertion failed once more on a hosted Windows runner, in the merge
  queue, on a change of two finding files; the same tree passed this test in the pull request's
  run `45704197515`.
- The log does not show the cleanup's result, how many attempts the access made, or when the writer
  finished the tear relative to them.
- **Not established: the rate.**

## A third sighting, on hosted macOS, 2026-11-28

| run | job | platform | date | pull request | head |
|---|---|---|---|---|---|
| `46185777847` (`pull_request`), attempt 1 | `141105240146`, `test (macos-latest, 4 of 12)` | a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261123.0526.1` (log lines 17-18) | 2026-11-28, 20:19:23Z to 20:21:14Z (the job's record; inside the leg's 30-minute limit, `.github/workflows/ci.yml:281`) | #448 | `73e16c0a`, GitHub's merge of #448's head `80dfbaf8` into `master` `d431d220` (log line 107) |

The file's id, name and title say Windows, where its first two sightings were; this sighting is on
hosted macOS.

Read from the job's log as GitHub's API serves it, with ANSI escape sequences removed
(`~/selfhost-findings-20261129/evidence/job-46185777847-141105240146.log`, SHA-256
`bf0c902660895b0db1fb53562750fae5068576c8bc07c94f21fef6f64a178e2d`, fetched for this record on
2026-11-29; byte-identical (`cmp`) to the copy saved on 2026-11-28,
`~/selfhost-findings-20261128b/evidence/r120-scratch/step4-red/job-46185777847-141105240146.log`):

- Line 475:
  `test workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration ... FAILED`.
  It is the only test line in the log that reads `... FAILED`.
- Line 547: the test panicked at `src/workspace.rs:5821:9`. Lines 548 to 560 give the message,
  "the snapshot's registration is gone:", and then the listing.
- In the listing, the snapshot is the entry at line 552,
  `/private/var/folders/q2/p1t6rgxj5fj32g1dc7dmd49r0000gn/T/upstroke-legacy-remove-tear-QP687SXY6H/gate-store/worktrees/upstroke-gates-10349-01M8HX34N0CVGR1YQSXR4XXVJP`,
  with `detached` (line 554) and `prunable gitdir file points to non-existent location` (line 555).
- The foreign entry is at line 557, spelled
  `/var/folders/q2/p1t6rgxj5fj32g1dc7dmd49r0000gn/T/upstroke-legacy-remove-tear-QP687SXY6H/foreign-remove-checkout`,
  with `HEAD 8fbecfaeb790f24e996fdc1266124ac95c849c60` (line 558), `detached` (line 559) and
  `prunable gitdir file points to non-existent location` (line 560). The repository, at line 548, is
  spelled
  `/private/var/folders/q2/p1t6rgxj5fj32g1dc7dmd49r0000gn/T/upstroke-legacy-remove-tear-QP687SXY6H/repo`.
  The foreign entry's `gitdir` is the one the fixture writes (`src/workspace.rs:5551-5554`). The log
  does not show how Upstroke spelled the snapshot's path.
- Line 568:
  `test result: FAILED. 108 passed; 1 failed; 15 ignored; 0 measured; 4145 filtered out; finished in 43.00s`,
  after line 391, `Running unittests src/lib.rs`, the log's only `Running` line, and line 393,
  `running 124 tests`.

Read from the run's attempt-1 job list as GitHub's API serves it, not from the log
(`~/selfhost-findings-20261129/evidence/job-records/run-46185777847-attempt-1-jobs.json`, SHA-256
`f2360a7d1cc003076f5cf596d8033f36a279db05869045bf1e0495cc70c490c8`): 44 of the run's 46 jobs
succeeded, and the two failures were this job and the aggregate `upstroke-ci` (job `141107867673`).

**What the test asserts**, by line at `73e16c0a`. There `src/workspace.rs` is blob `b0015641`, as at
`fe2b9bc5`, where this file's first sighting read it, and at `master` `f71d591a`. The test is at
line 5797, and the assertions this file lists are at their lines: `finished.is_some()` (`:5814`),
the directory gone (`:5818`), and the listing with no `upstroke-gates-` entry (`:5821`), the one
that failed; the first two run before it, so they held.

On macOS the path comparison compiled is the `#[cfg(unix)]` arm of `git_path_field_matches`
(`src/workspace.rs:2628-2632`), which compares Git's field with the bytes of the path as Upstroke
holds it; the arm this file's second reading cites, `:2634-2638`, is the `#[cfg(windows)]` one.
Read at `73e16c0a`, not run.

**What #448 changed:** eleven finding files (`git diff --name-only d431d220 73e16c0a`), and nothing
outside `findings/`.

**The same tree passed.** Run `46182583568` (`pull_request`, #448 at `80dfbaf8`), job
`141095311147`, the same leg, 19:42:55Z to 19:47:34Z, on image version `20261123.0526.1` (line 18),
checked out `73e16c0a` (line 107:
`HEAD is now at 73e16c0 Merge 80dfbaf8f2cbef3aaa6d14ea090273da1160ca9f into d431d220f04a8fafd277b9bc55f4c113822167be`):
line 478 logs
`test workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration ... ok`,
and line 544 reads
`test result: ok. 109 passed; 0 failed; 15 ignored; 0 measured; 4145 filtered out; finished in 100.25s`.
Attempt 2 of run `46185777847`, a re-run of the failed jobs (ruling r120 step 8), job
`141109636682`, 20:35:28Z to 20:39:39Z, on image version `20261123.0526.1` (line 18), checked out
`73e16c0a` (line 107): line 477 logs the test `... ok`, and line 543 reads
`test result: ok. 109 passed; 0 failed; 15 ignored; 0 measured; 4145 filtered out; finished in 81.41s`.
Attempt 2's job list
(`~/selfhost-findings-20261129/evidence/job-records/run-46185777847-attempt-2-jobs.json`, SHA-256
`38ece33e0ffd73d59e10749950e01342102afca233691e2a8f6aebc48daaf431`) gives every job a new id; 44 of
its 46 jobs carry attempt 1's start and end times exactly, and the two that do not are this leg and
the aggregate `upstroke-ci` (job `141110765623`). The two logs, as GitHub's API serves them with
ANSI escape sequences removed:
`~/selfhost-findings-20261129/evidence/job-46182583568-141095311147.log`, SHA-256
`b8ea84c9cc8ad7a93d0d94b77102923d67126d74bf5ebfb8b5adf69e25da3475`, fetched for this record on
2026-11-29, with no earlier copy found on the operator's machine
(`~/selfhost-findings-20261129/evidence/earlier-copies/search.txt`); and
`~/selfhost-findings-20261129/evidence/job-46185777847-141109636682.log`, SHA-256
`28589454adfac671e606656f289a82f9e62842125e38b1ddb1895e49d83a9ddb`, byte-identical (`cmp`) to the
copy saved on 2026-11-28 beside the red's.

**On a later `master`, the same head passed it too.** The merge-queue run `46188151786`, job
`141112616274`, the same leg, 20:46:38Z to 20:48:48Z, and `master`'s push run `46188945196`, job
`141115098180`, 20:56:01Z to 21:01:35Z, each checked out `f71d591a` (line 111 of each), #448's head
merged into #447's merge `9c983a86`. That is not the same tree:
`git diff --name-only 73e16c0a f71d591a` lists #447's four paths, `src/workspace_manager/tests.rs`
and three finding files, this one among them. Lines 476 and 479 log the test `... ok`. Their logs:
`~/selfhost-findings-20261129/evidence/job-46188151786-141112616274.log`, SHA-256
`96f8f13203e96cb60cbf9a4008e110aa969f77087bd8def006a8717f6a23c950`, and
`~/selfhost-findings-20261129/evidence/job-46188945196-141115098180.log`, SHA-256
`af32a7805683012897b1b9040b2ea94f187efbca35ccd6919fb2a8a49bb818ef`, each fetched for this record
on 2026-11-29, with no earlier copy found (the same search).

**What is and is not established for this sighting.**

- **Established:** the same assertion failed once on a hosted macOS runner, on a change of finding
  files alone; the same tree passed this test in run `46182583568` and in the run's attempt 2.
- The log does not show the cleanup's result, how many attempts the access made, or when the writer
  finished the tear relative to them.
- **Not established: the rate.**
- `FUD-FULL-NONCANONICALSTORE`
  (`findings/P3_correctness_202610132109_a-non-canonical-store-path-lets-a-failed-snapshot-removal-pass.md:24-34`)
  records that with the snapshot store behind a symlink, macOS's `/var` to `/private/var` among its
  examples, the cleanup's attempt returns `Ok` after a removal that failed on another checkout's
  torn `commondir`, leaving the snapshot's registration of a deleted directory behind, and that this
  was executed with the test fixture under a `TMPDIR` behind a symlink.

## What the change that takes this up should do

- **Make the failure report the registration's state and the writer's end beside the removal**,
  as above. That needs the cleanup's result where the test can read it, which the drop discards
  today. Then decide the reading from the next sighting.
- **If the access refused at its deadline**, decide whether the test deadline or the test's
  removal is the thing to change. A schedule that holds only where the runner is fast is not
  enough.
- **If the access succeeded while Git still registered the path**, fix the success decision in
  production code, and reconsider severity.
- **Keep the assertion** that the snapshot's registration is gone. Do not retry or skip the test,
  and do not weaken the assertion, to get past this.

**A proposal, not adopted and not reviewed:** the failure message gives the cleanup's result. For
an `Err`, that is the refusal's text, which names the attempt count and the last removal's words.
It gives each attempt's removal exit status and stderr, and whether its list matched the path. It
gives the time the writer finished the tear, measured from the access's start beside each attempt's
start and the deadline. It gives the snapshot's path as Upstroke spelled it, and whether the intent
still exists. The listing stays in the message. There would be no retry, no skip and no weaker
assertion.

## What a failure of this test prints, from 2026-11-29

This test's failure messages were changed on 2026-11-29 by the pull request on this finding's claim
branch (ruling r125), which leaves this finding open. By line at `405864d0`, where the test is
`src/workspace.rs:5797-5845`:

- Before the writer is spawned, the test holds the snapshot's path and its intent's path
  (`src/workspace.rs:5807`) and reads `contended_attempts` for the repository's common git dir
  (`:5809-5810`).
- Directly after the writer is joined, it builds one report (`:5817-5824`), which reads
  `the cleanup held <path>; intent exists: <bool>; attempts failed: <n>; counted by the writer: <Some(n) or None>`.
  `<path>` is the snapshot's path as Upstroke holds it. `intent exists` is `Path::exists` on the
  snapshot's intent path after the drop: `false` when the path is absent, and also when its metadata
  cannot be read (`PR452-INTENT-LOOKUP-ERROR`). `attempts failed` is `contended_attempts` after the
  join less its value before the spawn. `counted by the writer` is the count the writer saw move
  before it finished the tear, or `None` when it saw none.
- The messages of the first two assertions, `finished.is_some()` (`:5825`) and the directory gone
  (`:5829`), end with `: ` and the report.
- The registration assertion (`:5836`) prints `the snapshot's registration is gone: `, the report,
  `; the cleanup's comparison finds it listed: `, a bool, `: ` and the listing. The bool is
  `git_path_field_matches`, the comparison the cleanup's list uses, applied to the held path and each
  `worktree ` line of the listing (`:5832-5835`). That listing is `git worktree list --porcelain`
  without `-z`, read line by line, while the cleanup's list reads `-z` output by NUL-delimited field
  (`:2593-2626`). So for a held path that holds a newline the bool reads `false`, whatever the
  cleanup's list finds (`PR452-REGISTRATION-LINE-FRAMING`).
- The intent assertion (`:5841`) and its message are as before, and the four assertions keep their
  conditions and their order.

What a failure does not print: each attempt's removal exit status and words, and when the writer
finished the tear relative to the attempts.

No red of this test has printed the report yet: none is recorded in this file by 2026-11-29. A later
red is recorded here with the assertion it failed at and the values it prints. A red at one of the
first three assertions prints the report (the held path, `intent exists`, `attempts failed` and
`counted by the writer`) and, at the registration assertion, `finds it listed` and the listing. A red
at the intent assertion prints only its message, `and so is its intent`, and no report.

The change that takes this up keeps the test's four assertions in their order, with no retry, skip
or weaker assertion, and says what the report printed on each red recorded here from 2026-11-29. It
makes observable what the report does not print, above.

## The comparison's change, from 2026-11-30

The pull request that repairs `FUD-FULL-NONCANONICALSTORE` (ruling r129) changed, on 2026-11-30, the
comparison the snapshot cleanup's list makes of a listed path with the snapshot's. By line at
`1a54c47a`, where this test is `src/workspace.rs:5811-5860`:

- `git_path_field_matches` (`src/workspace.rs:2628-2631`) is true when a `worktree ` field spells the
  snapshot's path as the cleanup holds it, or spells the path `resolved_spelling` (`:2633-2641`) gives:
  `fs::canonicalize` of the longest ancestor of the path's parent that resolves, passed through
  `strip_verbatim`, with the components below that ancestor and the path's own name joined back; `None`
  when no ancestor resolves. The three platform arms keep their bodies, as `git_path_field_spells`
  (`:2643-2658`).
- The cleanup's list calls it as before (`:2625`), and so does this test's report: `finds it listed`
  is that comparison (`:5847-5850`).
- This test's four assertions, their order and its messages are as before.

No red of this test is recorded in this file from 2026-11-29.

C2 (ruling r125 step 3) ran on `405864d0`, whose `src/workspace.rs` is the file before this change. With
the temp root behind a symbolic link, a 150 ms sleep directly before the cleanup's list and a 50 ms sleep
at the head of the writer's closure, this test failed at the registration assertion and printed
`intent exists: false`, `attempts failed: 1` and `finds it listed: false`, with the snapshot listed
`prunable` (`~/selfhost-tear-test-20261129/evidence/r125-controls/c2-link-sleeps.log`, SHA-256
`160296efbf5fef71ebd34e79988ca9159f3276c06bdbbdaa03f011572bd09d76`).

K4 (ruling r129 step 8) ran on `1a54c47a`; the head of the pull request that adds this section carries its
`src/workspace.rs` unchanged. With the same two sleeps behind the link, this test passed three times of
three
(`~/selfhost-store-path-20261130/evidence/r129-controls/k4-link-sleeps-1.log`, SHA-256
`b5c721973348271c5bbccaab4e02712b7a16f67216f52d95c1d60c7a00645e92`; `k4-link-sleeps-2.log`, SHA-256
`44eb7145519adfdf13e13ca8c21da0eef16bd1b1732a6501da1dc191a89ce67f`; `k4-link-sleeps-3.log`, SHA-256
`28e13b8662f91a9af861de99aa0feb1069c45b181cd3120d489fdaee600c0fdf`).

No hosted red has printed the report. No CI run of this repository from #452's first push
(2026-11-29T16:43:45Z) to 2026-11-30T16:05Z failed a test job
(`~/selfhost-store-path-20261130/evidence/hosted-ci-since-452.txt`, SHA-256
`fd5bcab127652ad61855e896426774a2621390b6e88905cdfd68c73242a9c991`).
So whether the three sightings recorded above had C2's sequence is not established.
