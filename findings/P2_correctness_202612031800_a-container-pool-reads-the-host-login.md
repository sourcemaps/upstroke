---
id: PR475-CONTAINER-POOL-HOST-LOGIN
severity: P2
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a20541431c68d6b7bc7d5d45a8d41c4754d82508
location: src/tracker.rs:333
provenance: introduced_by_feature
first_bad: dc7c9a2e97263940f30a92f9adb1972e1f5c49ae
guard: a read_windows test whose configuration names the container runner, expecting a Claude Code pool not asked with a reason naming that runner and no runner built
---

## Failure sequence

A schema-4 configuration names the container runner with a Claude Code credential volume, and a Claude Code subscription pool has no profile. A worker of that pool uses the volume's login. `read_windows` hands the reader the pools alone, and the reader asks Claude Code on the host, under the host's directory: the host login's figure prints as `read` for that pool, with no warning. Both lenses of pull request 475's review reported it at the reviewed commit, the regression lens as PR475-CONTAINER-POOL-READS-HOST-LOGIN, and the operator's triage reproduced it there: a stub answering only under the host's directory gave the pool 17 percent, read.

## What the change that takes this up should do

Read the runner the configuration names and, under the container runner, report each Claude Code subscription pool not asked, with a reason naming that runner, before any request; add the guard this file names. Then delete this file.
