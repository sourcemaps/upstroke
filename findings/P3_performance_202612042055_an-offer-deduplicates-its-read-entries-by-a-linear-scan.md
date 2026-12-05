---
id: PR476-BULK-OFFER-QUADRATIC-SCAN
severity: P3
disposition: deferred
category: performance
pr: 476
reviewed_sha: 8392ffdddab9df5f6eb2fc8573ba16c938fde856
location: src/amend.rs:245
provenance: introduced_by_feature
first_bad: 830e78ba71b7875c44243debcd9c722803f26e33
guard: the next change to the collection of read entries in amend::offer, with a test that an offer of many distinct edits still hands composed_over in first-mention order
---

# An offer de-duplicates its read entries by a linear scan

## Failure sequence

1. An edit file names N distinct tasks.
2. `amend::offer` collects the entries it read in a vector, and for each edited task's op scans
   every entry already saved to decide whether to save the task's:
   `if read.iter().all(|entry| entry.key != *key)` (`src/amend.rs:243-247`).
3. Composing the offer makes N(N-1)/2 key comparisons before the offer prints, even with an empty
   merge queue.

Raised by #476's first review pair, both lenses, on the reviewed head `8392ffdd`, on master
`a8f97aab`; the regression lens names it `PR476-QUADRATIC-OFFER-DEDUPLICATION`. #476's ledger
carries it `deferred`, P3 `performance`, `introduced_by_feature` (the note
`~/selfhost-kit/evidence-unfiled/pr476-quadratic-offer-dedup.md`). #476 merged as `19dd6a43`; a
search of its commits finds the line added by `830e78ba` (`upstroke: guard attempt 1`).

Reproduced by the follow-up lane's triage: the frontier's counting witness,
`amend::tests::pr476_count_bulk_offer_comparisons`, passed on the head in both runs
(`~/selfhost-fix466-20261203/evidence/triage-t1/summary.txt`, lines 5 and 6). The note records that
it asserts exactly N(N-1)/2 comparisons for N = 128 and 256 (8,128 and 32,640), and that the
regression lens measured 1.397 s on the head against 1.137 s on the base to prepare an offer of
16,384 distinct tasks in one debug run (134,209,536 comparisons). By the note it was not repaired
in #476 because it is not a P0, P1, security finding or regression.

## What the change that takes this up should do

In the next change to `amend::offer`'s collection of read entries, keep a set of the keys already
read (the note names a `BTreeSet<TaskKey>`) beside the vector, so that first-mention order is kept
and each edit costs one lookup. Hold it with a test that an offer of many distinct edits still
hands `composed_over` in first-mention order, with
`an_offer_hands_a_resume_each_task_it_edits_as_read_in_order_of_first_mention` (`src/amend.rs:1652`)
and `an_offer_reads_a_task_once_however_many_sections_name_it` (`src/amend.rs:1710`) unchanged.
