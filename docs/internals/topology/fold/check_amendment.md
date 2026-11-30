# `src/topology/fold/check_amendment.rs`

Extended notes for [`src/topology/fold/check_amendment.rs`](../../../../src/topology/fold/check_amendment.rs).

The module holds the fold's rule for `plan_amended`: which amendments the fold refuses, whole,
and the facts about one task an edit of its text is judged by.

## `pub enum AmendmentRefusal {`

Why an amendment was refused: one variant per reason, in the order
`check_plan_amended` asks. It travels inside [`FoldError::AmendmentRefused`],
which names the amendment and says that none of its edits is applied. A
reason about one task names its key, and `WrongState` names the state as well,
so an operator reads which edit failed and why without opening the log.

## `pub(super) struct EditFacts {`

The facts about one task that an edit of its text is judged by: its state, and
the four things that hold its current text in use — an open generation, a
queued candidate, the open transaction and a repair child.

Named fields rather than positional booleans, for the reason `VisibleFacts` in
`apply.rs` gives: the call site is where they are read off the state, and a
reader has to see which is which.

## `pub(super) fn edit_refusal(facts: EditFacts) -> Option<AmendmentRefusal> {`

Whether an edit of a task with these facts is refused, and the first reason;
`None` admits it. The state is asked first, then the four facts in the ruling's
order. The state `match` is exhaustive, so a new `TaskState` is a compile error
here rather than a state an edit reaches by default.

**Pure, and over facts rather than over `RunState`, so that each conjunct can be
shown refusing alone.** A trace cannot show that for all of them.
`owns_transaction` is reached by no accepted trace: a candidate keeps its queue
position for as long as it is under the open transaction, because only
`task_merged` and `merge_rejected` remove the position and each ends the
transaction with it, and a lineage failure that drops the position leaves the
task terminal. So a task that owns the transaction is refused first, by its
state or as `Queued`, and deleting the transaction branch fails no trace.
`every_conjunct_of_the_edit_precondition_refuses_alone` sets each fact alone in
each admitted state, and that is where the deletion fails. `derived_state` in
`apply.rs` has the same shape for the same reason, and its `owns_transaction`
reading is unreachable for the same cause.

## `impl RunState` › `pub(super) fn check_plan_amended(&self, amended: &PlanAmended) -> Result<(), FoldError> {`

The fold's rule for `plan_amended`, as ruling r126 lists it: the record is
refused whole when "the id is empty or already applied; `ops` is empty, names a
key twice, or names an unregistered key; an edit changes none of the four
fields; the task is not `Pending`, `Deferred` or `AwaitingInput`, has an open
generation (any class but `Closed`), is queued for merge, owns the open
transaction, or has a repair child". A finished run refuses the record before
this is reached, by the existing `RunIsOver` rule in `check_started_run`. "The
fold judges nothing else: not the prose, and not `via`": the author, its `via`
and the `basis` are recorded and never read here.

Why each refusal exists:

* **The id.** An amendment is applied once, under its id, which `amendments`
  keeps. An empty id names nothing a repeat could be recognized by, and an id
  already applied would edit the plan a second time; a repeat is refused by its
  id whatever its ops edit.
* **The ops.** A record with no op edits nothing. A key named twice would make
  what the record leaves depend on the order of its ops. A key the registry
  does not hold has no text to edit; a repair registered during the run is in
  the registry, and is judged like any other task.
* **The change.** Each edit is compared on all four fields — title, body,
  acceptance and path hints — with the task's text as it stands now, not as the
  plan froze it. An edit that changes none records nothing.
* **The task.** `design/05`, line 14, is the authority: "An edit applies only to
  a task that is `Pending`, `Deferred` or `AwaitingInput`, has no open
  generation, is neither queued for merge nor in the open transaction, and has
  no repair child; any other is refused, so a `Merged` task's text never
  changes after the work it describes was integrated." An edit must not reach
  work built from the text the task has: work in flight (an open generation,
  dispatched with that text, a retained-idle one included, whose session worked
  from it), work queued or being integrated (a queued candidate, the open
  transaction), or a task whose repair has started (a repair child, spawned
  from that text). The other four states are refused outright: an
  `AwaitingMerge`, `AwaitingRepair`, `Merged` or `Failed` task has been built or
  settled from the text it has. A task that has attempted and is back in an
  admitted state with nothing open may be edited: "Edited text reaches a task
  that has already attempted at its next attempt" (the same line).

**Refused whole.** Every op is checked before the record is admitted, and the
first that fails refuses all of it, so `apply_plan_amended` applies every edit
or, never reached, none. A record half applied would leave a plan nobody wrote:
some of one person's edits and not the rest. The refusal names the amendment,
and its message says that none of the edits is applied.
