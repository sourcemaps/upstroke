---
id: PR778-R448-A-RUN-ENDS-WITHOUT-COMPARING-ITS-BRANCH-WITH-ITS-LOG
severity: P2
disposition: deferred
category: correctness
pr: 778
reviewed_sha: 0dec0f3c84fbf532b09588cbe5e10aa0cf7b1f3e
location: src/engine/topology/run/operator.rs:379
provenance: pre_existing
first_bad: 47c7556a0bda3c25dac8f3313a5899c7a5da14f5
guard: the change that makes `close_run` compare the integration branch with the log before it records a run as complete or halted
---

## Failure sequence

A schema-4 run merges its last task. Something then moves the run's integration branch back to an
earlier merge: a person, another tool, or a late write of a Git command that was killed on Windows.
The run ends. `close_run` does not read the branch, records the run as complete, and the clean-up
deletes the candidate refs. The log says the last task is merged, the branch does not hold it, and
no ref names its commit any more.

The engine makes this comparison before every task, before every merge and at every resume. Only
the end of a run leaves it out.

## What the change that takes this up should do

Compare the branch with the last commit the log says was published, right before the event that ends
a run as complete or halted. If they differ, refuse, name both commits, record no end and keep the
candidate refs, so that the run can be resumed once the branch is put back.
