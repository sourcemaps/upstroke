---
id: PR453-DELAYED-CLEANUP-SIGNALS-RECYCLED-GROUP
severity: P2
disposition: deferred
category: correctness
pr: 453
reviewed_sha: 3b586103fa5917d901b4114708d1fcea57934fe8
location: src/agent/proc/tests.rs:1398
provenance: pre_existing
first_bad:
guard: the change that takes up PR281-MACOS-KILL-TREE-SETTLE-ONLY-THE-DIRECT-CHILD, or any earlier change to this test's cleanup signal
---

# The settlement test's cleanup signal can reach a recycled process group

## Failure sequence

`agent::proc::tests::kill_tree_settles_the_whole_unix_group_before_it_returns` saves the fixture's
group id as `pgid` (`f1edf5c2:src/agent/proc/tests.rs:1223`), calls `kill_tree`, which signals that
group and reaps its leader, and then polls the pipe the fixture's members inherit for up to 5 s
(`:1242-1254`). After the poll it sends `SIGKILL` to `-pgid` as cleanup, on a pass and on a red
alike (`:1255-1259`). On every red that signal goes 5 s or more after the kill and the leader's
reap. If by then every member of the fixture's group has gone and a holder of the pipe's write end
outside the group keeps the poll from EOF, the group id is no longer the fixture's, and a process
group of the same user that has taken that id receives the signal.

This was read, not run: the first review pair of pull request 453 reported it, and no reproduction
was made.

Pull request 453 closed unmerged at `fb0fa470` on 2026-11-30 (ruling r144, steps 7 and 9). This
file is the finding that branch filed, without its paragraph about the branch's own change to the
test's failure report, which did not merge. `location:` is the cleanup signal's line at the
reviewed head `3b586103`, `let _ = libc::kill(-pgid, libc::SIGKILL);`; at `ee38957d` it is
line 1258. `src/agent/proc/tests.rs` is the same file at
`f1edf5c2` and on master `ee38957d`.

## What the change that takes this up should do

Leave the cleanup unable to reach a group that is not the fixture's.

Fixed: the change this pull request makes; the operator removes this file in the same pull request.
