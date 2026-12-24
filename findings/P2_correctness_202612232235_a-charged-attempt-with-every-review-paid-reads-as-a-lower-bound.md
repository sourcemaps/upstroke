---
id: PR809-COMPLETE-REVIEW-FLOOR
severity: P2
disposition: deferred
category: correctness
pr: 809
reviewed_sha: 006f1c33e28380e7b6454bada3c9848fd56bd98a
location: src/engine/report/topology.rs:256
provenance: introduced_by_feature
first_bad:
guard: the change that has the report compare a charge's passes with the reviews the plan requires
---

## Failure sequence

Established by reading, not by a run.

1. A task requires one review. Its worker reports 0.50 and the review passes at 0.25.
2. The pin of the candidate fails before `candidate_prepared` is written, so the command ends with
   an `attempt_charged` that holds both prices.
3. The report marks the task's reviews' price and its total as a lower bound, because the task has
   reviews and a charge. No other review was required, so both were complete.

The amounts are right, and every ceiling counts them. Only the mark says less than the log knows.

## What the change that takes this up should do

`FrozenReviews::obliged_lenses` names the reviews an attempt needs. Leave the mark out where the
charge holds a pass with a price for each of them, and none of those passes was cut off. Keep it
where a required review has no pass: whether that one had started is unknown. The comment on
`Observed::accounting` in `src/engine/topology/observe.rs` calls the total of every charged attempt
a lower bound; correct it in the same change.

The test `a_schema_4_report_marks_the_reviews_of_a_charged_attempt_and_not_its_priced_worker` holds
this mark in place today, because its fixture requires one review only. Give it a second required
review in the same change.
