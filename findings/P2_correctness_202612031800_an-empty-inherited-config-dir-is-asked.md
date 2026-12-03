---
id: PR475-EMPTY-CONFIG-DIR-CWD
severity: P2
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a20541431c68d6b7bc7d5d45a8d41c4754d82508
location: src/tracker/windows.rs:387
provenance: introduced_by_feature
first_bad: e724f1d9aff9642443e186be1fb8c36a8d9a2e98
guard: a reader test in which a pool with no profile inherits an empty CLAUDE_CONFIG_DIR, expecting the pool not asked (profile-not-absolute), no runner built and no request made
---

## Failure sequence

A Claude Code subscription pool with no `profile` inherits `CLAUDE_CONFIG_DIR` set to the empty string. The window reader counts an inherited directory as not absolute only when it is not empty, so the pool is asked and Claude Code is given the empty value. Claude Code 2.1.334 reads it as unset at some sites and as an empty path at others, where its credentials file is then looked for in the directory the process starts in: the reader's, while a worker starts in its task's own directory. The reading can then be of another login than the worker's, or of none. The frontier review of pull request 475 reported it at the reviewed commit, and the operator's triage reproduced it there; the reader's own test of the empty case expects the pool read.

## What the change that takes this up should do

Count an empty inherited directory as not absolute, so that such a pool is not asked (`profile-not-absolute`), and make the reader test's empty case expect that, with no runner built and no request made. Then delete this file.
