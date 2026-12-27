---
id: PR790-UNREADABLE-PUBLIC-RUN-CLASSIFIED-AS-HUSK
severity: P2
disposition: deferred
category: correctness
pr: 790
reviewed_sha: e9cf4c521943758be4ca287debc4d0f033708468
location: src/rundir/classify.rs:392
provenance: pre_existing
first_bad: 7a83e698824ee516b71d31c6728b64149f5642a0
guard: the small pull request after B3, the last of the three that take the engine for schema 1 to 3 runs out; it makes run discovery report what it cannot read, with PR790-RUN-LISTING-ERROR-READS-AS-EMPTY
---

## Failure sequence

Shown by a test at the reviewed commit. Two parked schema 4 runs share the start of their ids. The
first one's `events.jsonl` cannot be read, for example because another account owns it.
`first_committed_line` turns that error into `Observed::Absent`, so the run counts as one that never
started.

- Its full id gets the answer that it never recorded a committed `run_started`.
- `list_runs` leaves it out.
- A resume by the shared start does not say that two runs match. It goes on with the second run, pays
  for its tasks and commits on its branch.

A run folder without search permission gives the same answers for the id and for the list.
`husk_report` in `src/rundir/discovery.rs` drops an error in the same way when it reads the marker.

SWEEP-CLASSIFY-010 (P3, retired on 2026-12-20 as accepted risk, not repaired) described the false
answer. It did not name the resume of another run, which is why this one is a P2.

## What the change that takes this up should do

Answer `Observed::Incomplete` for every error but `NotFound`: at the look, the open, the length, the
seek and the reads. Resolution then refuses a shared start and names the folder it could not read.
Keep the wording like that of `answer`. A missing log, a link and a file that is not a log stay
husks. Tests: a closed folder and a closed log, each by full id, by shared start and through a resume.
