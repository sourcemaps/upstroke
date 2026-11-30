---
id: PR452-REGISTRATION-LINE-FRAMING
severity: P3
disposition: deferred
category: correctness
pr: 452
reviewed_sha: 87be73fd82d1437623d9a772da87226fac8a4913
location: src/workspace.rs:5832
provenance: introduced_by_feature
first_bad: 405864d0b7838ef4d5b53077fa4c623d3b6cf591
guard: "any change to the tear test's failure report in src/workspace.rs, and at the latest the change that takes up CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE"
---

# The tear test's report reads a listed path that holds a newline as unlisted

The test is
`workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`
(`src/workspace.rs:5797-5845` at `87be73fd`). What its failures print is recorded in the last section
of `CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE`'s file.

## Failure sequence

    the snapshot's held path holds a newline (a temp root whose name holds one)
    -> the snapshot's cleanup leaves its registration listed
    -> the cleanup's list (`worktree_is_registered`, `src/workspace.rs:2593-2626`) reads
       `git worktree list --porcelain -z` by NUL-delimited field, and matches the held path
    -> the test's bool (`src/workspace.rs:5832-5835`) reads `git worktree list --porcelain` line
       by line, so the held path is split at its newline
    -> the registration assertion prints `the cleanup's comparison finds it listed: false`

Found by both passes of #452's first pair on `87be73fd` (the frontier's `PR452-REGISTRATION-LINE-FRAMING`
and the regression lens's first finding). Reproduced on Linux, Git 2.43.0, in the exact test
`workspace::tests::a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`, with the
snapshot's Git admin directory made read-only before the drop so that Git keeps the registration. On a
temp root whose name holds a newline it printed `finds it listed: false`, while the cleanup's expression
on the `-z` listing was `true` and the held path's bytes were in that listing. On a plain temp root it
printed `true`.

## What the change that takes this up should do

Read the bool from the raw bytes of the NUL-delimited fields of `git worktree list --porcelain -z`, as
the cleanup's list does, and keep the listing in the message. Keep the test's four assertions, their
conditions and their order, with no retry, skip or weaker assertion.
