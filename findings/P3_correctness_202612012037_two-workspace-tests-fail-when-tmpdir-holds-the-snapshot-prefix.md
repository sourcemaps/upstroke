---
id: PR455-PREFIX-ASSERTION-MATCHES-TMPDIR
severity: P3
disposition: deferred
category: correctness
pr: 455
reviewed_sha: 187327ec93d8107b1e3d1fcadb05cc47a9ba210d
location: src/workspace.rs:5852
provenance: pre_existing
first_bad:
guard: a test-only change that asserts on the snapshot's own registration, not on the prefix anywhere in the listing
---

# Two workspace tests fail when TMPDIR holds the snapshot prefix

## Failure sequence

1. `TMPDIR` ends in `upstroke-gates-temp`.
2. A test's repository and its other worktrees sit under it.
3. The assertion that the porcelain listing holds no `upstroke-gates-` anywhere fails on a path
   that is not a snapshot.

Named by ruling r152 (on `187327ec`, lines 5804 to 5806 and 5851 to 5855) as master's own, for the
next findings pull request after one run of the tear test under such a `TMPDIR`. That run, at
`320b17f7` (the same `src/workspace.rs` as master's), failed with exit 101 at the assertion on
`upstroke-gates-` (`src/workspace.rs:5846:9`), its report saying the cleanup's comparison does not
find the snapshot listed
(`~/selfhost-store-path-20261130/evidence/r152-prefix-w3/tear-under-w3.log`, with `SHA256SUMS`).
The assertions were in master before #455 as well.

## On master

At `ee38957d` the assertions are `src/workspace.rs:5800`, in
`a_snapshot_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing`, and
`:5847`, in the tear test
`a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration`.

## What the change that takes this up should do

Assert that the snapshot's own registration is gone, by its path or its name, and not that the
prefix appears nowhere in the listing; with one run of both tests under a `TMPDIR` ending in
`upstroke-gates-temp`. It is test code only.
