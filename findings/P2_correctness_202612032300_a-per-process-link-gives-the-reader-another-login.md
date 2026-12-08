---
id: PR477-PROCESS-RELATIVE-PROFILE
severity: P2
disposition: deferred
category: correctness
pr: 477
reviewed_sha: cb53a44dda61c533ff268581d4af3e6b33edc3b8
location: src/tracker/windows.rs:428
provenance: pre_existing
first_bad: 227c435b65cf06785fb521daa18e6d2a6d507228
guard: a reader test in which a pool's profile, and then the CLAUDE_CONFIG_DIR a pool with no profile inherits, reaches its directory through a per-process link, expecting the pool not asked or asked under one directory a worker also names
---

## Failure sequence

A Claude Code subscription pool's `profile`, or the `CLAUDE_CONFIG_DIR` a pool with no profile inherits, is an absolute path that reaches its directory through a link whose target depends on the process that follows it, such as a path through the link Linux keeps to each process's own working directory. The window reader checks that the path is absolute and, for a profile, that it names a directory; both hold, so the pool is asked. Claude Code, started in the reader's directory, finds one login there, and a schema-4 worker, started in its task's own directory, finds another. With the link as a profile, and again as the inherited directory, `upstroke capacity --windows` reported the pool `read` at 17 percent while the worker saw 83 percent. The frontier review of pull request 477 reported it at the reviewed commit, and the operator's triage reproduced both there and on `master` `b0670b7c`, alike. The regression review of pull request 477 gave a third layout at `2ac749e3`, a pools file with one more account than the reader asks (a pool with no profile, fourteen profiles, the fourteenth again with a trailing slash, and last a profile through that link), and since on `master` `b0670b7c` a pool with no profile that inherits a relative `CLAUDE_CONFIG_DIR` is not asked and counts against none of the 16 accounts the reader asks, the operator's control there with `CLAUDE_CONFIG_DIR` set to `rel` reported the last pool `read` at 17 percent while the worker saw 83 percent, as `2ac749e3` reports it with `CLAUDE_CONFIG_DIR` empty.

## What the change that takes this up should do

Decide whether the reader resolves a profile or inherited directory before it asks, or refuses one that passes through a per-process link, so that the reader and a worker name the same directory, and add a reader test of each layout. Then delete this file.
