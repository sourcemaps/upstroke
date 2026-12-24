---
id: PR281-MACOS-KILL-TREE-SETTLE-ONLY-THE-DIRECT-CHILD
severity: P2
disposition: deferred
category: correctness
pr: 281
reviewed_sha: 2467df322b17ba8ee93eb345e1a19367c0b75e37
location: src/agent/proc/tests.rs:879
provenance: pre_existing
first_bad:
guard: the project owner / the round that next opens `kill_tree`'s Unix group settlement. Filed as its own fingerprint rather than as a member of `CLASS-INTERMITTENT-SUBPROCESS-KILL-SETTLE-RESIDUE-FAILURES`: that row, now closed, names four members and this is none of them
---

## Failure sequence

`agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns` fails intermittently
on macOS at `src/agent/proc/tests.rs:879:5` with *"kill_tree returned while a member of the child's
process group was still running and still holding its pipes: only the direct child was killed"*.
`kill_tree` returned before the whole process group had settled, so a caller that treats its return
as "the tree is gone" proceeds while a grandchild still holds the pipes.

**Four sightings between 2026-09-06 and 2026-09-13**, every one confirmed by its own `... FAILED`
line and its own panic in its own job log, all four at the identical assertion and identical
location. **One is on `master` itself.**

| run | job | date | branch | head |
|---|---|---|---|---|
| `34029807779` att. 1 | `101477152397` | 2026-09-06T11:17:22Z | `codex/findings-c0ad2fe0dd55` | `14032a25` |
| `34080563562` | `101614908628` | 2026-09-07T03:42:40Z | **`master`** | `25a9e189` |
| `34609680659` | `103296736013` | 2026-09-11T14:21:57Z | `findings/reclassify-the-p4-finding` | `63d149ee` |
| `34738739536` | `103674713617` | 2026-09-13T04:48:01Z | `fix-P1/security-trust_a-failed-sentinel-write-manufactures-a-matching-finding` | `339a238b` |

Derived by reading every failed and every cancelled `test (macos-latest)` job log in the
2026-09-06/13 window — 296 distinct logs — not by grepping for a mention.

**Why this is a row and not a member of an existing one.** `CLASS-INTERMITTENT-SUBPROCESS-KILL-SETTLE-RESIDUE-FAILURES`
(closed: `9bdb7b74:findings/P1_liveness_202609031117_intermittent-kill-settle-and-residue-failures.md`)
limits itself to four named fingerprints — `W2-MACOS-HOST-CONTAINMENT-ROLE-GROUP`,
`PR104-WINDOWS-SETTLE-PATH-HINT`, `PR107-WINDOWS-SETTLE-REPLAY-ALREADYSTARTED`,
`PR107-LINUX-WORKSPACE-RESIDUE-EMPTY-GITDIR` — and this test is none of them; the macOS member is
`runner::host::tests::every_role_reaches_the_containment_points_of_this_platform` failing *"the
child did not lead its own process group"*, a different test and a different assertion, whose cause
was measured and repaired by #173. Family resemblance is exactly what that row's own text forbids
as an attribution.

**Its one prior appearance is recorded under a row that disclaims it.** `48f2af7a:reviews/FINDINGS.md`
§`W1-MACOS-PROC-LATE-REAPER-SELF-SIGTERM` lists this test twice (#97 run `33674393240` att. 1,
#104 run `33741105025` att. 1) and marks both *"an assertion flake, harness alive"* — explicitly
**not** that row's self-kill mechanism, which is what that row was about and what its repair
addressed. That row is closed. So these sightings have had no home since.

## Two more sightings, 2026-11-22 and 2026-11-24

| run | job | date | branch | head |
|---|---|---|---|---|
| `45061116652` | `137327046665` | 2026-11-22T19:30:20Z | `gh-readonly-queue/master/pr-404-…` | `e215c508` |
| `45309476256` | `138161315576` | 2026-11-24T02:02:51Z | `ci/macos-checks-cross-compile-on-linux` | `7110364a` (checkout `89ed1a42`) |

Both ran on GitHub-hosted `macos-latest` runners, in `test (macos-latest, 5 of 5)`. Each is the same
test with the same message as the four recorded above, now at `src/agent/proc/tests.rs:1263:5`: the
assertion moved from line 879 as the file grew, and it is the same `assert!(settled, …)`. In each, it
is the job's only failure.

- **Run `45061116652`** (`merge_group`, #404), job `137327046665`, 2026-11-22T19:30:20Z, branch
  `gh-readonly-queue/master/pr-404-…`, head `e215c508`. Log
  `evidence/job-45061116652-137327046665.log`, ANSI-stripped SHA-256
  `7c645be14209832ac1a5f7bc02e8c9c65b098cf7fde7ccd2ae70f90d2594401f`. Line 667: `... FAILED`.
  Line 2532: the panic at `src/agent/proc/tests.rs:1263:5`, *"kill_tree returned while a member of
  the child's process group was still running and still holding its pipes: only the direct child
  was killed"*. Line 2539: `1992 passed; 1 failed; 66 ignored`. #404 changes only `findings/`.
  **Same tree's pass:** merge-queue run `45064602211` tested `2c516b64`, whose tree is `e215c508`'s
  (`c5b41056`), and passed; it merged #404.
- **Run `45309476256`** (`pull_request`, #412 at `7110364a`), job `138161315576`,
  2026-11-24T02:02:51Z, branch `ci/macos-checks-cross-compile-on-linux`, checkout `89ed1a42`
  (GitHub's merge of `7110364a` into `master` `4c9c566b`). Log
  `evidence/job-45309476256-138161315576.log`, ANSI-stripped SHA-256
  `3da9a1c111993fee7f993cad18a775bda4c7e76025a40fd22f695bb90ac3ae60`. Line 668: `... FAILED`.
  Line 2551: the same panic. Line 2558: `2011 passed; 1 failed; 66 ignored`. #412 changes no file
  under `src/agent/`. The test passed in the next run, `45316622352`, on `7163640a` (an empty commit
  on `7110364a`), which checked out `678f8f6f`, a merge into a later `master` (`ead85451`, which had
  merged a docs pull request). That is **not the same tree**.
- **Established:** the same assertion failed twice more on hosted macOS runners, on changes that do
  not reach `kill_tree`, and the test passed in the next run each time.

## One more sighting, 2026-11-24

| run | job | date | branch | head |
|---|---|---|---|---|
| `45491842626` | `138791929214` | 2026-11-24T21:30:48Z | `findings/three-ci-flakes-sighted-2026-11-22-to-24` | `fd7c7324` (checkout `631a052`) |

- **Run `45491842626`** (`pull_request`, #415 at `fd7c7324`), job `138791929214`,
  `test (macos-latest, 5 of 5)`, on a GitHub-hosted `macos-latest` runner. It was started by an edit
  of #415's body after #415 entered the merge queue (21:13:44Z). #415 merged from the queue at
  21:33:21Z, so this run gated nothing, and its red was not seen until 2026-11-25.
- **The log.** `evidence/job-45491842626-138791929214.log`, ANSI-stripped SHA-256
  `a7946e756c2f88eb98a75e522e5437b3409c27e2cdcf6c0da74671914d34f479`. Line 107:
  `HEAD is now at 631a052 Merge fd7c7324936aefb16a35cc943608b04e98c67853 into 81bb1ab2fcb49350fc39939ecd0d72971cf892ac`,
  GitHub's merge of `fd7c7324` into `master` `81bb1ab2`. Line 671:
  `test agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns ... FAILED`.
  Lines 3013-3014: the panic at `src/agent/proc/tests.rs:1263:5`, *"kill_tree returned while a
  member of the child's process group was still running and still holding its pipes: only the
  direct child was killed"*. Line 3020: `test result: FAILED. 2425 passed; 1 failed; 115 ignored`.
  Apart from the aggregate `upstroke-ci`, this was the run's only failed job, and this test was the
  job's only failure.
- **What #415 changed:** only files under `findings/`, five of them.
- **Same tree's pass.** Run `45486440086` (20:59:19Z, `pull_request`, the same head `fd7c7324`),
  job `138772988997`, checked out the same merge commit `631a052` (line 107 of
  `evidence/job-45486440086-138772988997.log`, SHA-256
  `1dd4b47b8b837d945ef965df3cab30c7742dfbe6e4b146afcf71e6e755284f12`), and the test passed
  (line 653). The merge-queue run `45488991284`, job `138781911396`, also passed it (line 653 of
  `evidence/job-45488991284-138781911396.log`, SHA-256
  `28308b01e6885327b2c96f4536642c109949498f2572216751adfe7cc8533312`).
- **Established:** the same assertion failed once more on hosted macOS, on a change confined to
  `findings/`, and passed on the same merge commit 31 minutes earlier.

## A sighting on #439, 2026-11-26

| run | job | date | branch | head |
|---|---|---|---|---|
| `45814313794` | `139890070568` | 2026-11-26T11:51:46Z | `ci/test-legs-named-by-category` | `f8d610f3` (checkout `88f6876`) |

- **Run `45814313794`** (`pull_request`, #439 at `f8d610f3`), attempt 1, job `139890070568`,
  `test (macos-latest, unit (agent-adapters, agent-proc, cli, config, model, plan, run-state, util))`,
  on a GitHub-hosted `macos-latest` runner, image `macos-26-arm64` version `20261117.0516.1`
  (log lines 17-18), 11:51:46Z to 11:57:41Z (the job's record; inside the leg's 30-minute limit,
  `.github/workflows/ci.yml:266` at `88f6876`).
- **The log.** `~/selfhost-findings-20261128b/evidence/job-45814313794-139890070568.log`,
  ANSI-stripped SHA-256 `44375bbdb10d2f6016e5ef8d56cb1f31cd98d5c43e795712d5e76cfd6ba0589f`,
  the bytes of the copy saved on 2026-11-26
  (`~/selfhost-catshards-20261125/evidence/r76-ci-45814313794/139890070568.plain.log`; `cmp`).
  Line 107:
  `HEAD is now at 88f6876 Merge f8d610f378c3ab2f0f85fa575a36f74cd33cb46b into 552c039596a4a8a4ef3d5b4f514c46d206038311`,
  GitHub's merge of `f8d610f3` into `master` `552c0395`. Line 692:
  `test agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns ... FAILED`,
  the only test line in the log that reads `... FAILED`. Lines 2098-2099: the panic at
  `src/agent/proc/tests.rs:1263:5`, *"kill_tree returned while a member of the child's process group
  was still running and still holding its pipes: only the direct child was killed"*. Line 2105:
  `test result: FAILED. 1629 passed; 1 failed; 31 ignored; 0 measured; 2602 filtered out; finished in 55.03s`.
- **From the run's attempt-1 job list**, not the log
  (`~/selfhost-findings-20261128b/evidence/job-records/run-45814313794-attempt-1-jobs.json`, SHA-256
  `995771197d67613b3d5819140c0cd8933fa33e7ca2d6dc490889af5913986519`): 41 of the run's 43 jobs
  succeeded, and the two failures were this job and the aggregate `upstroke-ci`
  (job `139896770625`).
- **What the test asserts, at `88f6876`:** `assert!(settled, …)` at `src/agent/proc/tests.rs:1263`,
  in the test at line 1192, the assertion this file records. `src/agent/` at `88f6876` is
  `552c0395`'s, and `git diff --name-only 552c0395 88f6876 -- src/agent/ src/topology/` prints
  nothing.
- **Same tree's pass.** Run `45822510547` (`pull_request`, the same branch at `1555832f`, an empty
  commit on `f8d610f3` with its tree), attempt 1, job `139918209456`, the same leg, 12:44:55Z to
  12:50:51Z, on image version `20261117.0516.1` (line 18), checked out `adf1ed8` (line 107:
  `HEAD is now at adf1ed8 Merge 1555832f9a32f2b55fb57d9a86657b9fb31b0718 into 552c039596a4a8a4ef3d5b4f514c46d206038311`),
  whose tree is `88f6876`'s (`db662546`). Line 677 logs the test `... ok`, and line 2094 reads
  `test result: ok. 1630 passed; 0 failed; 31 ignored; 0 measured; 2602 filtered out; finished in 49.07s`.
  Its log: `~/selfhost-findings-20261128b/evidence/job-45822510547-139918209456.log`, SHA-256
  `683fc902b11a689455c9edbe39ab7fcc978631f8db48636d45f8473d3553fab6`, fetched for this record.
  That run's attempt-1 job list
  (`~/selfhost-findings-20261128b/evidence/job-records/run-45822510547-attempt-1-jobs.json`, SHA-256
  `3c33a72d117550e350a6eec6913e7bbcce7551c9c9c8d26c2f263a0089084bde`) has two other failures,
  `test (windows-latest, self-checks (census, effects))` (job `139918209376`) and `upstroke-ci`
  (job `139925756965`), which its attempt 2 re-ran under ruling r80.
- **Established:** the same assertion failed once more on hosted macOS, on a change with no file
  under `src/agent/` or `src/topology/`, and the same tree passed it in run `45822510547`, on an
  empty commit.
- **Not established:** which process held the pipes' writer, or the errno of the last read
  (ruling r78 step 6).
- **Not established: the rate.**
- `CI-FLAKE-MACOS-TERMINAL-INTERRUPT-LEFT-THE-AGENT-TREE-ALIVE`
  (`c1931863:findings/P3_correctness_202611220300_a-terminal-interrupt-left-the-agent-tree-alive-on-hosted-macos.md:123-127`)
  names this test, `kill_tree_settles_the_whole_unix_group_before_it_returns`, as a different test
  from its own, with a different assertion.
- `PR292-MACOS-ZOMBIE-ONLY-GROUP-EPERM-FAILS-KILL-TREE`
  (`c1931863:findings/P3_portability_202609150527_macos-eperm-on-a-zombie-only-group-fails-the-kill.md:17`,
  `:56-58`) records a group of zombies refused a signal, `EPERM`, and says it is not this
  fingerprint, which it describes as a live grandchild still holding the pipes after `kill_tree`
  returns.

## A sighting on #447, 2026-11-28

| run | job | date | branch | head |
|---|---|---|---|---|
| `46177525469` | `141079595753` | 2026-11-28T18:45:25Z | `fix-P3/correctness_an-add-refused-at-once-took-three-seconds-on-hosted-windows` | `fc135f3a` (checkout `cd22ec7`) |

- **Run `46177525469`** (`pull_request`, #447 at `fc135f3a`), attempt 1, job `141079595753`,
  `test (macos-latest, 12 of 12)`, on a GitHub-hosted `macos-latest` runner, image
  `macos-26-arm64` version `20261123.0526.1` (log lines 17-18), 18:45:25Z to 18:54:23Z (the job's
  record; inside the leg's 30-minute limit, `.github/workflows/ci.yml:281` at `cd22ec7`).
- **The log.** `~/selfhost-findings-20261129/evidence/job-46177525469-141079595753.log`,
  ANSI-stripped SHA-256 `3fdcea9cc43fa9bd1ff21f221ccc1f11b8e0a72bb547a5e4e11890361163035d`,
  fetched for this record on 2026-11-29 and byte-identical (`cmp`) to the copy saved on 2026-11-28
  (`~/selfhost-add-refusal-20261128/evidence/ci-46177525469/job-46177525469-141079595753.log`).
  The log as fetched, before its ANSI escape sequences were removed, is byte-identical to that
  copy's raw form and to the job's member, `39_test (macos-latest, 12 of 12).txt`, of a run log
  archive saved at 18:55:44Z (`~/.cache/gh/run-log-46177525469-1795891502.zip`). Line 107:
  `HEAD is now at cd22ec7 Merge fc135f3aef5e2f4a9e048f798a6b29b38e028f01 into d431d220f04a8fafd277b9bc55f4c113822167be`,
  GitHub's merge of `fc135f3a` into `master` `d431d220`. Line 669:
  `test agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns ... FAILED`,
  the only test line in the log that reads `... FAILED`. Lines 2974-2975: the panic at
  `src/agent/proc/tests.rs:1263:5`, *"kill_tree returned while a member of the child's process group
  was still running and still holding its pipes: only the direct child was killed"*. Line 2981:
  `test result: FAILED. 2427 passed; 1 failed; 107 ignored; 0 measured; 1734 filtered out; finished in 311.68s`.
- **From the run's attempt-1 job list**, not the log
  (`~/selfhost-findings-20261129/evidence/job-records/run-46177525469-attempt-1-jobs.json`, SHA-256
  `13e5cecc2066e8c8587360a394a13338cca66dc85f676e359a7f362e3435cccd`): 44 of the run's 46 jobs
  succeeded, and the two failures were this job and the aggregate `upstroke-ci`
  (job `141082064001`).
- **What the test asserts, at `cd22ec7`:** `assert!(settled, …)` at `src/agent/proc/tests.rs:1263`,
  in the test at line 1192, the assertion this file records. `src/agent/` at `cd22ec7` is
  `d431d220`'s, and `git diff --name-only d431d220 cd22ec7` lists four paths, none under
  `src/agent/`: `src/workspace_manager/tests.rs` and three finding files.

**The same tree's passes**, each the same leg, each log with the test `... ok`:

- Attempt 2 of the same run, a re-run of its failed jobs started at 19:00:05Z (the run's record),
  job `141083567783`, 19:00:10Z to 19:08:10Z, on image version `20261123.0526.1` (line 18), checked
  out `cd22ec7` (line 107); line 657 the test `... ok`; line 2968
  `test result: ok. 2428 passed; 0 failed; 107 ignored; 0 measured; 1734 filtered out; finished in 294.64s`.
  Attempt 2's job list
  (`~/selfhost-findings-20261129/evidence/job-records/run-46177525469-attempt-2-jobs.json`, SHA-256
  `ef8a2c98cecbdea03a098f61aa95b34ac6dbcb599116ae2ae7508ac6f3525928`) gives every job a new id; 44
  of its 46 jobs carry attempt 1's start and end times exactly, and the two that do not are this
  leg and the aggregate (job `141085824873`). Its log:
  `~/selfhost-findings-20261129/evidence/job-46177525469-141083567783.log`, SHA-256
  `4824cc3fde8a49e5dfc9ee1f80414aaee4a19d5dbc87f389cb15515105901c47`, byte-identical (`cmp`) to the
  copy saved on 2026-11-28 beside the red's; as fetched, it is byte-identical to the member
  `12_test (macos-latest, 12 of 12).txt` of a run log archive saved at 19:15:03Z
  (`~/.cache/gh/run-log-46177525469-1795892405.zip`).
- Run `46182469673` (`pull_request`, #447 at `fc135f3a`), job `141094891320`, 19:41:23Z to
  19:52:04Z, on image version `20261117.0516.1` (line 18), checked out `cd22ec7` (line 107);
  line 658 the test `... ok`; line 2970
  `test result: ok. 2428 passed; 0 failed; 107 ignored; 0 measured; 1734 filtered out; finished in 331.58s`.
- The merge-queue run `46184028819` (#447's entry), job `141099811383`, 19:59:57Z to 20:09:12Z, on
  image version `20261123.0526.1` (line 18), checked out `9c983a86` (line 111), GitHub's merge of
  `fc135f3a` into `d431d220`, whose tree, `d6654919`, is `cd22ec7`'s; line 659 the test `... ok`;
  line 2970
  `test result: ok. 2428 passed; 0 failed; 107 ignored; 0 measured; 1734 filtered out; finished in 302.88s`.
- `master`'s push run `46184888869` of `9c983a86`, job `141102468695`, 20:09:29Z to 20:17:42Z, on
  image version `20261123.0526.1` (line 18), checked out `9c983a86` (line 111); line 658 the test
  `... ok`; line 2969
  `test result: ok. 2428 passed; 0 failed; 107 ignored; 0 measured; 1734 filtered out; finished in 257.48s`.

The last three logs, as GitHub's API serves them with ANSI escape sequences removed, each fetched
for this record on 2026-11-29, with no earlier copy found on the operator's machine
(`~/selfhost-findings-20261129/evidence/earlier-copies/search.txt`):
`~/selfhost-findings-20261129/evidence/job-46182469673-141094891320.log`, SHA-256
`eed0bad36b582093cb5024c1f41862af7792f89cd8cc973da57348a5c058a56d`;
`~/selfhost-findings-20261129/evidence/job-46184028819-141099811383.log`, SHA-256
`07d1ec8b2c936abc975c6fb4e7968439c87c98a33958bd336c12822d2a99acd8`; and
`~/selfhost-findings-20261129/evidence/job-46184888869-141102468695.log`, SHA-256
`6e83cbfb7ecd41cb1beb64a0ee10353c02e6321ee78656c43f474d63f8c6593b`.

- **Established:** the same assertion failed once more on hosted macOS, on a change with no file
  under `src/agent/`, and the same tree passed it in each of the four runs above, all after it.
- **Not established:** which process held the pipes' writer, or the errno of the last read.
- **Not established: the rate.**

## A failure report withdrawn on #453, 2026-11-30

Pull request 453 changed this test's failure report and closed unmerged at `fb0fa470` on 2026-11-30
(ruling r144, steps 7 and 9), so on master the test's failure message is unchanged. The branch
`fix-P2/correctness_the-macos-kill-tree-settle-fingerprint` keeps `3b586103` and `fb0fa470`. That
branch's copy of this file (blob `6dce5f95`) recorded the report withdrawn after the first review in
this paragraph:

> Withdrawn after the first review. At `3b586103` the report also listed the pipe's holders: where
> the read end's descriptor read as a link under the proc filesystem, every process's descriptors
> with that target and their flags; elsewhere, the read end's `lsof` row and every `lsof` row
> holding one of its `0x` handles. The first review pair of the pull request found five findings in
> that listing, and ruling r144 withdrew it rather than repair it.
> `PR453-LSOF-MATCHES-NONHANDLE-FIELDS`: the handles were taken from every field of the read end's
> row, so a user name holding `0x` made an unrelated process a holder.
> `PR453-FDINFO-FLAGS-FROM-REUSED-DESCRIPTOR`: a descriptor's flags were read apart from its target,
> so a descriptor reused between the two reads printed another file's flags.
> `PR453-PROC-SCAN-ERROR-LOOKS-EMPTY`: a scan that failed printed as no holders.
> `PR453-LSOF-READ-END-ROW-DROPPED-ON-LAYOUT`: the read end's own row was dropped when its PID was
> not the second column. `PR453-PROC-PATH-BUILT-AS-STRING`: the descriptor's path was built as a
> formatted string. A change that lists holders must take the handle from the one field that carries
> it, print the read end's row unparsed, print a failed scan as failed, read a descriptor's target
> and flags without a gap, and run on macOS before it is relied on.

## A sighting on #457, 2026-12-01

| run | job | date | branch | head |
|---|---|---|---|---|
| `46532055504` att. 2 | `142285691720` | 2026-12-01T00:09:31Z | `docs/correct-two-topology-notes-on-plan-amendments` | `9995462` (checkout `5cbfe68`) |

- **Run `46532055504`** (`pull_request`, #457 at `9995462283e6daefd6b387a634409297374fb8e2`),
  attempt 2 (a re-run of attempt 1's failed jobs under ruling r160), job `142285691720`,
  `test (macos-latest, 12 of 12)`, on a GitHub-hosted `macos-latest` runner, image `macos-26-arm64`
  version `20261123.0526.1` (log lines 17-18), 00:09:31Z to 00:18:37Z (the job's record; inside the
  leg's 30-minute limit, `.github/workflows/ci.yml:281` at `b6605ce7`).
- **The log.**
  `~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/attempt-2/job-142285691720.stripped.log`,
  from `actions/jobs/142285691720/logs` with ANSI escape sequences and the leading timestamps
  removed, SHA-256 `52bc269f37aee4ef8aa5dd31e55884ea87ddd1c34807bf90465e80e49a821527`; the response
  as served is beside it as `job-142285691720.raw.log`, SHA-256
  `2b59e68c42389d5efe45f1d7a8b4e058b1b1d6d958a004f57bac9885c35064e0`. With only its ANSI escape
  sequences removed and its timestamps kept, as `findings/PROCESS.md` section 10 hashes a job log,
  it is `~/selfhost-findings-20261201/evidence/ansi-only/job-142285691720.ansi-removed.log`, SHA-256
  `43df7feb8d285e5db9a6281b6a9d48fee8914c0f74f8ce22728e030ba0a9ad9e`, with the same line numbers.
  Line 107:
  `HEAD is now at 5cbfe68 Merge 9995462283e6daefd6b387a634409297374fb8e2 into b6605ce76f9a5c174ee5de1bc68723d884a57eae`,
  GitHub's merge of the head into `master` `b6605ce7`. Line 675:
  `test agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns ... FAILED`,
  the only test line in the log that reads `... FAILED`. Lines 2987-2988: the panic at
  `src/agent/proc/tests.rs:1263:5`, *"kill_tree returned while a member of the child's process group
  was still running and still holding its pipes: only the direct child was killed"*. Line 2994:
  `test result: FAILED. 2441 passed; 1 failed; 107 ignored; 0 measured; 1740 filtered out; finished in 319.72s`.
- **From the run's attempt-2 job list**, not the log
  (`~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/attempt-2/jobs-attempt-2.json`, SHA-256
  `545edea846c1699e89e693d5a3623a11398d04122c92087bb8d0359c8a6cad35`): every job has a new id; 44 of
  its 46 jobs carry attempt 1's start and end times exactly and succeeded, and the two that do not
  are this leg and the aggregate `upstroke-ci` (job `142290230168`). The aggregate's log reads
  `TEST_MACOS_RESULT: failure` at line 51, and each of the other six gates at lines 46-52 reads
  `success` (`job-142290230168.stripped.log`, beside the job list).
- **What the test asserts, at `b6605ce7`:** `assert!(settled, …)` at `src/agent/proc/tests.rs:1263`,
  in the test at line 1192, the assertion this file records.
  `git diff --name-only b6605ce7...99954622` lists two paths, none under `src/`:
  `docs/internals/topology/census.md` and `docs/internals/topology/registry.md`.

**The same tree's passes**, each the same leg and the same checkout, `5cbfe684` (each log's lines
107 and 110), each log with the test `... ok`:

- Attempt 1 of the same run, job `142248489870`, 2026-11-30 22:57:36Z to 23:08:16Z; line 657 the
  test `... ok`. That job failed on another test, recorded as
  `CI-FLAKE-MACOS-TERMINAL-QUIT-LEFT-THE-AGENT-TREE-ALIVE`. Log:
  `~/selfhost-lane-c-docs-20261130/evidence/ci-red-46532055504/job-142248489870.stripped.log`,
  SHA-256 `c538f6ed2ecfce6482a5a99bc255c773a643c97cdec7493bc2fbe40453978bc4`; with only its ANSI
  escape sequences removed,
  `~/selfhost-findings-20261201/evidence/ansi-only/job-142248489870.ansi-removed.log`, SHA-256
  `296d6e68d39ee3d8d1bed0a7690a4ad49569a6b7810d3e35d1cea82f14fb8db7`.
- Attempt 3, a re-run of attempt 2's failed jobs under ruling r160 continuation 2, job
  `142296066374`, 00:30:45Z to 00:41:03Z, on image version `20261123.0526.1` (line 18); line 658 the
  test `... ok`; line 2984
  `test result: ok. 2442 passed; 0 failed; 107 ignored; 0 measured; 1740 filtered out; finished in 335.11s`.
  Log:
  `~/selfhost-lane-c-docs-20261130/evidence/r160-rerun/attempt-3/job-142296066374.stripped.log`,
  SHA-256 `a8e0b9938538ee254c6a0746bd96d24acb6f40600c5c5ad155a354b4a35ccba7`; with only its ANSI
  escape sequences removed,
  `~/selfhost-findings-20261201/evidence/ansi-only/job-142296066374.ansi-removed.log`, SHA-256
  `cbd4336611a2c1bc8d5b2956b37d4cf52c4b97b0f7cbc577697617bdd56955ab`.

- **Established:** the same assertion failed once more on hosted macOS, on a change with no file
  under `src/`, and the same checkout passed it in the run's attempt 1, before, and in its attempt
  3, after.
- **Not established:** which process held the pipes' writer, or the errno of the last read.
- **Not established: the rate.**

## Sixteen earlier sightings, 2026-09-01 to 2026-11-14

Sixteen more reds of this assertion, none of whose run ids appears under `findings/` on `master`
`d62550f1`, recorded here by ruling r138 (point 10). The census in
`~/selfhost-design-20261129/settlement-flake.md` found them among every run of workflow CI created
from 2026-09-01 to 2026-11-29 (its line 124); "row" below is the row of its table. Every one ran on
a GitHub-hosted `macos-latest` runner. Line numbers are lines of the job log with only its ANSI
escape sequences removed and its timestamps kept, as `findings/PROCESS.md` section 10 hashes a job
log, and the SHA-256 is of that copy; the start is the job record's.

| row | run | att. | job | start (UTC) | event, pull request (line) | checked out (line) | leg | image `macos-26-arm64`, version (lines) | `FAILED` line | panic line | result line | log, in `~/selfhost-findings6-20261204/evidence/logs-e/saved/` | SHA-256 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | `33510636583` | 1 | `99865195475` | 2026-09-01T12:58:28Z | `pull_request`, #85 (105) | `7168b4ca` (109), merge of `d3b1d169` into `a3bcfe52` (106) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 519 | 2229 | 2237: 1793 passed, 1 failed, 33 ignored | `job-33510636583-99865195475.ansi-removed.log` | `efe36ba1e55e29daf86a74b82689692f2648c64a5e0871b6cb95939116824f42` |
| 2 | `33569155979` | 1 | `100059077662` | 2026-09-01T23:02:31Z | `push`, `master` (105) | `cfec136a` (110) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 522 | 2230 | 2238: 1793 passed, 1 failed, 33 ignored | `job-33569155979-100059077662.ansi-removed.log` | `bafd3cb6bf9df80ba35aac68a8590bf8ebe746e2964cd7c09637165718c372b7` |
| 4 | `33731076939` | 1 | `100570907390` | 2026-09-03T08:01:01Z | `pull_request`, #106 (105) | `a5049d71` (109), merge of `9dddc938` into `1cbdccd4` (106) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 523 | 2235 | 2243: 1798 passed, 1 failed, 33 ignored | `job-33731076939-100570907390.ansi-removed.log` | `0143fe12e98672249bbb247539c89c34bc3e26ec0a87b109e54b6a40bc15a57f` |
| 6 | `33902532131` | 1 | `101119983101` | 2026-09-04T17:49:35Z | `pull_request`, #137 (105) | `ec53b46a` (109), merge of `18b4ce82` into `5f661fa7` (106) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 524 | 2350 | 2358: 1913 passed, 1 failed, 34 ignored | `job-33902532131-101119983101.ansi-removed.log` | `ccea38c5485fcd29b5ef5bfe83a288d76cfc08855f189183b3f1660ff318a1fd` |
| 7 | `33914313266` | 1 | `101157823536` | 2026-09-04T20:03:39Z | `pull_request`, #137 (105) | `dc45dea7` (109), merge of `c60d8b08` into `74537beb` (106) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 528 | 2357 | 2365: 1915 passed, 1 failed, 37 ignored | `job-33914313266-101157823536.ansi-removed.log` | `d43bfeafa0ce879075963f412d7ea55e342b688d011aae14daca4c0ec9a75e61` |
| 8 | `33939569404` | 1 | `101234292398` | 2026-09-05T02:45:03Z | `pull_request`, #150 (105) | `61b904c4` (109), merge of `db159145` into `323beb0b` (106) | `test (macos-latest)` | `20260831.0337.3` (16-17) | 521 | 2372 | 2380: 1932 passed, 1 failed, 37 ignored | `job-33939569404-101234292398.ansi-removed.log` | `e753a6322f651e38981b3cf73df304d833b5a062223ce76413f5c5896557dc9d` |
| 9 | `33974806342` | 1 | `101329515270` | 2026-09-05T15:26:30Z | `push`, `master` (105) | `9d841864` (110) | `test (macos-latest)` | `20260728.0273.1` (16-17) | 522 | 2408 | 2416: 1967 passed, 1 failed, 37 ignored | `job-33974806342-101329515270.ansi-removed.log` | `a4c050d8651f6beb9e833fb9f17bc5fce7329cb759275e1a851cb7682730aa96` |
| 14 | `34875053084` | 1 | `104080064906` | 2026-09-14T17:29:29Z | `push`, `master` (106) | `caf6bed0` (111) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 593 | 3063 | 3070: 2564 passed, 1 failed, 56 ignored | `job-34875053084-104080064906.ansi-removed.log` | `60ad13bb9e8a6ba6a269414ee5e02d5f072484b3be326d58cb6c43b6b268c3e1` |
| 15 | `34914222304` | 1 | `104208215471` | 2026-09-15T00:41:40Z | `push`, `master` (106) | `aff2b024` (111) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 588 | 3063 | 3070: 2565 passed, 1 failed, 56 ignored | `job-34914222304-104208215471.ansi-removed.log` | `f968a338becff741d85ef1940356c23ad6db9182cd7048aca262fc913328592f` |
| 16 | `35797213804` | 1 | `106979180387` | 2026-09-22T23:24:03Z | `pull_request`, #318 (106) | `e59bc56c` (110), merge of `e851b676` into `de6d6434` (107) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 596 | 3220 | 3227: 2707 passed, 1 failed, 69 ignored | `job-35797213804-106979180387.ansi-removed.log` | `cd71b522040dfe043a31c18b2a420cb7497b860ddbc7f3a4976cbb7a67b5adf0` |
| 17 | `35801622165` | 1 | `106993027245` | 2026-09-23T00:20:35Z | `pull_request`, #317 (106) | `6777948f` (110), merge of `be469b48` into `de6d6434` (107) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 596 | 3217 | 3224: 2705 passed, 1 failed, 69 ignored | `job-35801622165-106993027245.ansi-removed.log` | `d6108c56d4c9522b6dc9e6913aaa5221ac802ceaff88cd63414a27d82cf5208e` |
| 18 | `37834058719` | 1 | `113506480005` | 2026-10-08T19:43:29Z | `merge_group`, #329 (105) | `a6b0cc25` (125), on the queue branch named for #329 and `5c222ff2` (105) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 636 | 3739 | 3746: 3087 passed, 1 failed, 102 ignored | `job-37834058719-113506480005.ansi-removed.log` | `f137d26373996da6f5a519b7f797cd67b2afbd01dc79c25010ab76e90eaa27b6` |
| 19 | `38048725191` | 1 | `114203378249` | 2026-10-10T11:31:52Z | `merge_group`, #335 (105) | `25fe1731` (110), on the queue branch named for #335 and `c0ed07a5` (105) | `test (macos-latest)` | `20260907.0351.1` (16-17) | 623 | 3729 | 3736: 3093 passed, 1 failed, 102 ignored | `job-38048725191-114203378249.ansi-removed.log` | `10a6c29550970a3fde9c37cd80bcbed30c6af3a65aa1706c8139415d29d39006` |
| 20 | `40959432813` | 1 | `123748009395` | 2026-10-29T21:38:05Z | `push`, `master` (106) | `d1fc3ce6` (111) | `test (macos-latest)` | `20261013.0424.1` (17-18) | 622 | 4115 | 4122: 3438 passed, 1 failed, 140 ignored | `job-40959432813-123748009395.ansi-removed.log` | `03097317a4d34d34d4fafded4b0e379e68d0470dacad557cbab635883a961422` |
| 21 | `41111389893` | 1 | `124254231919` | 2026-10-30T19:01:25Z | `pull_request`, #349 (106) | `e39e1d03` (110), merge of `d066cb3e` into `adf4f91d` (107) | `test (macos-latest)` | `20261013.0424.1` (17-18) | 623 | 4121 | 4128: 3440 passed, 1 failed, 140 ignored | `job-41111389893-124254231919.ansi-removed.log` | `8ddec85f8268dcb72fa2dd33e8dc90f13bd918ef03c76588dceca7cff4d6f57e` |
| 22 | `43585266054` | 1 | `132418282483` | 2026-11-14T10:26:13Z | `pull_request`, #366 (106) | `317487f0` (110), merge of `55883c5a` into `5d5dbe79` (107) | `test (macos-latest)` | `20261102.0473.1` (17-18) | 634 | 4698 | 4705: 3668 passed, 1 failed, 170 ignored | `job-43585266054-132418282483.ansi-removed.log` | `6fc7194b647c72544541a89ca869b9e69822ba790bd43d5fc92014b3608c9db1` |

- **Each is this file's red.** In each log the line given reads
  `test agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns ... FAILED`,
  and it is the log's only test line that reads `... FAILED`. The line after each panic line is the
  message, the same in all sixteen: *"kill_tree returned while a member of the child's process
  group was still running and still holding its pipes: only the direct child was killed"*, this
  file's test and message (its lines 16-18).
- **Where it panics:** one assertion, `assert!(settled, …)` with that message, at five positions as
  the files grew. `src/agent/proc.rs:6056:9` (rows 1, 2 and 4), read at `cfec136a`, `a3bcfe52` and
  `1cbdccd4`; `src/agent/proc/tests.rs:682:5` (rows 6 to 9), read at `5f661fa7`, `74537beb`,
  `323beb0b` and `9d841864`; line 879, column 5 (rows 14 and 15), read at `caf6bed0` and
  `aff2b024`; line 1249, column 5 (rows 16 and 17), read at `de6d6434`; line 1263, column 5 (rows
  18 to 22), read at `5c222ff2`, `c0ed07a5`, `d1fc3ce6`, `adf4f91d` and `5d5dbe79`. Those are the
  commits the push runs checked out, the commits the pull requests' merges were made into (each
  merge line) and the commits the two queue branches are named for; the merge and queue commits
  that ran are not in this clone. On master `d62550f1` the assertion is at
  `src/agent/proc/tests.rs:1263`, in the test at line 1192, the assertion this file records.
- **Logs.** The note's census saved each log as the API served it on 2026-11-29
  (`~/selfhost-design-20261129/settlement-flake.md:198`), raw and with ANSI escape sequences
  removed, under `~/selfhost-design-20261129/settlement-flake-data/`. Both copies of each are in
  `~/selfhost-findings6-20261204/evidence/logs-e/saved/`, and they hash as that data's `SHA256SUMS`
  lists them. Fetched again on 2026-12-04, between 20:44:57Z and 20:45:11Z, the nine logs of
  rows 14 to 22 are byte-identical to the saved raw copies (`cmp`); GitHub no longer serves the
  seven logs of rows 1 to 9 and answers HTTP 410 for each
  (`~/selfhost-findings6-20261204/evidence/logs-e/refetch.txt`).
- **Job lists.** Each run's attempt-1 job list, as the census saved it
  (`~/selfhost-design-20261129/settlement-flake-data/census/jobs/`), is copied to
  `~/selfhost-findings6-20261204/evidence/logs-e/joblists/`, one file per run. Each lists the row's
  job as `test (macos-latest)`, attempt 1, conclusion `failure`, starting at the time given above.
- **Attempts.** Fourteen of the runs have one attempt. Two have a second, by their run records as
  fetched on 2026-12-04 (`~/selfhost-findings6-20261204/evidence/logs-e/runs/`): run `33510636583`
  (row 1) re-ran the leg as job `99873188297`, 2026-09-01 13:23:12Z to 13:29:25Z, and run
  `33939569404` (row 8) as job `101259588973`, 2026-09-05 06:08:41Z to 06:12:54Z, and both jobs
  succeeded. GitHub no longer serves those two logs (HTTP 410), so what they checked out was not
  read. No other run of the same checkout was looked for. Read on 2026-12-07
  (`~/selfhost-findings7-20261207/evidence/g-reads`): at `7168b4ca` and `61b904c4`, the commits rows
  1 and 8 checked out, fetched from GitHub by their full SHA that day, the job runs the checkout
  action at `11d5960a` with no `ref` (`.github/workflows/ci.yml:38` and `:40` respectively), so the
  action takes the triggering event's ref and SHA, and GitHub's re-run documentation, as it reads on
  2026-12-07 and not as it read in September, says a re-run keeps the original event's `GITHUB_SHA`
  and `GITHUB_REF`; from those two rules, and not from a log, each re-run checked out its row's own
  commit, so in these two runs each of those commits failed the leg once and passed it once.
- **What the logs do not show:** the last read's errno; which process held the pipes' write end at
  the deadline; whether any member of the group was alive then; the shell's own version (the note's
  list, `~/selfhost-design-20261129/settlement-flake.md:213`).

**Two readings**, as the note gives them (`~/selfhost-design-20261129/settlement-flake.md:15-16`),
from its reading of XNU and of Rust's standard library, which was not repeated here:

- *Inferred, not established:* in the product, a group kill on macOS signals a copy of the group's
  member list and skips a child still being created, so a `sleep 60` the fixture forks just after
  readiness may never be signalled and keep the pipes.
- *Inferred, not established:* in the test, Rust's standard library on macOS makes the pipe with
  `pipe()` and sets `FD_CLOEXEC` only afterwards, so a sibling test's spawn inside that window may
  inherit the write end and hold it from outside the group.

These readings are not exhaustive.

**The rate**, in `findings/PROCESS.md` section 10 item 8's form, as the note counts it (its lines
124 and 137-140), with the selection rule read from its script
`~/selfhost-design-20261129/settlement-flake-scripts/census_rate.py`. Population: of the runs of
workflow CI created from 2026-09-01T00:00Z to 2026-11-29T12:50Z, the last attempt of each run that
concluded `success`, counted from its run record without its job list (2,243 attempts), and every
other attempt whose job list holds at least one `test (macos…` job and in which every such job
concluded success or failure, whatever the workflow's own conclusion: 2,737 attempts. 44 of them
are last attempts of runs whose workflow concluded `cancelled`, among them run `33506647541`,
attempt 1. Failing attempts: attempt 1 of each of
these 27 runs: `33510636583`, `33569155979`, `33674393240`, `33731076939`, `33741105025`,
`33902532131`, `33914313266`, `33939569404`, `33974806342`, `34029807779`, `34080563562`,
`34609680659`, `34738739536`, `34875053084`, `34914222304`, `35797213804`, `35801622165`,
`37834058719`, `38048725191`, `40959432813`, `41111389893`, `43585266054`, `45061116652`,
`45309476256`, `45491842626`, `45814313794`, `46177525469`
(`~/selfhost-findings6-20261204/evidence/logs-e/census-rate.json`, copied from the note's data and
hashing as its `SHA256SUMS` lists it). Total: 27 of 2,737.

## What the change that takes this up should do

Read the settle predicate at `src/agent/proc/tests.rs:879` against what `kill_tree` actually
guarantees on Darwin: whether the test's witness (a member still holding its pipes) can be observed
after a `kill_tree` that did everything correctly, or whether `kill_tree` genuinely returns before
the group is reaped. Decide which, then either bound the witness or fix the settlement — and do not
close this row by repairing a different member of the kill/settle family.
