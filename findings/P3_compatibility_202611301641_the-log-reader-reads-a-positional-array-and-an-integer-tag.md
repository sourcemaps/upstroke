---
id: PR454-POSITIONAL-AMENDMENT
severity: P3
disposition: deferred
category: compatibility
pr: 454
reviewed_sha: 36524912ee0c8a78d0a9e27fd248c50d1401b5cc
location: src/topology/fold/parse.rs:17
provenance: pre_existing
first_bad:
guard: one check in parse_log that refuses any committed line the writer would not write, with a table test over the canonical corpus, before the first release that writes schema-4 logs
---

# The topology log reader reads a record whose payload is a positional array and whose kind is an integer

## Failure sequence

1. `TopologyFold::parse_log` decodes each committed line of a run's topology log with one
   `serde_json::from_str::<TopologyEvent>` call (`src/topology/fold/parse.rs:17`).
2. The test's canonical line for a `defer_wait_elapsed` record is
   `{"data":{"round":3,"waited_ms":7},"event":"defer_wait_elapsed","ts":"2026-09-06T00:00:00Z"}`.
3. The same record with its payload written as the array `[7,3]` and its kind as the integer `8`
   is `{"data":[7,3],"event":8,"ts":"2026-09-06T00:00:00Z"}`.
4. `parse_log` reads that second line as the canonical record:
   `Ok([TopologyEvent { ts: "2026-09-06T00:00:00Z", body: DeferWaitElapsed { data: DeferWaitElapsed4 { waited_ms: 7, round: 3 } } }])`.

## The reproduction

Run by #454's round-one triage on 2026-11-30 at 15:57:28Z, in a scratch worktree at `36524912` with
one test module appended to `src/topology/fold/parse.rs` and nothing committed
(`~/selfhost-amend-fold-20261129/evidence/round1-triage.md:14-21`; the module is
`~/selfhost-amend-fold-20261129/evidence/round1-witnesses/scratch-master.diff`, SHA-256
`ea121b637211e843c0906ab891af90b82091dc5b36a42ed0fc6edb1bfaa9b6e8`). Its log is
`~/selfhost-amend-fold-20261129/evidence/round1-witnesses/triage-r1-lib-master-20261130T155728Z.log`,
SHA-256 `92242d76bef1951e2ee0754712c312dfd65db7949be77a0ef756cc564a1a5d8a`:

- Line 5: the canonical line, printed by
  `triage_r1_an_existing_kind_reads_from_a_positional_array_and_an_integer_tag`.
- Line 6: the line with the array and the integer.
- Line 7: what `parse_log` returned for it.
- Line 8: `ok`. The test asserts that the result equals the canonical record.
- Line 12: `test result: ok. 2 passed; 0 failed`.

Nothing under `src/topology/` changed between `36524912` and `f1edf5c2` (`git diff`, empty). One kind
was run; the call at `parse.rs:17` decodes every kind (read, not run).

## Where it was raised

Both of #454's round-one passes raised it as a P1 against the `plan_amended` record that pull request
adds, which reads the same way. Ruling r147 found the reader's leniency to be `master`'s own and filed
it here at P3 `compatibility` (`~/selfhost-rulings-20261113/r147-pr454-round1/decision.md:15`, `:27`,
`:138`).

## What the change that takes this up should do

Refuse, in `parse_log`, any committed line the writer would not write, with a table test over the
canonical corpus, before the first release that writes schema-4 logs. Every line the writer writes
stays readable. The events note says that an empty `mounts` list is not written and that an
explicit `"mounts": []` "reads as empty too" (`docs/internals/topology/events.md:357-360`,
`:371-372`). The check as worded would therefore refuse a `run_started` or `run_resumed` line that
carries one (`src/topology/events.rs:459`, `:520`), and the test
`an_empty_mount_list_is_omitted_and_an_absent_one_reads_as_empty` at
`src/topology/events/tests.rs:856-863` decodes one as a `RunnerPolicy`, not through `parse_log`.
The change keeps that reading or changes that note on purpose.
