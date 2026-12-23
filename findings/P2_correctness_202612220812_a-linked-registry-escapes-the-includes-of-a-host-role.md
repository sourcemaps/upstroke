---
id: PR781-A-LINKED-REGISTRY-ESCAPES-THE-INCLUDES-OF-A-HOST-ROLE
severity: P2
disposition: deferred
category: correctness
pr: 781
reviewed_sha: 13e03389585405289c022e5bcb2ff5d00c3327cc
location: src/runner/host/environment.rs:197
provenance: pre_existing
first_bad:
guard: the pull request that takes up links in a repository's common directory
---

## Failure sequence

A repository's `worktrees` directory is a link to a directory beside it, which the engine's start check allows. Git
resolves a linked work tree's own Git directory through the link before it matches a condition, so the second
include, `includeIf.gitdir:<common dir>/worktrees/*.path`, does not match, and a role in a linked work tree, an exact
snapshot included, reads what `git replace` substitutes. The main work tree is not affected. It was there before
pull request 781.

## What the change that takes this up should do

Match the directory the link resolves to, and avoid three things a first attempt in pull request 781 got wrong:

- Look the link up again before each role starts, because it can be pointed elsewhere during a run, and refuse a
  role when it has changed or cannot be resolved.
- Decide about a Git directory lying directly in the resolved directory that is no registered work tree of this
  repository: a pattern that ends in a star takes its replacements away too.
- Tell a link by the entry itself and not by comparing spellings, which gave a plain registry a needless third
  include.
