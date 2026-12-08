---
id: ST07-ADAPTER-EXCLUSION-STALE
severity: P3
disposition: deferred
category: correctness
pr: 321
reviewed_sha: e0f9a1cd1b816c3de3e113baa8e3c925cf766260
location: src/engine/topology/coverage.rs:167
provenance: fix_regression
first_bad: 8f1c133a25e14d9f99b8a83c1c8e06791baa6606
guard: the next change to `ADAPTER_UNIT_TEST_MODULES` in `src/engine/topology/coverage.rs`, or a fix-P3/ branch taking this up: name `runner::contract::tests::` and hold the list to the modules that really hold adapter unit tests; measured harmless at `d724fb16` on both hosts (Gate 5 run 6's F59), so nothing is wrong today
---

## Failure sequence

The ST-07 merge checker decides which observation records count as funnel executions with
`is_funnel_execution` (`src/engine/topology/coverage.rs`). That function excludes every record whose
test lies under one of the modules in `ADAPTER_UNIT_TEST_MODULES` (`:167`):

- `workspace_manager::hooks::tests::`
- `engine::topology::seams::tests::`
- `runner::tests::`

Here is how the list went stale:

1. **#318's `8f1c133a`** (fix(effects): empty the two deny roots into children that forbid, and hold
   them to declarations) moved the adapter unit test `harness_hooks_consult_every_mode_a_point_declares`.
   It was at `src/runner/mod.rs:2198` at `9bb177ea`; it is at `src/runner/contract.rs:2200` at
   `d724fb16`, in module `runner::contract::tests::`.
2. `ADAPTER_UNIT_TEST_MODULES` still names `runner::tests::`, so the moved test's record no longer
   matches any excluded module.
3. The checker therefore counts that adapter record as a funnel execution. The test calls
   `HarnessHooks::point` directly on two of the Windows-only points, recording three point-and-mode
   coordinates, and executes no containment primitive.
4. **The latent failure.** If a Windows-only point were ever reached *only* by that adapter record, the
   bijection check would pass on a record that is not a production-funnel execution.

At `d724fb16` the failure does not occur, on either host.

## Evidence

This is Gate 5 run 6's figure F59, recorded in `48f2af7a:reviews/2026-09-25-gate-G5.md` §8.2 and §13, with
receipts under `~/tactus-artifacts/g5-evidence-d724fb1/st07/adapter-exclusion/`. The unchanged checker
was run over a raw copy of each observation export and over a copy without the moved module's records,
which is the one record per export:

| export | raw: records / funnel / witnessed | without the adapter record |
|---|---|---|
| Linux export 1 | 434 / 429 / 163 | 433 / 428 / 163 |
| Linux export 2 | 434 / 429 / 163 | 433 / 428 / 163 |
| guest, native | 428 / 423 / 164 | 427 / 422 / 164 |

- All six runs exited 0, each with one test selected, failures 0 and every copy unchanged.
- The witnessed claims do not move, so no credited witness rested on the record.
- The Windows-only points are reached by genuine funnel executions on the guest.

REGRESSION's round-1 review of #321 found it as R6-REG-02 (P2, executed), and #321 fixed the report's
figures. This product-code row was deferred, because a gate report certifying `d724fb16` cannot change
the range's product bytes. The final review of `832e6ff0` confirmed the deferral in all three lenses:
https://github.com/sourcemaps/upstroke/pull/321#issuecomment-5834621057. The verbatim REGRESSION
section, "Item 2 — R6-REG-02, and the deferred row", reads the source at
`src/runner/contract.rs:2200` and `coverage.rs:167`.

This file also discharges `R1F-ST07-FINDING-FILE`, #321's row saying that this deferral had no findings
file. See the pull request that filed this.

## What the change that takes this up should do

Replace `runner::tests::` with `runner::contract::tests::`, or derive the exclusion from where adapter
unit tests actually live, so that a move cannot silently re-include one. Keep a check that fails when
an entry of `ADAPTER_UNIT_TEST_MODULES` names a module holding no test: that is the shape of this
regression. Re-run F59's comparison: with the list fixed, the raw and filtered counts should agree
(433 / 428 / 163 on Linux, 427 / 422 / 164 on the guest), and every ST-07 check should stay green.

## At #436's close (2026-12-08, ruling r238): the fix is an instrument line, and its guard must not need a UTF-8 path

#436, batch one of the Codex cleanup lane, took this finding up and closed unmerged after two review
rounds. Both rounds required changes: round one read `51a8cc62`, round two read `db8f82c3` on base
`d5aff4f5`. Round two's frontier JSON is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295203 and its regression lens is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295610. Quotations below are from
those two comments.

**What #436 changed.** `04c13d3c` replaced `"runner::tests::"` with `"runner::contract::tests::"` in
`ADAPTER_UNIT_TEST_MODULES` (`src/engine/topology/coverage.rs:170` at `db8f82c3`). It added the
guard `every_adapter_exclusion_names_a_module_that_holds_a_test` in
`src/engine/topology/coverage/tests.rs`, which read each listed module's source for a test. Round
two's `a10b8445` reworked the guard (`PR436-ADAPTER-GUARD-ACCEPTS-SIBLING-TESTS`) to run the test
binary's own listing.

**The fix is an instrument line.** The list decides what a required check accepts as funnel
evidence, so changing it is an instrument change. It goes in a pull request of its own
(`BRIEF.md:13`, as r238 cites) with the owner's decision under `MAINTAINING.md` step 7, not a
batch's lane-wide authority. Round two's frontier P1, `PR436-STANDING-DELEGATION-COVERS-INSTRUMENT`,
at `src/engine/topology/coverage.rs:170` as of `db8f82c3` (its title and failure sequence):

> The recorded merge authority does not cover the changed CI criterion

> Change which tests the existing required inventory assertion accepts as funnel evidence -> treat
> the lane-wide delegation as authority to enqueue -> bypass the PR-specific owner decision reserved
> by step 7

The regression lens, on #436's body:

> The changed ST-07 exclusion also decides which other modules’ tests a required check accepts as
> coverage evidence. Step 7 reserves that change for the owner or a delegation written for this PR.
> The body cites lane-wide authority.

**Its guard must not need a UTF-8 path.** At `db8f82c3` the guard builds its command with
`exe.to_str().expect("the test executable path is UTF-8")`
(`src/engine/topology/coverage/tests.rs:74`). Frontier P3 `PR436-ADAPTER-GUARD-REQUIRES-UTF8-PATH`
(its title, failure sequence and witness):

> The adapter guard rejects a valid non-UTF-8 executable path

> Launch the test binary through an ASCII symlink to a Linux executable path containing byte 0xff ->
> current_exe returns the native target path -> the guard panics converting it to UTF-8

> Ran every_adapter_exclusion_names_a_module_that_holds_a_test from that path on Linux. It exited
> 101 at the UTF-8 expectation.

Regression lens, item 4:

> **The adapter guard panics on a valid executable path.** On Linux I ran the identical test binary
> from a directory containing byte `0xff`. Libtest listed all three expected modules in both
> locations. The guard passed in the UTF-8 directory and exited `101` at `exe.to_str().expect(...)`
> in the other. This violates the project’s path rule.

The rule it cites is `standards/08_standards_filesystems_persistence_paths.md:3`, as of `db8f82c3`
and `b87a43ac` alike.

**Its guard must pin the moved test, not only a prefix.** Frontier P3
`PR436-ADAPTER-GUARD-ACCEPTS-UNRELATED-TESTS`, at `src/engine/topology/coverage/tests.rs:97` as of
`db8f82c3` (its title, failure sequence and witness):

> The registration guard accepts a stale prefix when unrelated tests remain

> Move harness_hooks_consult_every_mode_a_point_declares to a sibling module -> other registered
> tests still satisfy the old prefix -> ST-07 counts the moved test's direct hook observations as
> funnel executions

> Changed only the named adapter test's module in the reviewed binary's libtest listing and ran the
> head's matcher and classifier. All configured prefixes still passed and the classifier accepted
> the moved test as a funnel execution.

**What the change that takes this up should do, in addition to the section above.** Make the list
change (or the derivation) alone, as an instrument pull request with its own owner decision. Give it
a guard that passes the executable path to the command as a path, with no UTF-8 conversion. The
guard should fail when the named adapter test leaves an excluded module, even if other tests still
match the prefix. #436's `04c13d3c` and `a10b8445` remain on the kept branch for reference; neither
is on master.
