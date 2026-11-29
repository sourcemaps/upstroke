---
id: PR452-INTENT-LOOKUP-ERROR
severity: P3
disposition: deferred
category: correctness
pr: 452
reviewed_sha: 87be73fd82d1437623d9a772da87226fac8a4913
location: src/workspace.rs:5821
provenance: introduced_by_feature
first_bad: 405864d0b7838ef4d5b53077fa4c623d3b6cf591
guard: "any change to the tear test's failure report in src/workspace.rs, and at the latest the change that takes up CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE"
---

# The tear test's report reads an intent it cannot look up as absent

The test is
`workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`
(`src/workspace.rs:5797-5845` at `87be73fd`). What its failures print is recorded in the last section
of `CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE`'s file.

## Failure sequence

    the snapshot's intent file is still there after the drop
    -> its directory denies search, so the intent's metadata cannot be read
    -> the report's `intent.exists()` (`src/workspace.rs:5821`) returns false on the error
    -> the report prints `intent exists: false` for an intent that exists

Found by the frontier pass of #452's first pair on `87be73fd` (`PR452-INTENT-LOOKUP-ERROR`). Reproduced
on Linux in the exact test
`workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`: with Git
keeping the registration and the intents directory's search bit removed before the drop, the report
printed `intent exists: false` and the intent's metadata returned `PermissionDenied`; with the mode
restored, `intent.exists()` was `true`. The same case without the mode change printed
`intent exists: true`.

## What the change that takes this up should do

Tell a failed lookup apart from an absent intent in the report. Keep `intent exists: false` and
`intent exists: true` as the printed forms of the two answers, by which this test's reds are recorded and
read. Keep the test's four assertions, their conditions and their order, with no retry, skip or weaker
assertion.
