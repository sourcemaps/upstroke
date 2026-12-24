---
id: PR809-OPEN-VERIFICATION-FLOOR
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 006f1c33e28380e7b6454bada3c9848fd56bd98a
location: src/engine/topology/select/budget.rs:206
provenance: pre_existing
first_bad:
guard: the change that has a verification's charge mark its task's review price as a lower bound
---

## Failure sequence

Established by reading, not by a run.

1. A merge verification needs two reviews. The first passes at 0.25, and the second starts and ends
   unresolved without a reply. `merge_verification_charged` holds the first pass alone.
2. A resume takes the run's lock and is still checking its setup, so
   `merge_verification_interrupted` is not in the log yet.
3. `upstroke status` reads the log as it is while a process holds the lock. The merge's own row marks
   its price as a lower bound at once, as section 26 says. The task's row and the totals show the
   review's price as complete until that event is written.

## What the change that takes this up should do

Have `IntegrationReviews::replay` keep that a `merge_verification_charged` may miss spend, and have
the report mark the task's review price from it, before the interruption is in the log.
