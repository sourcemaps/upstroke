---
id: PR792-WINDOWS-REF-CHILD
severity: P2
disposition: deferred
category: crash-consistency
pr: 792
reviewed_sha: ed18acbf91063e75c778878857572ddac076aede
location: src/workspace_manager/env.rs:487
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the change that makes the engine itself sync the files that tie a new worktree to its repository (`gitdir`, `commondir` and the checkout's `.git`): it must sync the new worktree's `HEAD` with them
---

## Failure sequence

A user of Git for Windows has set `core.unsetEnvVars=GIT_CONFIG_PARAMETERS`. The engine runs
`git worktree add --detach` with its own `core.fsync=committed,reference`. Git hands such a setting
to the Git commands it starts through `GIT_CONFIG_PARAMETERS`, and here it removes that variable
first. So the second Git, which writes the new worktree's `HEAD`, follows the user's own
`core.fsync`, or Git's default if there is none. It syncs `HEAD` only if that setting names refs,
and the default does not.

If the machine loses power shortly after, `HEAD` can be empty. The engine refuses a registration
whose `HEAD` is empty (`src/workspace_manager/registration.rs`), so the attempt that used the
worktree does not run again by itself.

This was read from the source of Git for Windows 2.43.0 and was not reproduced. That one setting is
enough. It concerns a new worktree only: the objects and refs of a merge are written by the Git
commands the engine starts itself, and those have the engine's setting. Before that was added, no
version of the engine synced this file.

## What the change that takes this up should do

Sync the new worktree's `HEAD` from the engine, after `git worktree add` returns and before the
event that names the worktree. Then no setting of Git decides it.
