---
id: ENGINE-GIT-WRITES-NOT-DURABLE
severity: P1
disposition: deferred
category: crash-consistency
pr:
reviewed_sha: f2c349f668b307376dd565e8d1f7e53e2a2b7046
location: src/workspace_manager/env.rs:484
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the pull request that files this record, which adds `core.fsync=committed,reference` to `ENGINE_GIT_SWITCHES`
---

## Failure sequence

`WorkspaceManager::command` starts the engine's Git commands with Git's default `core.fsync`. With
that default Git syncs neither a loose object it writes (a commit, a tree, a file) nor a ref it
creates or moves (Git 2.43.0, counted per command). The event log is synced, so it can name a commit
whose file is not on the disk yet. The file follows about half a minute later on ext4.

A power cut or a kernel crash in between leaves that file there with 0 bytes. Three results, each
seen with a real run, a simulated power cut (every byte the kernel had not written was cut away) and
ext4:

1. A finished run has lost its merged work. The log says that the run finished, and its branch names
   a commit whose object file is empty.
2. A run that merged a task just before the cut cannot be resumed: `git worktree add` fails at the
   empty commit.
3. A run in its first seconds cannot be resumed: its branch is a new file of 0 bytes, and
   `git update-ref` refuses the broken ref.

In each case `git gc` fails in the user's own repository until the damage is removed by hand.
Deleting the run's branch is not enough. Its refs under `refs/upstroke/runs/<id>/`, its worktrees and
the empty object files have to go too, as far as the run left any (tried on damaged copies, Git
2.43.0).

## What the change that takes this up should do

Add `-c core.fsync=committed,reference` to `ENGINE_GIT_SWITCHES`, so that every command of both
builders carries it. Prove it on the command the builder makes, for a new object and for a new ref.
Leave `core.fsyncMethod` alone.
