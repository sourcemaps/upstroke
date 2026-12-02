---
id: CI-FLAKE-WINDOWS-RUN-LOCK-PROBE-TIME-BOUND
severity: P3
disposition: deferred
category: liveness
pr: 463
reviewed_sha: 830403f5f7cbc74992e02ee4afac8754d87a8171
location: src/rundir/tests.rs:857
provenance: undetermined
first_bad:
guard: a recurrence on any hosted leg, or the change that makes the assertion print each probe's own time when it fails
---

# A run-lock probe test ran past its 100 ms bound on one hosted Windows leg

Recorded under ruling r171 step 3. Log line numbers are those of the stripped logs named below.

## Failure sequence

1. The test acquires a run lock on a fresh run directory and holds it (`src/rundir/tests.rs:850`).
2. It calls `is_running` on that run twenty times, each answering true (`:853-855`).
3. The twenty calls together took 109.7745 ms.
4. The bound `waited < Duration::from_millis(100)` does not hold, and the test panics at
   `src\rundir\tests.rs:857:5`: "twenty probes of a live run took 109.7745ms — something is waiting
   again".
5. The shard's suite step fails on this one test, and `upstroke-ci` fails as its dependent.

## What the test asserts

At `830403f5`, `rundir::tests::the_lock_answers_at_once_rather_than_waiting_to_be_sure`
(`src/rundir/tests.rs:837`): each of twenty `is_running` calls on a run whose lock the test holds
returns true (`src/rundir/tests.rs:854`), and the twenty calls take less than 100 ms in all
(`src/rundir/tests.rs:857-860`). The panic names `:857`, the first line of the multi-line `assert!`.

## The sighting

- Run 46611425348 (CI, `push` to `master`), attempt 1, job 142517366131
  `test (windows-latest, 22 of 22)`, windows-latest, 2026-12-01 08:55:26Z to 09:01:56Z; the push of
  #463's merge.
- Commit checked out: `830403f5f7cbc74992e02ee4afac8754d87a8171`, a push run's own commit (log lines
  84 and 96).
- Job log: `~/selfhost-kit/evidence-unfiled/r171-master-red-46611425348/job-142517366131.plain.log`,
  the API log (`actions/jobs/142517366131/logs`) with ANSI escape sequences removed, SHA-256
  `546540f6957cdcade0f5ef25bccc9f7f00cd1d244be752006599dc3be7539cea` (the raw API log beside it:
  `4524c700b2a1f506c1ae6d5c5c7d0dcddd62c34e338209971e46584ba3e0d35d`).
- Facts, by line: the test line `... FAILED <0.153s>` (1650); the panic at
  `src\rundir\tests.rs:857:5` (2393) and its message (2394); the failures list naming this test
  alone (2397-2398);
  `test result: FAILED. 1954 passed; 1 failed; 49 ignored; 0 measured; 1956 filtered out; finished in 188.72s`
  (2400); `Process completed with exit code 1` (2402). The job's step 5, "Test, and witness that the
  suite ran", is its only failed step; steps 6 and 7 (the captures) were skipped
  (`job-142517366131.json`).

## The same tree's passes

- The same commit's queue entry: merge-group run 46609570373
  (`gh-readonly-queue/master/pr-463-0b414313…`), job 142511008333 `test (windows-latest, 22 of 22)`,
  checked out `830403f5f7cbc74992e02ee4afac8754d87a8171` (log line 96), the same tree (`c7a6e988…`).
  The test line reads `... ok <0.062s>` (1650);
  `test result: ok. 1955 passed; 0 failed; 49 ignored; 0 measured; 1956 filtered out; finished in 226.24s`
  (2389); `shard 22 of 22 reported 1976 passing tests; its floor is 861` (2391). Log:
  `~/selfhost-kit/evidence-unfiled/r171-master-red-46611425348/job-142511008333.plain.log`, SHA-256
  `9eb0b6b311e6423eeb938212b7a5eb8da679d7a71434081d5d3e9073e0001c8d`.
- The same run's attempt 2 (ruling r171 step 1's one re-run of job 142517366131): job 142532039181
  `test (windows-latest, 22 of 22)`, windows-latest, 2026-12-01 09:21:48Z to 09:29:43Z, checked out
  `830403f5f7cbc74992e02ee4afac8754d87a8171` (log lines 84 and 96). The test line reads
  `... ok <0.017s>` (1650);
  `test result: ok. 1955 passed; 0 failed; 49 ignored; 0 measured; 1956 filtered out; finished in 221.19s`
  (2389); `shard 22 of 22 reported 1976 passing tests; its floor is 861` (2391). Log:
  `~/selfhost-kit/evidence-unfiled/r171-master-red-46611425348/attempt-2/142532039181.plain.log`,
  SHA-256 `3fd08ecfe403635ae98bb350a751864def33bdf6bc334c26b8f905ffdfe3134e`; the proof record
  beside it is `r171-attempt-2.json`.

## What is established, and what is not

- Established: on one hosted Windows leg the twenty probes took 109.7745 ms against a 100 ms bound.
- Established: the same commit passed the same test on the same shard in its queue entry and again
  in the failed run's attempt 2. The test's result line, line 1650 of each log, reads 08:50:59.93Z
  in the queue entry, 09:01:52.73Z in the red and 09:29:12.13Z in attempt 2: 10 min 53 s before the
  red's and 27 min 19 s after it. libtest prints a test's line when the test ends.
- Established: #463's diff (`0b414313..830403f5`) changes three `.md` files and no code.
- Not established: whether one probe or all twenty took the extra time.
- Not established: why the leg's probes were slower than the bound.

## What the log does not show

- Each probe's own time; the assertion prints only the total.
- What else the runner was doing while the test ran.

## Readings

- The hosted runner was loaded while the shard's other tests ran, so twenty fast probes together
  crossed 100 ms. *Inferred, not established.*
- One probe waited on the file system for most of the 109.8 ms. *Inferred, not established.*

These readings are not exhaustive.

## The rate

Not established: the rate.

## Another finding

`CI-FLAKE-WINDOWS-INTERLEAVING-TIME-BOUNDS`
(`findings/P3_liveness_202611211601_two-interleaving-tests-ran-past-their-time-bounds-on-hosted-windows.md:14`)
records two other tests that ran past their time bounds on one hosted Windows leg.

## What the change that takes this up should do

Keep the assertion, with no retry, skip or weaker bound. Make each probe's own time observable when
the assertion fails.
