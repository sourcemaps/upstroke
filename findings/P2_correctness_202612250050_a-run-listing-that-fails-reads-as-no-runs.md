---
id: PR790-RUN-LISTING-ERROR-READS-AS-EMPTY
severity: P2
disposition: deferred
category: correctness
pr: 790
reviewed_sha: 24e0b4a4d57288d144c79c957f13129687191251
location: src/rundir/discovery.rs:274
provenance: pre_existing
first_bad: dc564758ae90f179b93d915aa28d785d11eacb63   # the listing; c42dbbb32d5ff7946fbe35b582ad376ab2f697e3 for the worktree lease that reads it
guard: the small pull request after B3, the last of the three that take the engine for schema 1 to 3 runs out; it lets `run_dir_names` return its error
---

## Failure sequence

Established by reading, not by a run.

`run_dir_names` lists `<repo>/.upstroke/runs`, and it drops every error on the way:

- `read_dir` fails: the answer is an empty list, the same as for a folder that does not exist.
- One entry cannot be read, or its file type cannot be determined (`flatten`, then `is_dir`): that
  entry is left out and the list looks complete.

The error can come from the folder's permissions, from the disk, or from a process that has no file
descriptor left. Its readers then give a wrong answer:

- **The worktree lease.** `WorktreeLock` in `src/rundir/locks.rs` takes the primary lease and then
  looks through this list for a run whose cleanup lease is still held. With an empty or shortened
  list it finds none and grants the lease, while the cleanup reaper of a killed run, or a `git
  update-ref` it started, can still be alive in the same worktree. This is the one reader that goes
  on where it should refuse.
- **`resume`, `status` and `export` with a run id.** `resolve_run_id` answers "no runs found" or "no
  run matches that id" about a run that is there.
- **`status` without an id.** `latest_run` answers "nothing has run in this repository yet", or, when
  only the newest entry was dropped, reports an older run as the latest one.
- **`answer`.** The question is reported as not found.
- **The capacity reader.** `repository_logs` in `src/capacity/machine.rs` leaves out the logs of the
  repository's runs.

The start-up census is only partly covered. `enumerate` in `src/engine/topology/startup.rs` reads the
folder a second time when the list is empty and returns that error. An error that is gone by the
second read, or one that concerns a single entry, passes there as well.

## What the change that takes this up should do

Let `run_dir_names` return a `Result`: a missing folder is an empty list, any other error of the
folder or of one entry is returned with its path. The worktree lease then refuses and releases what it
took. The readers for `resume`, `status`, `export` and `answer` name the error instead of saying that
there are no runs, and `enumerate` no longer needs its second read.

Unchanged: a missing folder means no runs, a file beside the run folders is ignored, the order is
oldest first, and a folder that could not be classified is still reported as unread.

The tests it needs replace the runs folder with something that cannot be listed, a regular file in its
place for example, and find a refusal with the path from the worktree lease and from `resolve_run_id`,
and the empty list for a missing folder.
