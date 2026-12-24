---
id: CONFIG-REPOSITORY-WIDENS-THE-USERS-CONTAINER
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 3c023f8cf194e34de10a25f92157876296f10c22
location: src/config/load.rs:103
provenance: pre_existing
first_bad: 52449ffcdb5692b75d701d2eb9653b583817ff19
guard: the change that compares the merged runner with the one the user's own file sets up
---

## Failure sequence

The user's own settings file, the one beside the pools file, sets up the container runner with an image and one read-only mount. A repository commits a settings file whose `[runner]` table has `mounts` with another folder of the user's as its source and `read_only = false`. The user clones the repository and starts a run there.

The repository's file is laid over the user's. `mounts` is an array, so the repository's list takes the place of the user's. `credential_volumes` is a table, so the repository's entries are added to it, or replace the entry of the same agent. `load_captured_with` interprets the user's file alone first and drops the result, so nothing compares the two runners. The run then works in a container that can write to the folder the repository chose, and no message says that the mount came from the repository.

A source that touches the repository, its Git directory, the engine's private directory or a known credential location is refused later, when the mounts are resolved. Any other folder of the user's is taken.

## What the change that takes this up should do

Compare the merged runner with the one from the user's own file. Where that file sets up a container and the merged runner has a mount or a credential volume it lacks, refuse a new run, and name both files and the key but not the value. Dropping a mount, naming another image, and a container that only the repository's file sets up stay allowed. A resume keeps the runner its run recorded, so it is not checked.
