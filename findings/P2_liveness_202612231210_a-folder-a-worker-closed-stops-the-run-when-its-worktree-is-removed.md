---
id: PR801-CLOSED-DIRECTORY-BLOCKS-SCRUB
severity: P2
disposition: deferred
category: liveness
pr: 801
reviewed_sha: 949e45ea982a17bbc0c1ec1ca66f0ded45507299
location: src/engine/topology/run/operator.rs:321
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the next change to remove_tree_once_handles_close
---

## Failure sequence

Found by the frontier review pass on #801 at `949e45ea`, by reading the code.

1. A run on Linux or macOS has more than one task. A worker leaves a tracked directory that is
   not empty without read permission, at mode 000 for example.
2. The capture cannot look at the paths the index records below that directory, so it refuses
   the worktree. `settle` records the settlement: the task parks with a question, the worker's
   cost is counted and the generation closes.
3. `settle` then removes the closed generation's worktree
   (`src/engine/topology/run/operator.rs:321`). The removal ends in
   `remove_tree_once_handles_close` (`src/workspace_manager.rs:377`), whose Unix form is one
   `fs::remove_dir_all`. It cannot list the directory, and the error ends the command. The
   other tasks stop with it.
4. Each resume removes the worktrees of closed generations first (`reclaim_closed_generations`
   in `src/engine/topology/recover.rs`). It meets the same directory and stops there, before a
   worker starts and before anything is paid, until someone restores the directory's
   permissions.

A directory without write permission stops the removal in the same way, also one that a passing
gate leaves behind.

## Note

Stopping at a removal that fails is deliberate: by `design/15`, an instance that cannot be
removed "refuses the command resumably, as any removal does". What is missing is the attempt to
give the engine's own worktree back the permissions its removal needs. The test
`an_earlier_instance_that_cannot_be_removed_refuses_the_reclaim_and_the_next_converges` in
`src/workspace_manager/tests.rs` makes a removal fail with such a directory, so a repair has to
give it another way to make one fail.

## What the change that takes this up should do

Remove the worktree as now. Only when that fails with a permission error, give the owner read,
write and search permission on each real directory below the worktree before its content is
listed, never on a file and never through a link. Then remove once more, and return that error
if it fails again. Show it with a tracked directory without read permission and with one
without write permission: the run settles the attempt, goes on with its other tasks, and a
resume finds nothing left to remove.
