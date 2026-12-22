---
id: CAPTURE-REUSES-A-WORKERS-UNSYNCED-OBJECT
severity: P3
disposition: deferred
category: crash-consistency
pr:
reviewed_sha: f2c349f668b307376dd565e8d1f7e53e2a2b7046
location: src/workspace_manager/objects.rs:68
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the change that gives the Git commands of the roles `core.fsync=committed,reference`, as one more entry of the `GIT_CONFIG_PARAMETERS` the engine hands them (`src/runner/host/environment.rs`)
---

## Failure sequence

A worker runs `git add` itself. On Linux and macOS its Git syncs no loose object by default, so the
blob stays unsynced until the kernel writes it out, about half a minute later with Linux's own
settings. The engine then captures the same content with `git add -A`. Git finds the object and does
not write it again, so the engine's own `core.fsync` has nothing to sync (Git 2.43.0: no sync at all
in that command, one when the worker had not added the file). A tree the worker wrote with
`git write-tree` is the same case (measured the same way).

If the task merges and the machine loses power before the kernel has written that object, the merged
commit is on the disk and that file or tree is an empty object. A worker whose Git runs with
`core.fsync=committed,reference` is not affected.

## What the change that takes this up should do

Give the roles' Git the same setting through the configuration parameters the engine already hands
them. Do not add it to `RECORDED_OBJECTS_INCLUDE`: a running engine of another version compares that
file byte for byte and would refuse to start its roles (`verify_include`).
