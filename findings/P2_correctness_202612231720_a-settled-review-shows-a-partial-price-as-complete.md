---
id: PR809-SETTLED-REASK-FLOOR
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 9bc4076f4ced08661d0d37146f38a91189c88c53
location: src/review.rs:698
provenance: pre_existing
first_bad: ba9fdf0c7af9e76828e216fed3d258a5a76eec8a
guard: the change that has a review pass record that one of its calls gave no price
---

## Failure sequence

Established by reading, not by a run.

1. A reviewer's first call reports a price of 0.25 and no verdict, so `ask_twice` asks again.
2. The second call prints its price and exits. The release of its container then fails with the
   process known to be gone, so the Runner returns an error without the output.
3. `ask_twice` takes the arm at the location above and returns an unavailable outcome that holds
   0.25 alone.
4. The attempt settles with that pass, or a merge verification does.
5. The pass has a price, so the report shows the review's, the pool's and the run's totals as
   complete, although the second call cost something.

## What the change that takes this up should do

`AskOutcome` already counts the calls that `started` and their `cost_reports`, and `run_review`
drops both. Have the pass record from them that one of its calls gave no price, and have the report
mark it.
