---
id: PR466-OFFER-OMITS-INTERVENING-FIELD-CHANGES
severity: P2
disposition: deferred
category: correctness
pr: 466
reviewed_sha: d9153fa193dd0eeec6d368f97e4361404e1a75c1
location: src/amend.rs:264
provenance: introduced_by_feature
first_bad: 9a5ef6f8cfbbf25e495708777af04a89d9950322
guard: the change that makes the resume's offer list every field its record replaces, or refuse an offer whose run was amended after the offer read it
---

## Failure sequence

A run is parked. Offer A is composed from an edit file that changes task t1's title, and it prints `t1 (task 0): title`. Before A's resume takes its locks, a second edit, B, changes t1's body and is applied, and the run parks again. A's resume then appends its record, the fold admits it (its title still changes), and t1's body goes back to the text A read: the offer named only the title. An offer that listed only a body likewise cleared acceptance criteria an intervening edit had set. The list compares the file with the run as the offer read it (`src/amend.rs:264`), while the record carries every text field of the task as composed then. The review's regression lens raised the same fault as PR466-STALE-OFFER-OMITS-OVERWRITTEN-FIELDS. Through the command line, the offer, its print and the resume's lock follow at once with no prompt (`src/main.rs:421-426`), so the window needs the process held between its read and its lock, or a library caller that keeps the `Offer`. Master cannot apply an edit: its `upstroke amend` only previews.

## What the change that takes this up should do

Make the offer and the record agree: either the resume refuses an offer whose run's log has gained an amendment since the offer read it, or the record replaces only the fields the offer listed. A test applies two offers in the order above and shows the later body kept, or the earlier offer refused with nothing appended. Then delete this file, as every resolved finding under findings/ is deleted.
