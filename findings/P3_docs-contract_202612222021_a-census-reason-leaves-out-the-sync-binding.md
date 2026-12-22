---
id: PR792-CENSUS-OMITS-FSYNC-BINDING
severity: P3
disposition: deferred
category: docs-contract
pr: 792
reviewed_sha: ed18acbf91063e75c778878857572ddac076aede
location: src/runner/contract/tests/censuses.rs:1301
provenance: introduced_by_feature
first_bad: 00105a4deb00f5dec7753675c23763031eb9ece8
guard: the next change to `src/runner/contract/tests/censuses.rs`
---

## Failure sequence

The census row for the workspace manager explains each variable its Git commands are given. For the
loop over `ENGINE_GIT_ENVIRONMENT` it names three, "that keep a manager Git child from fetching,
starting a transport or prompting". The list has a fourth, `GIT_TEST_FSYNC=1`. Someone who checks
the environment of the engine's Git against this row misses the variable that keeps an inherited
`GIT_TEST_FSYNC=0` from turning the engine's syncs off.

No test reads the reason, and the count it stands beside is right. A test that pins the list fails
if the variable is removed (`both_builders_carry_the_engine_switch_set_and_its_bindings`).

## What the change that takes this up should do

In that reason, after "(PR11 follow-up C)", add: "and its `GIT_TEST_FSYNC=1`, which keeps an
inherited `0` from turning off every flush to the disk, those `core.fsync` asks for included". No
count changes.
