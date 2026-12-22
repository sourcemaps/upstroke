---
id: CAPTURE-GIT-ENTERS-A-WORKERS-REPOSITORY
severity: P1
disposition: deferred
category: security-trust
pr:
reviewed_sha: 7af5db59d680bb39d98666c2fc49919b82ee08c0
location: src/engine/topology/attempt.rs:458
provenance: pre_existing
first_bad: 3853adc21ed3450ec3a9f263b8c8ce63299a2f3f
guard: the tests this change adds beside `capture_tree`, in the whole runs of `topology_public.rs` and in the workspace's `filters_and_snapshots.rs`
---

# The engine's own Git enters a repository a worker left in its worktree

## Failure sequence

A worker under the container runner leaves a Git repository in its worktree whose configuration
names a program -> the capture records it, or the review-input read runs `git status`, without
asking whether it is there -> Git starts inside it on the host, after the container is gone, and
runs the program. Measured on `7af5db59` with a real container, after one attempt and after a
retry. The same missing question lets `git add` run a filter of the user's over the worker's
version of its script, lets a repository without a commit end the run (a resume pays another
worker and ends the same way if it leaves one too), and lets `.gitmodules` hide a submodule's
removal from the review diff and the recorded paths.

## What the change should do

Refuse before staging; settle the attempt as input no reviewer can be shown; start no command that
enters a repository while the index records one.
