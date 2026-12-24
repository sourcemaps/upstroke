---
id: PR809-RECOVERY-WARNINGS-LOST
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 5774d00166445393dd302b44d43c5b3bb9216ac8
location: src/engine/topology/entry.rs:701
provenance: pre_existing
first_bad:
guard: the change that has the resume entry add its warnings to an error of recovery
---

## Failure sequence

Established by reading, not by a run.

1. A run's log ends in an unfinished line. `upstroke resume` calls `recover_verified`, whose first
   step cuts that line off the log and keeps a warning about it in the entry's `warnings`.
2. A later step of recovery fails, for example the census or the preflight.
3. The `?` on that call leaves the entry with the bare error. The code that adds the warnings to a
   command's error is in `finish`, which has not been reached, so the warnings are dropped, those
   collected before recovery included.
4. The next resume finds nothing to cut, so it has nothing to warn about. The operator is never told
   that the log lost a line.

## What the change that takes this up should do

Have the entry add its warnings to an error of recovery too, as `finish` does for an error of the
run.
