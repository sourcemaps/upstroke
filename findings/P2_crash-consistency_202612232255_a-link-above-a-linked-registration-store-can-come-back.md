---
id: PR815-LINK-ABOVE-THE-LINKED-STORE-COMES-BACK
severity: P2
disposition: deferred
category: crash-consistency
pr: 815
reviewed_sha: 2872604c9194dfd19954776824c20b429999f64a
location: src/workspace_manager/worktree_ops.rs:609
provenance: pre_existing
first_bad: 2fc8678c6017031f44dce5d76cb47829a0079dae
guard: the merge decision on #815, without which a P2 left open does not merge on this branch (`MAINTAINING.md` step 5); after that the change that next takes up a registration store behind a link, and each tech-debt sweep
---

## Failure sequence

The repository's `worktrees` directory is a link, and its target lies below a second link,
`current`, which leads to a directory `one`. The engine deletes a slot's registration in the store
below `one`. The sync that follows fails, so the slot's intent stays. An operator then points
`current` at a directory `two`.

The resume finds the store below `two`, where that registration never was. It syncs this store,
the directory above it and the common git directory, but not the directory that holds `current`.
Then the intent goes.

If the machine loses power before that directory is on the disk, `current` can lead to `one`
again, and the deletion below `one`, which was never synced, can be undone. The registration is
then back in the store that the repository reads, and no intent names its slot. If it is
half-written, Git's worktree list fails on it, and the engine refuses until someone removes it by
hand.

This was read in the code and not reproduced. It needs a linked store whose target lies below
another link, a failed sync, an operator who changes that link before the resume, and a power loss
soon after it. Nothing is deleted that should stay. Before #815 the engine synced none of these
directories.

It does not happen when the link that changed is `worktrees` itself, or lies in the same directory
as the new store: both directories are synced.

## Who decided

Ruling r418, continuation 3 (Claude Opus 5.6 at xhigh, 2026-12-23), decided that a gap of this kind
is filed and not repaired in #815. It named the kind before this gap was found. Whether #815 merges
while this is open is for the merge decision on #815. Both are made on the owner's behalf. Nobody has
accepted this risk.

## What the change that takes this up should do

Before the intent goes, sync the directory of every link on the way from the common git directory
to the store. Then a power loss cannot bring an earlier link back.
