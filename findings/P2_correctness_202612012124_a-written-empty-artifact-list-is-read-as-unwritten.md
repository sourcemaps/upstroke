---
id: PR466-EMPTY-ARTIFACT-LISTS-ARE-IGNORED
severity: P2
disposition: deferred
category: correctness
pr: 466
reviewed_sha: d9153fa193dd0eeec6d368f97e4361404e1a75c1
location: src/amend.rs:418
provenance: pre_existing
first_bad:
guard: the change that tells a written empty `needs` or `out` list from an absent key in an edit file and reports a written list other than the run's, the empty one included, as a file problem
---

## Failure sequence

A run's task t2 was recorded with `needs=contract out=report`. An edit file for t2 writes `needs= out=` and a new body. The edit's check reads each list through `when_written` (`src/amend.rs:418`), which takes an empty written list for one not written, so no problem is reported, though the command-surface design names `needs` or `out` written with a value other than the run's as a problem (`design/18_design_cli_surface.md:27`). The offer then lists one edit, the resume appends `plan_amended`, and the run's replay shows t2's new body with `needs=contract out=report` kept. Master `ee38957d`'s dry run has the same check: it reports `out=other` as a problem and takes `needs= out=` with none. This pull request adds an append after that check.

## What the change that takes this up should do

Keep an absent key and a written empty list apart when an edit file is read, and report a written list other than the run's, the empty one included, as a file problem, with a test that `needs= out=` over a task with non-empty lists is refused with nothing appended. Then delete this file.
