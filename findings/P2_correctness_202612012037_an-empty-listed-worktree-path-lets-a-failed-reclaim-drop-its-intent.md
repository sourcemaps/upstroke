---
id: PR455-RELATIVE-WORKTREE-EMPTY-PATH-DROPS-INTENT
severity: P2
disposition: deferred
category: correctness
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: src/workspace.rs:2633
provenance: pre_existing
first_bad:
guard: a fix of its own, in which the cleanup's attempt fails when Git lists a registration with an empty path after a removal that failed, with a test of that case; at the latest the next change to the cleanup's list or its comparison in src/workspace.rs
---

# An empty listed worktree path lets a failed reclaim drop its intent

## Failure sequence

1. A snapshot is added with `worktree.useRelativePaths=true` in a store whose `worktrees` is a link.
2. Search on the link target's parent is denied.
3. Git's removal exits 128, and its list exits 0 with an empty `worktree ` field for the surviving
   snapshot.
4. The comparison finds no name in an empty field, so the reclaim returns 1 and removes the intent.
5. With access restored, the next reclaim returns 0, and the directory and the registration stay.

Run by the frontier pass of #455's second review pair at `dd943df3`,
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289995618` (frontier),
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996140` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/455#issuecomment-7289996757` (regression lens); graded
by ruling r153, and #455's ledger, merged with it as `b6605ce7`, carries it `deferred`. The reviewer
ran it on Git 2.50.1 and 2.55.0. It was not run on the build machine, whose Git 2.43.0 ignores the
setting: the worktree it adds with it records an absolute `gitdir`
(`~/selfhost-store-path-20261130/evidence/round2-witnesses/r2-git.log`, lines 26 to 30, with
`SHA256SUMS`). By reading, master's comparison by the whole path, before #455, missed an empty field
as well; the first bad commit is not established.

## On master

At `ee38957d`, `git_path_field_matches` (`src/workspace.rs:2628-2636`) takes the last component of
the field and compares it with the snapshot's name (`:2633`); an empty field has no such component,
so it never matches. The notes say Git lists the snapshot "under a path that ends in it"
(`docs/internals/workspace.md:896-897`), which does not hold where Git lists an empty path.

## What the change that takes this up should do

Fail the cleanup's attempt when Git lists a registration with an empty path after a removal that
failed, with a test of that case, and give the notes' sentence at
`docs/internals/workspace.md:894-898` that case. The proof pass's
`PR455-NOTES-ASSUME-A-NONEMPTY-WORKTREE-PATH` (on `dd943df3`, not posted) is that sentence's side of
this finding, as #455's Not covered line ties them; this file records it as an alias.
