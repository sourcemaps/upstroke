# `src/topology/fold/tests/amend.rs`

Extended notes for [`src/topology/fold/tests/amend.rs`](../../../../../src/topology/fold/tests/amend.rs).

The fold's rule for `plan_amended`, driven through the records a run appends: what an admitted
edit changes — the title, body, acceptance and path hints of each task it names, and nothing of
that task's state, ladder position, question, queue entry or lease — and the tasks an edit may not
reach, each refused whole under the amendment's id, alike live and on replay.

## `fn amendment(id: &str, ops: Vec<AmendOp>) -> TopologyEvent {`

A `plan_amended` with a human author. The `via` and the `basis` are padded,
non-ASCII and the same in every test: the fold reads neither, so nothing here
depends on them.

## `fn edit(key: TaskKey, label: &str, path_hints: &[&str]) -> AmendOp {`

An edit of all four of one task's fields, each derived from `label`.

## `fn record(fold: &mut TopologyFold, log: &mut Vec<TopologyEvent>, event: TopologyEvent) {`

Apply an event and keep it, so the log a test replays is the one the live fold
saw.

## `fn zeta_on_its_second_rung(fold: &TopologyFold) -> Vec<TopologyEvent> {`

A retry on rung 0, an escalation onto rung 1 and a retry there: zeta stands on
rung 1 with one attempt charged and no generation open, a ladder position an
edit has to leave where it is.

## `fn an_edit_replaces_four_fields_and_nothing_else() {`

An admitted edit replaces exactly the four fields of each entry it names, and
records its id. The fixture is one where other things could move: zeta on its
second rung, `mid` parked on a question and alpha's candidate queued, with the
record editing zeta and `mid`. The whole `RunState` is then compared with the
one before, less the registry and the applied set, so the claim is "nothing
else" and not only the four things asserted beside it.

Fails for an applier that skips a field, edits an entry the record does not
name, records no id, or moves anything else: a state, a rung or attempt count,
a generation, a question, a queue entry or a lease.

## `fn every_conjunct_of_the_edit_precondition_refuses_alone() {`

`edit_refusal` over its facts rather than over a trace. In each admitted state —
`Pending`, `Deferred`, `AwaitingInput` — an edit with every fact clear is
admitted and each of the four facts alone refuses it with its own reason; each
of the other four states refuses it alone, under the state's own name.

This is where the transaction conjunct is held, because no accepted trace
reaches it: a candidate keeps its queue position while it is under the open
transaction, and a lineage failure that drops the position leaves the task
terminal, so a trace is refused as `Queued` or by its state first (see
`check_amendment.md`). Deleting the transaction branch fails this test and no
other in this file. Deleting any other branch, admitting a state outside the
three, or refusing one inside them fails it too.

## `fn an_edit_is_refused_while_a_generation_is_open_and_admitted_once_it_closes() {`

alpha's generation in each open class a `Pending` task can hold — open with no
attempt, in flight, retained idle — refuses an edit as `OpenGeneration`, live
and on replay. Once `generation_closed` closes it, the same record is admitted
and the log replays to the live state. Promoting, the fourth open class, is not
here: `candidate_prepared` moves the task to `AwaitingMerge`, so its edit is
refused by the state first.

Fails if the fact reads `holds_pipeline()` rather than any class but `Closed`
(the retained-idle edit is admitted), if it reads "has a generation" (the edit
after the close is refused), or if the conjunct is gone.

## `fn an_edited_path_hint_is_the_region_the_next_dispatch_is_checked_against() {`

Before the edit, alpha's dispatch is checked against the region its frozen hints
derive; after an edit of its hints, against the region the new hints derive.
`predicted_region` answers the new one, the old dispatch is refused live and on
replay, and the new one is admitted.

Fails for an applier that keeps the old hints, and for a region derived from the
frozen plan rather than from the registry entry.

## `fn an_edit_keeps_the_ladder_position_and_the_open_question() {`

An edit of zeta on its second rung and of alpha parked on its own question
leaves zeta on rung 1 with its attempt charged, and alpha `AwaitingInput` on
rung 0 with its attempt charged, its question open and itself not ready; the log
replays to the same state. The kept state is then shown live: the answer closes
the question the edit kept and alpha is ready, and zeta's next attempt is
refused on rung 0 and admitted on rung 1.

Fails for an applier that rebuilds the edited task (rung and count back to zero,
state `Pending`) or closes its question.

## `fn every_amendment_refusal_names_the_amendment_and_its_values() {`

One sample per `AmendmentRefusal` variant, each wrapped in
`FoldError::AmendmentRefused` under an id of its own: the message holds the id,
the refusal's own text and every value the variant carries, and no two
refusals, or messages, read alike. The `match` naming the variants is
exhaustive, so a new variant stops the build here, beside the table its sample
belongs in. The parent's
`every_refusal_names_the_record_it_refused_and_the_value_it_disagreed_with`
holds the same for `FoldError` as a whole, with one amendment sample.

Fails for a message template that drops the amendment or the refusal, a refusal
that drops its key or state, or two refusals worded alike.

## `fn a_parked_task_with_a_queued_candidate_or_a_repair_child_is_not_edited() {`

Two traces park alpha on a question with no generation open: one after its
candidate is queued, one after its candidate is rejected into a repair. Each
asserts that it reaches its one conjunct and no other; then the edit of alpha is
refused as `Queued` or `RepairChild`, live and on replay, while an edit of `mid`
in the same state is admitted, so the refusal is about alpha. `AwaitingInput`
passes the state check, which is why alpha is parked: these are the traces where
the queue and the repair child are what refuses.

Fails if either branch is gone, or if either fact is read off the task's state
rather than off the queue and the registry.

## `fn an_amendment_applies_once() {`

An applied id is recorded, and a record under it is refused as
`AlreadyApplied`, live and on replay: the same record again, and another edit
under the same id. That other edit under a fresh id is admitted, and the log
replays to the applied state.

Fails if the applier records no id or the check does not ask: the repeat is then
refused as `Unchanged` instead, and the other edit is admitted.

## `fn a_record_is_admitted_or_refused_whole() {`

With zeta in flight, five records are refused whole: no op, alpha named twice,
an unknown key, a good edit of alpha beside an unknown key, and a good edit of
alpha beside zeta. Each leaves the state as it was and is refused live and on
replay with the reason of the op that failed; the good edit alone is then
admitted.

Fails for a check that lets a record's good ops through, stops at the first op
it admits, or keeps no set of the keys named: the second edit of alpha is
compared with the registry, not with the first, and would be admitted.

## `fn an_edit_that_changes_nothing_is_refused() {`

An edit restating alpha's text as it stands is refused as `Unchanged`, and one
that changes any single field of the four is admitted. After an edit, the same
edit under another id is refused, because the comparison is with the text as it
now stands, and restoring the frozen text is admitted.

Fails for a comparison that leaves out a field (that field's edit is refused),
joins the fields with `||` (every single-field edit is refused), or reads the
frozen plan rather than the registry (the repeat is admitted and the restore
refused).

## `fn a_finished_run_refuses_an_amendment_until_it_resumes() {`

A complete, a halted and a parked run each refuse an edit of zeta, a pending
task with no generation, as `RunIsOver` for `plan_amended`, live and on replay;
the parked run, resumed, admits the same record. The refusal is
`check_started_run`'s existing rule, not the amendment check's.

Fails if `plan_amended` is exempt from that rule as a resume is (all three runs
admit it), or if a resume left `finished` set (the resumed run refuses it).

## `fn a_replay_checks_the_recorded_digest_before_an_amendment_applies() {`

A log of `run_started` and one amendment replays. The digest `run_started`
recorded is the frozen registry's, and the amended registry's differs from it;
a forged `run_started` that records the amended digest is refused as
`DigestMismatch` before the amendment applies. The amendment lives in the log,
and "the frozen plan the run recorded … stays as it was" (`design/05`, line 14).

Fails if the registry digest stops covering the edited text: the two digests
then agree, and the forged record is admitted.
