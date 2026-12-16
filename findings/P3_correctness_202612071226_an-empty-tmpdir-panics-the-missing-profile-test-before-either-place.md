---
id: PR482-EMPTY-TMPDIR-FALLBACK
severity: P3
disposition: deferred
category: correctness
pr: 482
reviewed_sha: b7a287b54c2a4a40d01229c4d5aa242d51f3cac0
location: src/tracker/windows.rs:1478
provenance: pre_existing
first_bad: 18512c799981dd2e66956456ab6d98e2d102b8bf
guard: the change that next edits the scratch-tree choice of tracker::windows::tests::a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked in src/tracker/windows.rs
---

# An empty TMPDIR makes the missing-profile test panic before it tries either scratch tree

## Failure sequence

Raised by #482's first pair's frontier lens at `b7a287b5`, P3 `correctness`, against a line master
already had. #482's ledger rejected it as not relevant to the change and owed it a record as
master's own (`~/selfhost-kit/evidence-unfiled/owed-pr482-empty-tmpdir-fallback.md`); r218 merged
#482 with "master's own F6" and its record owed
(`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`).

1. The test
   `tracker::windows::tests::a_profile_that_is_relative_missing_not_a_directory_or_unreadable_is_not_asked`
   (`src/tracker/windows.rs:1476` at `b7a287b5`) begins with
   `std::path::absolute(std::env::temp_dir()).expect("the temporary directory is absolute")`
   (`:1478`).
2. Only after that line does it choose where to make its scratch tree: under the nearest ancestor of
   the temporary directory that is Unicode (`:1479-1482`, `:1485`), else under the checkout
   (`:1483`, `:1487`); when both refuse, it panics naming both refusals (`:1489-1490`).
3. With `TMPDIR` set to the empty string, the `expect` at `:1478` panics with
   `std::path::absolute`'s error, "cannot make an empty path absolute". Neither place is tried, and
   the panic that names both refusals is not reached.

The panic naming both refusals was added in #482 by `973cfacd` (c3b-p3-fixture), and `b7a287b5` then
deleted the file of `PR477-MISSING-PROFILE-FIXTURE-NON-UNICODE-TMPDIR` as resolved. `first_bad` is
`18512c79` (f-missing-profile, 2026-12-03), which added the line at `:1478`: found with
`git log -S 'std::path::absolute(std::env::temp_dir())'`, and the note gives the same commit.

## Witness

The lane driver's hand case C, `~/selfhost-capacity-codex-20261204/pr3b/cases/triage-push1-hand.sh`
(SHA-256 `d723ce84340fb479626cfb85b7e3b1d63d85adcaecc780efebb4a0321aa31093`), lines 67-72, ran the
one test with `cargo-iso.sh test --locked --lib` and `--exact`, under the cargo runner `env TMPDIR=`
(line 68), on 2026-12-06 at 04:35Z. Its logs are under
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-push1-hand`; that directory's `SHA256SUMS`
was checked again for this record, and every file read OK. Its `summary.txt` gives rc 101 for both
runs under the runner and rc 0 for the run without it.

- Head `b7a287b5`,
  `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-push1-hand/C-empty-tmpdir-head.log`
  (SHA-256 `01719e272ce6b7a78ade82ccf7864fafeda49d25795797757b90596f9aeeb7f0`): line 6, the panic at
  `src/tracker/windows.rs:1478:55`; line 7,
  `the temporary directory is absolute: Error { kind: InvalidInput, message: "cannot make an empty path absolute" }`;
  line 16,
  `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4627 filtered out; finished in 0.00s`.
- Base `a0a1aa91`,
  `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-push1-hand/C-empty-tmpdir-master.log`
  (SHA-256 `b0fdc0af64f6fb172efda41bd5bf66b9158b6b3f1f4984d8c0f1491c7c4c9ebf`): line 6, the panic at
  `src/tracker/windows.rs:1285:55`, the same line there; line 7, the same message; line 16,
  `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4598 filtered out; finished in 0.00s`.
- Head, without the runner,
  `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-push1-hand/C-plain-head.log` (SHA-256
  `8f9f41af04c8e2c3c4b3f535e1c4856ad8a03d225f90d967cd107cfcdb35f756`): line 5, the test `... ok`;
  line 7,
  `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4627 filtered out; finished in 0.00s`.

The frontier reviewer: "I reproduced this on the reviewed head and the merge base."
(`~/selfhost-capacity-codex-20261204/pr3b/evidence/review-frontier-b7a287b.md` line 11, SHA-256
`0dc2481e4a5c7c4d3370a1b51108b446fe41d8f95ad1a5cc3c513c1ce96bee93`). The runs were on Linux: the
case sets `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER`.

## On master

`src/tracker/windows.rs` is the same at `b7a287b5` and at `455eb422` (`git diff --quiet` exits 0):
the test is at `:1476` and the line at `:1478`. The case was not run at `455eb422`.

## What the change that takes this up should do

As the note asks, narrowed to the empty case the witness shows: treat an empty `temp_dir()` as one
more refusal of the temporary
directory's place, recorded with its reason, then try the checkout, so that the panic, when both
fail, names both; and a test that runs the fixture's place choice with an empty temporary path and
asserts that the checkout is tried. Keep the panic that names both refusals.
