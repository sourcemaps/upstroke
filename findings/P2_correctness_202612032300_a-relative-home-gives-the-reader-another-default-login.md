---
id: PR477-RELATIVE-HOME-DEFAULT-LOGIN
severity: P2
disposition: deferred
category: correctness
pr: 477
reviewed_sha: cb53a44dda61c533ff268581d4af3e6b33edc3b8
location: src/tracker/windows.rs:416
provenance: pre_existing
first_bad: 227c435b65cf06785fb521daa18e6d2a6d507228
guard: a reader test in which a pool with no profile and no inherited CLAUDE_CONFIG_DIR runs under a relative HOME, expecting the pool not asked, no runner built and no request made
---

## Failure sequence

A Claude Code subscription pool has no `profile`, `CLAUDE_CONFIG_DIR` is not set, and `HOME` is a relative path. The window reader asks the pool with no directory, and Claude Code looks for its login under `HOME`, relative to the directory its process starts in: the reader's, while a schema-4 worker starts in its task's own directory. With a login under each, `upstroke capacity --windows` reported the pool `read` at 17 percent while the same pool's worker saw 83 percent, and both commands exited 0. The frontier review of pull request 477 reported it at the reviewed commit, and the operator's triage reproduced it there and on `master` `b0670b7c`, alike.

## What the change that takes this up should do

Do not ask a pool with no profile and no inherited directory while `HOME` is not an absolute path, or choose that pool's directory so that the reader and a worker name the same one, with a reader test of that layout expecting no runner built and no request made. Then delete this file.
