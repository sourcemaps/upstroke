---
id: PR454-SCHEMA4-FIELDS-CLAIM-ON-MASTER
severity: P3
disposition: deferred
category: docs-contract
pr: 454
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: design/26_design_merge_queue_protocol.md:761
provenance: pre_existing
first_bad:
guard: the docs change that next edits any of these sentences, naming the schema-4 payload fields an older record may omit, as the two tests read them
---

# Two notes say every schema-4 payload field is required; two tests read records that omit one

## Failure sequence

1. `design/26_design_merge_queue_protocol.md:761`: "Each field is required, as every schema-4
   payload field is".
2. `docs/internals/topology/events.md:1355`: "required like every schema-4 payload field"; the same
   note's `:1294` says "The field is required on the wire, like every other schema-4 payload
   field".
3. `src/topology/events/tests.rs:715`,
   `a_question_answered_keeps_its_words_and_an_older_record_reads_without_them`, serializes a
   current `QuestionAnswered4` (`src/topology/events.rs:619`), the payload of a `question_answered`
   record, removes its `text` key and decodes what is left (`src/topology/events/tests.rs:727-745`);
   its comment at `src/topology/events/tests.rs:711-712` says a record written before the field
   existed "decodes with no words".
4. `src/topology/events/tests.rs:833`,
   `an_empty_mount_list_is_omitted_and_an_absent_one_reads_as_empty`, reads a `RunnerPolicy`, the
   type of `RunStarted4`'s `runner` field (`src/topology/events.rs:454`, `:459`), with no `mounts`
   key, and asserts that "an absent list reads" (`src/topology/events/tests.rs:851-854`).
5. Both tests pass on `master` (below): each payload reads with a field absent, where the sentences
   above say every schema-4 payload field is required.

## The two tests passed on master

CI run `46420377318`, the `push` run of `f1edf5c2`, job `141853693718`,
`test (ubuntu-latest, 5 of 5)`, 2026-11-30 12:37:14Z to 12:43:54Z. Its log as GitHub's API serves
it, with ANSI escape sequences removed, is
`~/selfhost-findings-20261130/evidence/job-46420377318-141853693718.log`, SHA-256
`29083b692437b61f806b8ef1d747e647d7f7e681e8df58c31db8dc9c4c03e476`:

- Line 110: the checkout, `f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f`.
- Line 2638: `test topology::events::tests::a_question_answered_keeps_its_words_and_an_older_record_reads_without_them ... ok`.
- Line 2654: `test topology::events::tests::an_empty_mount_list_is_omitted_and_an_absent_one_reads_as_empty ... ok`.
- Line 3204: `test result: ok. 2653 passed; 0 failed; 105 ignored`.

## Where it was raised

#454's round-one frontier pass raised the same claim in a sentence that pull request adds.
Ruling r147 found `design/26:761` to be `master`'s own and filed it here
(`~/selfhost-rulings-20261113/r147-pr454-round1/decision.md:31`, `:139`). r147 cites the events
note at line 1361, which is the same sentence's line at #454's head `bdcfface`; on `master` it is
line 1355.

## What the change that takes this up should do

Make these sentences agree with what the two tests read: name the schema-4 payload fields an older
record may omit. Keep both tests.
