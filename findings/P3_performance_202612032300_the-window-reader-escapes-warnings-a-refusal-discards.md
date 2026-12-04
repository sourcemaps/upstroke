---
id: PR477-ESCAPES-DISCARDED-WARNINGS
severity: P3
disposition: deferred
category: performance
pr: 477
reviewed_sha: cb53a44dda61c533ff268581d4af3e6b33edc3b8
location: src/tracker.rs:323
provenance: fix_regression
first_bad: c18fe962ca48fc40cd3ec2dae79c1b25cb9a2e37
guard: read_windows returns a refused configuration's refusal before it escapes any warning, and its test of a refusal printed alone still passes
---

## Failure sequence

A configuration's first pool misspells `profile` and its second names a `kind` the loader refuses. The loader a fresh run uses gathers the first pool's warning and then refuses the file. `read_windows` escapes every gathered warning into a new list before it returns the refusal, which discards the list; the report's loader, which it used before, gave no warnings on that path. No output changes: the work is spent on text that cannot reach the caller. The regression review of pull request 477 reported it by inspection at the reviewed commit, and the operator's triage confirmed by reading that the escape comes before the refusal is returned.

## What the change that takes this up should do

Return the refusal before any warning is escaped, so that `read_windows` escapes warnings only for a configuration it reads, and keep its test of a refusal printed alone passing. Then delete this file.
