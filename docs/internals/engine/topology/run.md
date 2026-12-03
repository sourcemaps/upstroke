# `src/engine/topology/run.rs`

Repository source for these notes: [`src/engine/topology/run.rs`](../../../../src/engine/topology/run.rs).
[Source on GitHub](https://github.com/sourcemaps/upstroke/blob/master/src/engine/topology/run.rs).
The relative link works in a checkout or on GitHub; the GitHub link also works from the published site.

The code is the authority for what it does. The explanatory prose is preserved below.
Each backticked part of a section heading is an exact source excerpt. Search for the final
excerpt within the preceding item when a heading names both an item and a line inside it.

## Module

`TopologyRun` — the driver `decisions.sequential_substrate` names twice.

`engine`: "`src/engine/topology.rs` TopologyRun drives schema 4 at
max_parallel = 1 synchronously; every path exists here before Tokio".
`selection`: "schemas 1-3 always run the legacy engine; **schema 4 always
runs TopologyRun**".

### Why this module was missing, and what that cost

For the whole of PR7's implementation and two review rounds there was no
such type. `create_run`, `run_recovery_order`, `select`, `dispatch` and
`close_at_run_end` were each reachable **only from their own tests**, and
nothing outside `select.rs` so much as matched on a [`Step`]. Every
component of the run was built and tested; no caller sequenced them.

Nothing in the project could see it. All 117 named tests passed, every gate
was green on three platforms, and a per-lane review reads the lanes that
exist. A mutation catalogue measures whether existing code is pinned, and
**omission has nothing to mutate.** It was found by asking *which command
runs this?* rather than *does this pass?*

Measured afterwards: of 265 withheld-catalogue entries authored from the
packet alone by readers forbidden to open this directory, **93 — 35% — are
written against this module**, naming methods like `run_fresh` and
`initialize_slots`. Six independent readers all assumed the driver existed,
because the specification describes one.

### So the loop's branches are a type

`loop` is an ordered enumeration exactly like `recovery_order`, and it fails
the same way. [`LoopBranch`] transcribes it, [`LoopBranch::disposition`]
says of each branch whether this build performs it, refuses it, or has **not
yet implemented** it — and that third answer is deliberately in the type
rather than in a comment. A branch nobody has written and a branch nobody
has *named* are the same thing to every instrument here; naming it is the
whole difference between debt and an omission.

## `pub struct RunEmitter<'a> {`

---------------------------------------------------------------------------
The production emitter
---------------------------------------------------------------------------

## `pub struct RunEmitter<'a> {`

The one emitter a run's appends go through.

**Before this, `EventEmitter` had a single implementation in the whole tree
and it was `#[cfg(test)]`.** Same root cause as the missing driver: the seam
was written for a caller nobody built. And that test emitter re-implements
the append — round-trip, `plan_transition`, append, `apply_delta` — rather
than calling [`emit`], so it **does not run the append-error protocol's five
obligations**: no explicit poison, no reservation cancellation, no
in-flight invocation cancellation, no reopen, and no
present/absent/undetermined report. Every dispatch, attempt, settle and
candidate test drives through it, which is why the protocol's coverage over
the pipeline is thinner than the suite's size suggests.

This type exists so the production path does not inherit that. It is a
forwarder and deliberately nothing else — there is **one** implementation of
the protocol and it is [`emit`]. A slice whose dominant finding class is
duplication does not get a second one.

**A stopped run refuses here, and nowhere else** (follow-up B, repair round 6,
I2-1). While the run is stopped ([`TopologyRun::stop`]: a registry access's
wait inside a transition met an interrupt on the topology coordinator) every
append is refused before the protocol runs, as `EmitFailure::Clean`: nothing is
written and nothing is poisoned. Every append the run makes passes this one
point, so a transition that carried on past a wait that answered a shutdown
appends nothing, whatever it did with that wait's error. One offer is made with
the stop lifted, and by no transition: the coordinator's `finish`, after its last
receive, offers the record of the review passes a verification charged through
[`TopologyRun::record_charged_past_the_stop`] (`O14B2-1`), and that append runs
the protocol like any other. So the refusal reads "nothing further is appended
in this process but the record of the review passes a verification had
charged". The refusal writes nothing, so the type is still a forwarder with no
append of its own.

**A question an append opens is announced here, and nowhere else** (J11,
regression review 2, finding 2). After an append returns, the emitter tells the
run's notifiers about each question that is open in the fold now and was not
before the append: a worker's park, a spend approval, a verification park, a
human-gated repair. Every append a run makes passes this one point, so each
question is announced as soon as it is durable, under either driver, while the
rest of the run goes on, as the sequential engine's `materialize_question`
announces a parked question right after its settlement. The announcement
writes nothing to the log, so the type still has no append of its own.

## `pub struct RunEmitter<'a>` › `pub identity: &'a RunIdentity,`

What every refusal names, and what the checked replay is derived
against.

## `pub struct RunEmitter<'a>` › `pub state: EmitState<'a>,`

The fold, the append handle, the two ledgers, and the warnings — the
five things one append touches.

## `pub struct RunEmitter<'a>` › `pub clock: &'a dyn TimeSource,`

Where the event's timestamp comes from.

## `pub struct RunEmitter<'a>` › `pub notifiers: &'a [&'static dyn Notifier],`

The run's notifiers, borrowed ([`TopologyRun::with_notifiers`]). Every
`RunEmitter` a `TopologyRun` builds is given them: `emit_undischarged`, the
`RunJournal` of `with_journal`, the `IntegrationCx` of `integrate` and the
announcing emitter of `prepare_attempt`. Empty unless the entry configured
some, and then nothing is announced and no open question is looked at.

## `pub struct RunEmitter<'a>` › `pub stopped: Option<&'a str>,`

Why the run is stopped, while it is: the run's own latch, borrowed
([`TopologyRun::stopped`]). `None` at width 1, and on a coordinator until one of
its waits meets an interrupt; `None` again only for the one offer
[`TopologyRun::record_charged_past_the_stop`] makes, which takes the latch and
puts it back.

## `impl EventEmitter for RunEmitter<'_>` › `fn emit(`

[`emit`]; before it only a stopped run's refusal, which writes nothing
(`stopped`, above), and after it only the announcement of the questions the
append opened, which writes nothing either (`announce_opened`, below). A failed
append announces nothing.

The event it returns is discarded because no caller of this trait has
ever wanted it: what a caller needs to know is whether the effect that
follows the append may run, and that is the `Result`. `emit` itself
hands the round-tripped event to `plan_transition`, so the value has
already done its work by the time it reaches here.

### Errors

Whatever [`emit`] returns, converted at the boundary. Every variant
means the same thing to a caller — the following effect must not run —
and they differ only in whether the log was touched, which
`EmitError::wrote_nothing` answers for a reader that cares. A stopped run's
refusal is `EmitFailure::Clean`, naming the stop.

## `impl RunEmitter<'_>` › `fn open_question_ids(&self) -> BTreeSet<QuestionId> {`

The ids of the questions open in the fold before an append, copied because
the append changes the fold they are read from. Nothing is read when the run
has no notifiers.

## `impl RunEmitter<'_>` › `fn announce_opened(&mut self, open_before: &BTreeSet<QuestionId>) {`

Each question open after the append and not before it, handed to every
notifier in turn. A notifier that cannot deliver warns, naming itself and the
question, as the sequential engine's `materialize_question` does, and the
others are still asked: the run never stops over an announcement, since the
question is durable in the log and the final report names it whatever a
notifier did.

## `fn announced_question(fold: &TopologyFold, frozen: &FrozenQuestion) -> Question {`

The question a notifier is shown: the frozen question's id, kind, context and
options, and its task by display id, as `open_question` shows it to an answer
source. A notifier takes an `ir::Question`, so these fields are copied out of
the fold's record. A key the registry does not hold (a valid fold has none) is
shown as `k<key>`, as the report shows it.

## `fn brokered(hooks: &mut dyn TopologyHooks, state: &EmitState<'_>, invocations: &InvocationLedger) {`

Show the hooks the broker after an append that succeeded
([`TopologyHooks::brokered`]): the fold, the events and the reservations
`state` holds, and the invocation ledger held beside it. Called by the four
holders of both halves, each right after its emitter returned `Ok` —
`TopologyRun::emit_undischarged`, [`RunJournal`]'s two `emit`s,
[`IntegrationCx`]'s `emit`, and `prepare_attempt` after `announce`'s one
append — which between them are every append a `TopologyRun` makes. Not in
[`RunEmitter`], which is the protocol and the announcement of what it opened,
and holds only the reservations. Nothing touches either ledger between the append and this call,
so a reservation the append's caller converts after it is still held.

## `struct RunJournal<'a, 'h> {`

The run's [`CandidateJournal`], for the candidate sequence's own appends.

The sequence takes a journal rather than an [`EventEmitter`] because
`candidate.rs` needs to *read* the fold between its appends — the typestate
carries a candidate from commit to pin to prepared, and each step checks the
generation class it is transitioning from. So the journal is an emitter and
a fold reader together.

**Before this, `CandidateJournal` had one implementation and it was
`#[cfg(test)]`** — and that one re-implements the append rather than calling
[`emit`], so it runs none of the append-error protocol's five obligations.
The whole candidate sequence was therefore tested against an emitter no
production path would use, which is the same hole `RunEmitter` was written
to close for dispatch and attempt.

## `fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {` › `self.emitter`

Three disjoint field borrows, and the discharge of obligation (3)
happens here because this struct is what holds the ledger. For the same
reason it is here, after a successful append, that [`brokered`] shows the
hooks both ledgers.

## `pub enum LoopBranch {`

---------------------------------------------------------------------------
The loop's branches, as the packet names them
---------------------------------------------------------------------------

## `pub enum LoopBranch {`

One branch of `decisions.sequential_substrate.loop`, in its order.

## `pub enum LoopBranch` › `IngestAnswers,`

"after recovery: ingest answers (never after `budget_exceeded` or a
halting settlement in this epoch)". Before selection, not a [`Step`].

## `pub enum LoopBranch` › `Integration,`

"if an eligible integration exists: check the ceiling … then take a
provisional integration reservation and integrate exactly one".

## `pub enum LoopBranch` › `ReadyRetry,`

"else if a `ready_retry` task exists: ceiling check, provisional
{pipeline} reservation, next attempt in the retained generation".

## `pub enum LoopBranch` › `ReadyDispatch,`

"else if a ready task exists: ceiling check, provisional dispatch
reservation, dispatch, run one attempt through the Runner and settle".

## `pub enum LoopBranch` › `DeferBackoff,`

"else if any Deferred task or verification-deferred candidate exists …
sleep the defer backoff and append `defer_wait_elapsed`".

## `pub enum LoopBranch` › `HardBlock,`

"else apply the hard-block rules (attached-terminal prompt or
`wait_on_block` for open questions)".

## `pub enum LoopBranch` › `Closure,`

"else run-end closure, `derived_outcome`, `run_finished`, terminal
finalization per `run_end_policy`".

## `pub enum Disposition {`

What this build does with a branch.

## `pub enum Disposition` › `Performed,`

Implemented and performed.

## `pub enum Disposition` › `RefusedByCheckpoint,`

Refused before any append, by a live clause naming this build.

## `pub enum Disposition` › `NotYetImplemented,`

**Not written yet.** Carried in the type so it cannot become the kind of
omission this module exists because of.

## `pub enum Disposition` › `NotThisSlice {`

**Another slice's, by contract.** Distinct from
[`Self::RefusedByCheckpoint`], and the distinction is not pedantry:
`checkpoint_refusals` authorises this build to refuse exactly one thing
— run end beyond refusal — and a second refusal wearing that name would
be a build refusing something the packet never let it refuse. It is not
[`Self::NotYetImplemented`] either, because that is debt this slice owes
and this is not.

**No arm returns it today.** `IngestAnswers` carried it while answers
were PR9's; PR9 ingests every origin's answer, so that arm is
`Performed` and `every_branch_states_what_this_build_does_with_it`
asserts the set of `NotThisSlice` branches empty. The variant stays,
`#[allow(dead_code)]`, for the next branch that sits on a slice
boundary.

## `pub enum Disposition` › `slice: &'static str,`

Which slice owns it.

## `pub enum Disposition` › `citation: &'static str,`

The contract passage that says so.

## `pub enum Disposition` › `PartlyImplemented {`

Partly written, with both halves named **in the branch's own words**.

`loop` states each branch as a sequence of clauses, and a branch can be
honestly half-built. The ready-dispatch branch was, until its attempt and
settlement landed: its first three clauses were a reservation and a
dispatch, its last an entire attempt through the Runner, and only the
first three were written. Collapsing that into `Performed` would have
claimed work nobody did, and into `NotYetImplemented` would have hidden a
production append that genuinely happens. Neither was true, so the type
said both.

**No branch is `PartlyImplemented` today** — every arm of
[`LoopBranch::disposition`] is `Performed`, `RefusedByCheckpoint` or
`NotThisSlice`, and
`a_refusal_names_the_branch_and_says_whether_anything_happened` asserts
it. The variant stays for the next branch built in halves.

## `pub enum Disposition` › `#[allow(dead_code)]` (trailing)

never called at 610106b; see `PR7-NARROWED-SURFACE-19-UNCALLED` (§2)

## `pub enum Disposition` › `performs: &'static str,`

The clauses this build performs.

## `pub enum Disposition` › `owes: &'static str,`

The clauses it refuses by name, having performed the ones above.

## `impl LoopBranch` › `pub const ALL: [Self; 7] = [`

The seven branches, in the packet's order.

Transcribed from `decisions.sequential_substrate.loop`. The order of
this array **is** the claim; a test compares behaviour against it rather
than against a second list written from the implementation.

## `impl LoopBranch` › `pub const fn label(self) -> &'static str {`

A short name for the branch, for a refusal message and a test.

## `impl LoopBranch` › `pub const fn disposition(self) -> Disposition {`

What this build does with it, and — for anything but `Performed` — the
reason belongs in the arm, not in prose somewhere else.

## `pub const fn disposition(self) -> Disposition` › `Self::Closure => Disposition::Performed,`

Performed since PR10. `checkpoint_refusals` — "an intermediate build refuses,
before any append, any operation whose terminals it does not implement" —
named run end beyond refusal as PR9's one refusal, and `Admitted` carried no
value that could name a closure. It carries one now: `Admitted::Closure`
crosses the checkpoint and [`TopologyRun::close_run`] performs the closure
procedure at `max_parallel = 1` (`closure.md`), appends `run_finished`, and
finalizes (`finalize.md`). What does not cross is `Poisoned` (the absence of
a branch), `NotStarted` (an unstarted fold admits nothing) and `Finished` (a
finished run is refused continuation after its finalization). The
concurrent half of closure is PR11 phase 4's, done in the same `close_run`:
a halt's coordinator cancels its in-flight pipelines, waits for each to end
and hands over the identities it vouches for, which step (2) settles
interrupted with their residue; a budget stop drains its pipelines before
the closure runs; and a promoting generation or an authorized publication
is completed wherever the closure finds one (`closure.md`,
`coordinator.md`). What is still refused, before any append and in the
sentence `closure::refuse_unclosable` keeps for the frozen recovery tests,
is in-flight work nothing vouches for: `step` vouches for nothing, and the
synchronous loop never leaves an attempt or a verification in flight.

## `pub const fn disposition(self) -> Disposition` › `Self::Integration => Disposition::Performed,`

"check the ceiling … then take a provisional integration reservation
and integrate exactly one", whole: the ceiling is `select`'s, the
`{pipeline, merge}` reservation is taken in `integrate` before any
effect, and the sequence itself — the exact-base decision under
`assert_publishable`, the fast `merge_prepared`, the compare-and-swap
and `task_merged` — is `super::integrate`'s, appending through the
same `RunJournal` the candidate sequence uses. A pre-append failure
cancels the reservation and leaves the candidate queued; a failure
after the first append leaves the fold-derived holding the append
created, which recovery resolves — an unresolved verification included:
its reservation converted at `merge_verification_started`, the open
transaction is what holds the pipeline entitlement from then on, and the
`Err` arm's cancellation is not reached (the review of `79ddbffb`
measured the reservation ledger at 0 there and read it as a release).

## `pub const fn disposition(self) -> Disposition` › `Self::DeferBackoff => Disposition::Performed,`

`Deferral::wait` sleeps the backoff and returns the event;
`TopologyRun::step` appends it. In that order — the event records
a wait that *elapsed*, so appending it first would put a claim in
the log a kill during the sleep would make false. A wait toward a
known reset is slept in slices by `Deferral::wait_toward`, and only
its last slice returns the event (`TopologyRun::back_off`).

## `pub const fn disposition(self) -> Disposition` › `Self::ReadyDispatch => Disposition::Performed,`

The branch reads "ceiling check, provisional dispatch
reservation, dispatch, run one attempt through the Runner and
settle". All four clauses, and every case of the last one: a
success through the candidate sequence, a retry, an escalation,
an outage deferral, a park, and a terminal failure. The last two
were refusals until `TaskFold::defers` and the question builder
existed, and both refusals went with their causes.

## `pub const fn disposition(self) -> Disposition` › `Self::ReadyRetry => Disposition::Performed,`

"{pipeline} reservation, next attempt in the retained
generation", whole: the reservation, `Worktree.Verify`, the
retry's `attempt_started`, the attempt itself and its
settlement. The attempt half is the ready-dispatch branch's
machinery, reached through the same `attempt` and `settle`.

## `pub const fn disposition(self) -> Disposition` › `Self::HardBlock => Disposition::Performed,`

`loop`'s "attached-terminal prompt or `wait_on_block` for open
questions". The channel decision is `interaction::answers_for`'s;
this branch asks whatever source it is handed. An answer to a
**verification-park** question is ingested here — PR8's
`question_answered`, which the fold routes to `AwaitingMerge` for an
answer and to a failed lineage for a decline — and, since PR9, an
answer to a repair-admission or attempt park too. Every origin goes
through `answer_for`: for a `HumanBinding` admission the answer must
name a frozen option and carries the one-off binding derived from it
(E2), any other origin records its option index, and a decline halts
or not by the run's seam. The `QuestionOrigin` the fold recorded
decides whether an override is derived, not whether the answer is
ingested.

## `pub const fn disposition(self) -> Disposition` › `Self::IngestAnswers => Disposition::Performed,`

**Performed since PR9**, which owns `question_answered`, `T-ANSWER`
and "AwaitingInput (limit | human_binding) -> Pending via validated
answer". Two readers of one path: `step` polls every open question
through the non-blocking `AnswerSource::poll` before it selects, so an
answer left in the run directory while the engine was away is ingested
ahead of any other branch; the hard block resolves (blocking) when
nothing else can move. Both go through `answer_for` and
`ingest_answer`, so what an answer means is decided once.

## `impl LoopBranch` › `pub const fn of(step: &Step) -> Option<Self> {`

The branch a selected [`Step`] belongs to.

One mapping, so "which branch is this" is never re-derived at a second
site — the two-rules-that-can-disagree shape this slice has paid for
repeatedly.

## `pub const fn of(step: &Step) -> Option<Self>` › `Step::Poisoned => None,`

Not a branch of the loop: the append-error protocol has already
ended the command. `select` returns it so that a poisoned fold
cannot be read as "no further transition, therefore end the run".

## `pub const fn of(step: &Step) -> Option<Self>` › `Step::Dispatch { .. } | Step::RepairDispatch { .. } => Some(Self::ReadyDispatch),`

A repair dispatch is the ready-dispatch branch reaching a Repair-origin
task: `eligibility_order` names "new ordinary dispatch" and no branch
for repairs, so the step maps to that branch, and the branch performs
it. `dispatch_kind` derives `Repair { root, source }` from the registry
entry's lineage and the `merge_rejected` that registered it, `dispatch`
materializes the source in the same call, and `attempt_started` records
what the materialization observed.

## `pub const fn of(step: &Step) -> Option<Self>` › `Step::BudgetExceeded(_) => None,`

A breach is recorded *by* the branch that asked, and every
asking branch is an admitting one; the ceiling is never consulted
outside one.

## `impl IntegrationJournal for IntegrationCx<'_, '_>` › `fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {`

The provisional integration reservation converts at the sequence's
first append, and the ledger it converts in is the one `EmitState`
borrows for the append-error protocol's cancellation — so the journal
forwards to it rather than the sequence holding a second borrow.

## `fn implementer_binding(`

The binding the candidate ran under, for `passes_for`'s self-review rule:
the task's validated override when one exists (E2 binds every later attempt
to it), else the frozen rung at the fold-derived rung position. The fold
moves a task's rung only at an escalation settlement and a task at
`AwaitingMerge` settles no further attempt, so that position is the
producing attempt's. The reviews of `3414dc58` found the ladder's *last*
rung passed here, which a candidate produced lower down never ran under —
so a primary reviewer equal to the real implementer was not swapped for
the alternative, and a model could be handed its own work to review.
`DESIGN.md` §26 verdict item 4 reruns "all recorded gates and review
passes", and the recorded passes were selected against this binding.

## `pub fn verification_body(`

Since PR11 phase 3 the verification is three pieces, so that the width-1
[`IntegrationCx::verify`] runs it inline and the coordinator's `verify` runs the
same body on a pipeline thread (the working record's R-T, R-V): the fold reads
([`VerificationJob::of`]: the registry entry, the candidate's recorded base, the
implementer binding), this body, which touches no fold and appends nothing, and
the mapping ([`verified`]). The order of the effects inside is today's
`judge_proposal`'s, unchanged.

The verification proper, every error typed so [`verified`]
can decide what each one means: the review diff, the plan, the input
classification, the review inputs, and the judge.

The input classification is `classify::unjudgeable_diff` — a review diff
no reviewer can judge (too large, opaque) — and the review-input policy's
answer for the proposed tree, read in the staging worktree. Either stands
in for the gates and reviewers as the judge's prior failure, and the
sequence parks the candidate `HumanRequired`. Without it the real
refusal escaped from `review::materialize_prompt` as an error, and a policy
that refused the tree still published. The attempt path's `diff_failure`
also checks a Test task's provenance; that is a judgement of the candidate
when it was produced, and the reviews of `916852c9` reproduced it rejecting
a Test candidate whose identical test another candidate had published
first, so the integration diff is not asked it.

## `impl Verification for IntegrationCx<'_, '_>` › `self.spend.record_reviews(key, &judgement.reviews);`

The ceiling's ledger, charged before the terminal is appended, exactly as
an attempt's reviews are charged in `settle`; `Spend::replay` rebuilds it
from the terminal's record. All three record-carrying terminals do carry
one: `merge_prepared` and `merge_rejected` inside their verification
record, and `merge_verification_unavailable` in its own `reviews`, so a
review that ended in a park or an outage is charged live *and* on replay
(`PR8-R2-SPEND-REPLAY`).

## `impl Verification for IntegrationCx<'_, '_>` › `Err(JudgeError::Runner(error)) => match error.fate {`

What a Runner error means is what the Runner established about the
process. `NeverStarted` is `invariants[INV-23]`'s mid-run
`RunnerSpawnFailure`: an observed infrastructure failure with a terminal
of its own (`transaction_fault_matrix[T-VERIFY].resume_action`); left to
`?` at `3414dc58`, it escaped after `merge_verification_started`, the
transaction stayed open, and every repeat bypassed the defer and park
limit. `Gone` — a gate process that started and the
Runner has since established gone — is an outage too, `Other` because it
is not a spawn failure. `Unresolved` is neither: the repair round settled
it as a spawn failure, and the reviews of `916852c9` reproduced a gate
still running in Docker beside a `Deferred` terminal that had released
both entitlements and removed the snapshot the container had mounted, then
a second sequence started beside it. A terminal authorizes cleanup and
readmission, so an error that leaves the process's liveness unknown ends
the command with the transaction open and no terminal appended, only the
record of what was charged (`merge_verification_charged`); the next
resume's census reclaims the container before recovery step (f) settles
the verification interrupted. A reviewer's Runner error reaches the
judgement through `run_review`, which reports it unavailable on the same
two fates and propagates the third.

## `impl Verification for IntegrationCx<'_, '_>` › `Err(JudgeError::Other(UpstrokeError::Git { message })) => Ok(Verified::Unavailable {`

Foreign Git state observed by the verification — a corrupt staging index
under the review-input reader, a proposal whose object cannot be read, a
snapshot whose destination could not be made or was not an empty
directory — is among the failures `decisions.repairs.not_repairs` says "at
integration terminate in merge_verification_unavailable with outcome
Deferred or Parked". Every Git command the verification issues runs before
or between its processes, never beside one, so the terminal is safe to
settle. At `916852c9` only a Runner's own error running a gate was an
outage, so these were excluded and the `?` propagated them as an
interruption.

A snapshot whose checkout Git could not make no longer reaches this arm.
Since #329 a failure after Git took the snapshot's destination over
refuses at once, resumably, as `UpstrokeError::RegistryRefused`, because a
prune deleting the snapshot's registration after the takeover leaves the
same end state, and that is registry state
(`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §7.3). That narrows
`not_repairs`' defer-then-park for a genuine checkout failure to a
resumable stop: `PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`
(P2), which needs the owner's disposition before G6.

A registry another process is half-way through writing never reaches this
arm either. Every manager access that enumerates or writes the registry is
a tolerant registry access (`workspace_manager::tolerant_registry_access`):
it is attempted again until its deadline, and a registration still in the
way then — another process's write that has not finished, a write a dead
process left torn, a registration nobody is writing — refuses as
`UpstrokeError::RegistryRefused`, which the last arm passes on, so the
command ends resumably, with the transaction open and nothing appended but
the record of the review passes the verification had charged before it, if
any (`merge_verification_charged`, which settles nothing), and a resume
settles the verification interrupted and verifies the candidate again under
a new sequence. A coordinator in a linked checkout of the same
repository was the process this mattered for
(`PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`): before #329 its
write in flight was foreign Git state here, the terminal spent one of the
candidate's deferrals, the one that reached `max_defers` parked the
candidate with an unblock question, and the other process finishing undid
none of it (the PR11 record's §13, round R8, `R8-CONC-1`). An attempt's
judgement meeting the same state is not mapped here: its Git error is the
pipeline's, and the command ends resumably.

What still reaches this arm from the registry's side is the second face of
`PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION` (P1,
open): a prune no engine process starts deletes a registration after the
add that made it returned, and every Git command in that checkout then
fails, `candidate_diff`'s included. A host agent's own prune is one starter
of it (`PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD`).

## `impl LoopBranch` › `pub fn owes(self, clause: &str) -> UpstrokeError {`

The refusal a branch returns for one clause it does not implement.

Distinct from [`Self::unimplemented`], which speaks for the whole
branch. This one names a single clause, so a branch that performs most
of itself can still refuse a case precisely — and the message says which
case rather than which branch, because "ready dispatch is not
implemented" would be false by the time this is reached.

### Errors

Always [`UpstrokeError::Refused`].

## `impl LoopBranch` › `#[allow(dead_code)]` (trailing)

never called at 610106b; see `PR7-NARROWED-SURFACE-19-UNCALLED` (§2)

## `impl LoopBranch` › `pub fn unimplemented(self) -> UpstrokeError {`

The refusal a not-yet-implemented branch returns.

### Errors

Always [`UpstrokeError::Refused`]; the value exists so the message is
written once.

## `pub struct RunSeams<'a> {`

---------------------------------------------------------------------------
The run
---------------------------------------------------------------------------

## `pub struct RunSeams<'a> {`

The seams one iteration of the loop needs, and nothing it owns.

Separate from [`TopologyRun`] because these are the *caller's* — a clock, a
sleeper, the hook bundle — while the run owns the fold, the log, the
ledgers and the locks. A driver that owned its clock could not be driven
deterministically by a test, which is the whole of what "with seams from the
start" means here.

## `pub struct RunSeams<'a>` › `pub manager: &'a WorkspaceManager,`

The execution root and its Git funnels. Every effect of the loop that is
not an append goes through it.

## `pub struct RunSeams<'a>` › `pub clock: &'a dyn TimeSource,`

Where a durable event's timestamp comes from.

## `pub struct RunSeams<'a>` › `pub sleeper: &'a dyn Sleeper,`

What the defer backoff sleeps on.

## `pub struct RunSeams<'a>` › `pub runner: &'a dyn crate::runner::Runner,`

The boundary every process of this run crosses.

## `pub struct RunSeams<'a>` › `pub adapters: &'a dyn crate::agent::AdapterSource,`

Where an agent name becomes an adapter.

## `pub struct RunSeams<'a>` › `pub paths: &'a crate::rundir::RunPaths,`

The run's directories.

## `pub struct RunSeams<'a>` › `pub plans: &'a dyn AttemptPlans,`

Where an attempt's plan and its review inputs are assembled. A seam
because building the worker's command materializes the permissions file
that defines the sandbox, and because a plan needs the run's config —
neither of which is in the log the fold replays.

## `pub struct RunSeams<'a>` › `pub reviews: &'a dyn ReviewPasses,`

Where a review pass is executed. `review::run_review`, behind its seam.

## `pub struct RunSeams<'a>` › `pub input_policy: &'a dyn ReviewInputPolicy,`

Whether the staged evidence is reviewable. `Workspace`'s policy, behind
its seam.

## `pub struct RunSeams<'a>` › `pub answers: &'a dyn crate::interaction::AnswerSource,`

Where an answer comes from at a hard block: a terminal prompt or a
`wait_on_block` wait, decided by `interaction::answers_for` and not
here.

## `pub struct RunSeams<'a>` › `pub ids: &'a dyn IdSource,`

Where a question's id comes from. A seam because a ULID minted inline
would append different bytes every run, and a park's whole point is
that the id survives to the resume that rematerializes it.

## `pub struct RunSeams<'a>` › `pub halts_run: bool,`

`decisions.run_end_policy`: whether a task's terminal failure halts the
run. Run configuration rather than an injection point, and here because
the settlement records it and the log is the only place it survives.

## `struct RunAs {`

Which attempt of which rung this is, and whether it has already been
announced.

The difference between the two branches that run an attempt. A dispatch is
**attempt one of its generation**, at the rung the log records, carrying the
task's accumulated brief, with nothing to resume, and it appends
`attempt_started` itself; a retry is the generation's next attempt, may
resume a session, and was already announced by `settle::retry` after the
worktree verified.

**Attempt one of its generation, not of a *fresh* one**, and the distinction
is the third false half of this comment rather than pedantry. `step`'s
`Admitted::Dispatch` arm builds one `RunAs` for both of its paths —
`dispatch_ready` when `continuing` is false and `continue_open` when it is
true — and the continuation runs over the `OpenNoAttempt` generation a
**prior process** opened with `task_dispatched` and recovery step (g)
recreated the worktree for. `Step::Dispatch`'s own doc says so in as many
words: "It is the same branch reaching the same attempt over ground that
already exists."

`Self::FIRST_ATTEMPT` is still right for it, and the corrected sentence is
what leaves a reader a reason to check that: `OpenNoAttempt` means the
generation exists and **no attempt has started in it**, so the continuation's
attempt is its first. A reader who believed "fresh generation" would conclude
the continuation never reaches this constructor and stop looking.
`PR7-R4-LOOP-005`, S5 round 4.

**This sentence said "always attempt one on rung zero" with an empty brief,
and both halves were falsified by the repairs that made them false.** The
rung half by `6d3fc6f`, which made this arm read `ladder_position` and added
a test asserting it dispatches at rung 1; the brief half by `136fcdb`, whose
commit message **quotes this exact sentence as false** and then left it
standing. `PR7-R3-RUNAS-DOC-FALSIFIED-BY-ITS-OWN-REPAIR`, and a doc class
sub-shape no insertion detector can see, because nothing moved.

## `struct RunAs` › `feedback: Vec<crate::events::Feedback>,`

What the attempts before this one failed on, oldest first. Empty for a
first dispatch, which has nothing to be told.

## `struct RunAs` › `attempt: AttemptNumber,`

Which attempt of the generation.

## `struct RunAs` › `rung: u32,`

Which rung of the frozen ladder.

## `struct RunAs` › `pool: Option<String>,`

The pool an attempt already announced was announced on: a retry's, as its
`attempt_started` recorded it. `prepare_attempt` plans an announced attempt
on this pool and chooses none of its own, so the plan and the event it
follows name one pool. A dispatch carries `None` here, which says nothing
about its pool: it is not announced yet, and `prepare_attempt` chooses its
pool with [`serving_pool`].

## `struct RunAs` › `resume_session: Option<SessionId>,`

The session this attempt resumes, if any.

## `struct RunAs` › `announced: bool,`

Whether `attempt_started` is already durable.

## `pub struct Brief {`

§11.4's accumulated brief, derived from the durable record.

"Failure feedback (gate log or `required_changes`) goes back to the *same
rung* … `attempts_per` exhausted → next rung, fresh session, **accumulated
feedback summary included**." The brief is what that sentence sends.

**Derived rather than accumulated, for the reason §15 states.** "One fold,
not two": the engine "appends an event and folds it back in through the same
function `resume` and `status` use … and it applies the event *as it will be
read back* rather than as constructed". [`Self::replay`] is that reader and
[`Self::record`] is the single step it is made of, so the live loop —
recording each settlement from the record it is appending, never from the
live `AttemptFailure` beside it — reaches the identical value a replay of
its own log does. The shape is [`super::select::Spend`]'s, and so is the
argument.

This was a `BTreeMap` the live path pushed to and `TopologyRun::resumed`
created empty. A crash after a gate failure therefore threw away the
diagnostic tail: the retry ran on attempt 1's prompt, spent a rung's
allowance to be told nothing, and could repeat the same defect. The
2026-08-26 frontier review of `75da796` raised it as finding 2; the durable
field it needed is authorised by
`decisions/2026-08-26-durable-retry-feedback.md`.

## `impl Brief` › `pub fn new() -> Self {`

Nothing recorded yet.

## `impl Brief` › `pub fn lines(&self, key: TaskKey) -> Vec<crate::events::Feedback> {`

What this task's earlier attempts failed on, oldest first.

## `impl Brief` › `pub fn record(&mut self, key: TaskKey, record: &AttemptRecord) {`

Add one settled attempt's line to its task's brief.

**Every judged failure adds one, whatever settlement it produced.** The
sentence is "failure feedback goes back to the same rung, **and an
escalation carries the accumulated feedback with it**", and an escalation
closes the generation — so the brief belongs to the *task*. Gating it on
a retained generation is what made every escalation and every sessionless
retry, which is every Copilot attempt (`DESIGN.md:452`), start from
nothing.

A record with no failure adds nothing: a successful attempt has no
feedback, and `detail` is `None` on an attempt nothing judged.

## `impl Brief` › `pub fn record_answer(`

A person's words on an answered question, read as the sequential fold
reads them (`events::RunState`'s `question_answered`; J2). Words that name
none of the question's options are an instruction from a person
(`human: true`). The next attempt's prompt quotes it with the legacy
precedence ("an instruction from a person, and it takes precedence"), and
its review is given it as a decision ([`Self::decisions`]). Four answers add
nothing: a chosen option (its text is canned), a spend approval, a decline,
and a record written before answers kept their words (`text` absent). For
that last one the words were never recorded, and none are invented.

The live loop calls it from the record it has just appended
(`ingest_answer`), and [`Self::replay`] from the same record in the log,
so recovery rebuilds the instruction from events alone.

## `impl Brief` › `pub fn decisions(&self, key: TaskKey) -> Vec<String> {`

The person's instructions in this task's brief, oldest first: the
`decisions` its review, and its integration verification's review, are
given (`AttemptJob::decisions`, `VerificationJob`). At the reviewed head the
entry handed every review an empty list, in both execution modes (J2).

## `impl Brief` › `pub fn replay(events: &[TopologyEvent]) -> Self {`

Every task's brief over a whole log, from two readings that the live
loop makes in the same way.

**For the attempts' feedback, `attempt_finished` only, which is exactly the
live loop's coverage.** Two events carry an [`AttemptRecord`] —
`attempt_finished` and `candidate_prepared` — and the driver calls
[`Self::record`] beside `Spend::record` at both of its own appends.
`candidate_prepared` is the *successful* settlement (INV-07), so its record
carries no failure and contributes nothing either way; walking it here would
add a duplicate only on the replay side. `attempt_interrupted` is
deliberately absent: nothing judged that attempt, the live path settles it
in recovery rather than through a settlement, and a line for it would be a
line replay invented.

**For the human instructions, `question_answered` (J2).** Each answer is
read through [`Self::record_answer`] against the question it answered,
which `observe::question_opened_by` finds in the event that opened it. The
live loop calls the same function on the record it has just appended
(`ingest_answer`), so the two readings cannot drift apart. These lines have
semantics of their own (`human: true`). Only words that name none of the
question's options become one, and the next prompt quotes it as an
instruction from a person, not as a failure. A chosen option, a spend
approval, a decline, and a record written before answers kept their words
add none.

## `struct Retained {`

What the retaining incarnation kept from the attempt it settled.

The tree a retry re-gates, and what that attempt failed on. Both are
process-local on purpose: `T-RETAINED` is "the retaining incarnation
proceeds to T-RETRY; a fresh process closes it in recovery", so only the
process that settled the attempt may continue it, and the fold's
`RetainedIdle { incarnation }` refuses any other.

## `struct Retained` › `tree: String,`

`Quiescence::HoldsTree`'s subject: the cumulative work the retry re-gates.

## `struct Produced<'a> {`

What one attempt produced, for the settlement that reads all three.

The counterpart to [`Judging`], one phase later: judging reads the
identities, the tree and the cheap rungs; settling reads the tree, the
worker's own report and the verdict. A bundle for the same reason — they
arrive together, are read together, and passing them singly put `settle` at
eight arguments.

## `struct Produced<'a>` › `capture: &'a super::attempt::Capture,`

The exact tree the attempt captured.

## `struct Produced<'a>` › `assessed: &'a super::attempt::Assessment,`

What the ladder's cheap rungs said, and the adapter's parse beside it.

## `struct Produced<'a>` › `judgement: &'a Judgement,`

What the gates and reviewers said.

## `pub enum Progress {`

What one iteration of the loop did.

A value rather than `()` so a **test** asserts on the branch that ran rather
than on the absence of an error, and so that a driving loop can tell "made
progress" from "waited" — the difference between a loop that is working and
one that is spinning.

**The sentence used to name `drive` as that loop's caller and `drive` does
not exist**. `grep -rn 'fn drive' --include='*.rs' src/ | grep -v '///'`
finds a hook-harness helper in `topology/effects.rs` and two test helpers —
`drive_into_the_kill` and `drive_a_report` — and no loop that consumes
`Progress`. The first draft added "and nothing in `src/engine/`", which the
command's own output contradicts: two of the three *are* under
`src/engine/`. `PR7-R6-ATT-008`. The doc-comment filter is the other half —
a needle quoted here would otherwise match its own quotation,
`48f2af7a:reviews/FINDINGS.md` §4. That is
verbatim the defect this module's own header exists because of — "six
independent readers all assumed the driver existed" — reproduced in the
justification for a type. `PR7-R3-CONTRACT-007`; confirmed against the tree
and corrected 2026-08-26. `step`'s callers in this slice are its tests; the
loop that consumes `Progress` in production is PR8's.

## `pub enum Progress` › `Settled {`

One attempt ran, was judged, and its settlement is **durable**.

The whole of the ready-dispatch branch: ceiling check, reservation,
dispatch, the attempt through the Runner, and the settlement append —
**which append that is depends on `accepted`**.

A rejected attempt ends at `attempt_finished`: `settle` builds the record,
asks the ladder for the next step, and emits the event `settle_failed`
shaped. An accepted attempt **never appends `attempt_finished`** — `settle`
takes the `promote_candidate` path before it reaches any of that, and the
branch ends at `candidate_prepared` followed by `task_candidate_created`.
`candidate_prepared` is the sole successful settlement
(`design/15_design_event_log_resume_run_layout.md`,
`design/26_design_merge_queue_protocol.md` §26), it carries the attempt
record itself, and `check_attempt_finished` refuses `Succeeded` outright, so
a reader reconstructing a successful attempt's durable record who goes
looking for an `attempt_finished` will not find one. `accepted` is the flag
that says which of the two sequences was written.

## `pub enum Progress` › `key: TaskKey,`

Whose attempt.

## `pub enum Progress` › `accepted: bool,`

Whether the verification ladder found nothing to reject.

## `pub enum Progress` › `spent_attempt: bool,`

Whether this settlement spent one of the rung's `attempts_per`, as
`ladder::spends_allowance` prices it. The input the **next** ladder
decision reads, which is why it is carried out of the branch rather
than derived again there.

## `pub enum Progress` › `GenerationClosed {`

A retained generation's worktree did not verify, so the generation
closed instead of retrying.

Not a failure of the task: `generation_closed{WorktreeMissing}` leaves
it dispatchable from a fresh generation, which is what the next
iteration selects.

## `pub enum Progress` › `key: TaskKey,`

Whose generation.

## `pub enum Progress` › `Integrated {`

One candidate published: `merge_prepared`, the compare-and-swap and
`task_merged` are durable, and every task in `satisfies` is `Merged`.

## `pub enum Progress` › `Rejected {`

One candidate rejected: `merge_rejected` is durable, its repair
registered, and the rejected task is `AwaitingRepair`. No repair was
dispatched — that is PR9's.

## `pub enum Progress` › `Unavailable {`

One verification could not be run: `merge_verification_unavailable` is
durable, deferred (the candidate waits for a wake) or `parked` (a
question is open and the task is `AwaitingInput`).

## `pub enum Progress` › `Answered {`

One verification-park question ingested: `question_answered` is
durable, and the candidate is back in the queue (`declined` false) or
its lineage has failed (`declined` true).

## `pub enum Progress` › `Asked {`

A spend approval was raised (`ask_to_approve_spend`): `question_raised` is
durable and the task waits for its answer.

## `pub enum Progress` › `Finished {`

The run ended: closure appended `run_finished` and terminal finalization
ran. Replaces `Blocked`, which PR9 returned when nobody answered the hard
block: since PR10 the hard block falls through to closure (record §3 R2), so
an unanswered question ends the run Parked rather than leaving it neither
running nor ended.

A further `step` is refused — `Step::Finished` does not cross the
checkpoint — with the outcome in the message.

## `pub enum Progress` › `outcome: RunOutcome,`

The outcome `run_finished` recorded.

## `pub enum Progress` › `closed: usize,`

How many open generations closure closed `RunEnding` on the way.

## `pub enum Progress` › `report_written: bool,`

Whether finalization wrote `report.json`, or found the file current by
digest.

## `pub enum Progress` › `execution_root_removed: bool,`

Whether the emptied execution root was pruned (R18).

## `pub enum Progress` › `Waited {`

The defer backoff elapsed and `defer_wait_elapsed` is durable.

## `pub enum Progress` › `waited_ms: u64,`

How long this round slept.

## `pub enum Progress` › `round: u32,`

Which wait it was.

## `pub enum Progress` › `Waiting {`

One slice of a wait toward a known reset was slept, and the wait's
target, two minutes past the reset, is still ahead. Nothing was
appended: the wait is recorded once, by the
`defer_wait_elapsed` of the slice that reaches it (`Waited`). See
`back_off`.

## `pub enum Progress` › `slept_ms: u64,`

How long this slice slept, at most ten minutes.

## `pub enum Progress` › `until_unix: u64,`

The Unix second the wait ends: two minutes past the reset.

## `pub enum Progress` › `BudgetExceeded,`

A ceiling refused the next spawn and `budget_exceeded` is durable.

`loop`: a breach "appends `budget_exceeded` before any effect and
**proceeds to closure**" — the next iteration selects `Closure` and
[`TopologyRun::close_run`] ends the run `BudgetExceeded`. The append and
the closure are deliberately two iterations: the record of the breach is
durable either way, which is what makes a closure that fails diagnosable.

## `pub struct TopologyRun {`

`TopologyRun` — the schema-4 run, driven.

Owns exactly what a run owns: the fold, the append handle, the two locks
(inside [`RunHandle`]), the permit broker, and the ceiling it was
configured with. Everything else is a seam.

**It owns the broker**, [`PermitBroker`] (`permits.rs`, since PR11): the
provisional-reservation ledger (R13) and the invocation ledger with its slot
table (R4, R3), which the width-1 run holds as the one authority for all
three. `TopologyRun::resumed` builds it empty, as `crash_reconstruction`
requires, with the slot limits defaulted to the recorded `max_parallel`;
[`Self::attempt`], [`Self::integrate`], [`Self::with_journal`] and
[`Self::emit`] split it into its two ledgers with `PermitBroker::halves`,
because `EmitState` — and the frozen recovery module's `EmitContext` — carry
the two separately. Its `balances()` has to be true at process end, and that
is the claim the field carries.

Before PR11 this field was `slots: SlotAssertion` beside `reservations` and
`invocations`, and an earlier revision of this paragraph denied the slot
assertion existed at all (`PR7-R3-CONTRACT-006`, corrected 2026-08-26); the
denial is why the ownership is named here rather than cited by line.

## `pub struct TopologyRun` › `stopped: Option<String>,`

Why this process's run is stopped, if it is (follow-up B, repair round 6, I2-1).
The topology coordinator sets it when a registry access's wait inside a
transition ends with an interrupt recorded — a shutdown the wait answered, or an
error that ends the command — and clears it when the coordinator is gone. While
it is set the run's emitter refuses every append and the coordinator's effect
hooks refuse every effect, so the transition that waited publishes, appends and
spawns nothing further. The coordinator's `finish` takes it for one offer, the
record of the passes a verification charged, and puts it back
(`record_charged_past_the_stop`). The width-1 run never sets it: its waits sleep.

## `impl TopologyRun` › `pub(super) fn stop(&mut self, why: String) {`

Stop the run, keeping the first reason.

## `impl TopologyRun` › `pub(super) fn reopen(&mut self) {`

Clear the stop: the coordinator that set it is gone (`run_concurrently`).

## `impl TopologyRun` › `pub(super) fn stopped(&self) -> Option<&str> {`

The stop's reason, while there is one: what the emitter refuses with, and what
the coordinator's effect hooks read.

## `pub struct TopologyRun` › `brief: Brief,`

§11.4's accumulated brief, per task, oldest first.

**Separate from [`Retained`] because the brief outlives the retained
generation.** §11.4 is "failure feedback goes back to the same rung, and
an escalation carries the accumulated feedback with it" — so it belongs
to the *task*, not to a generation. Holding it inside `Retained` meant it
existed only for `AttemptSettlement::Retained`, which `settle::retry`
produces only for a resumable same-rung retry **with** a session. Every
escalation and every sessionless retry — which is every Copilot attempt,
`DESIGN.md:452` — therefore ran on attempt 1's prompt.

**Durable, and derived from the log.** This field said schema 4's wire
could not carry it and that a resume therefore restarted the brief empty
— true when written, and the defect the 2026-08-26 frontier review of
`75da796` raised as finding 2. [`crate::events::FailureRecord::detail`]
now carries what §11.4 sends, and [`Brief`] derives the whole map from
the log by the same step the live loop applies.
`PR7-FEEDBACK-NOT-DURABLE-IN-SCHEMA-4` in `48f2af7a:reviews/FINDINGS.md` §2 is
closed by that field, authorised as Class C in
`decisions/2026-08-26-durable-retry-feedback.md`.

## `pub struct TopologyRun` › `exhausted_pools: BTreeMap<String, Option<String>>,`

The pools this run has written `pool_exhausted` for, each with the reset
it recorded, as the sequential engine's `exhausted_pools` holds them. A
settled attempt that proves a pool serving again retires it
(`capacity::retire_served_pools`). What a resume starts it from is the
`let exhausted_pools` section of `resumed`, below.

A pool in this map is *held exhausted*, and that is all the word means: a
signal put it here and no attempt it served has taken it out. It is the only
thing [`serving_pool`] reads to decide which of an agent's pools a new
attempt binds. No estimate, no spend and no configuration is consulted.

## `impl TopologyRun` › `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {`

Take over a run a completed recovery handed back.

`run_recovery_order` returns the handle beside its summary; this is the
caller that consumes it. Before the handle existed, the order dropped
the log, the fold and both locks, and there was nothing for this
function to take.

## `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {` › `committed_first_line_sha256: Some(handle.committed_first_line_sha256.clone()),`

The digest recovery verified, not `None`. A loop that dropped it
would make its own appends unable to report a creator
disposition, while recovery's emitter — over the same run —
could.

## `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {` › `let spend = Spend::replay(&handle.events);`

Read before the handle moves into the struct below it.

## `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {` › `let brief = Brief::replay(&handle.events);`

**The log's brief, not an empty map.** Same reader, same reason as
`spend`: §11.4's feedback is on the durable record now, so a resumed
run tells the next worker what the attempts before the crash failed
on rather than handing it attempt 1's prompt.

## `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {` › `let exhausted_pools = crate::capacity::exhausted_pools_of(&handle.events);`

**The log's exhausted pools, not an empty map.** The legacy resume
starts its `exhausted_pools` from `capacity::observe`. This is the same
memory read from a schema-4 log: each pool a `pool_exhausted` recorded,
at its reset, minus those a later settled or promoted attempt proved
serving. Built empty, a resumed run wrote `pool_exhausted` again for a
limit its log had already recorded. A log that ends with a
`pool_exhausted` and no settlement after it, which is where
`settle_failure`'s ordering can stop, resumes with that pool held at that
reset.

## `pub fn resumed(handle: RunHandle, inputs: FrozenInputs, ceiling: Ceiling) -> Self {` › `spend,`

**The log's spend, not a fresh counter.** `Spend::replay` is
documented as the reader "a resumed process rebuilds this with",
and until this line it had **no production caller** — every
restart started the run's ceiling again at zero, so a run that had
spent its budget resumed with the whole of it back.

Third occurrence of the §4 class, and the one that re-scoped it:
`C2` witnessed `Spend::replay`'s accumulation and its live-vs-
replay parity, and nothing witnessed the *read*. The class was
filed as "a fold field's witness proves the accumulation and not
the read" and `Spend` is not literally a fold field — it behaves
as one, and the narrow name is what let this through.

## `impl TopologyRun` › `pub fn commitment_digest(&self) -> Option<&str> {`

The digest this run's appends prove their committed first line against.

`establish_stable_prefix` skips the check entirely when this is `None` —
`if let Some(expected)` — so a loop that lost it would reopen after an
append error and accept a first line the commit record does not name.
That is `PR31-CONTRACT-006`, and the answer is `EMIT-002`'s: the handle
carries the digest recovery verified and this is where it lands.

## `impl TopologyRun` › `pub fn holds_entitlement(&mut self) -> bool {`

Whether this run is still holding a pipeline entitlement.

The `Reservations` counterpart of [`Self::invocations_balance`], and it
exists for the same reason: `permits.protocol` is "registered exactly
once, settled exactly once", and a claim about a ledger is checkable
only if something can ask the ledger.

**A step that refused must leave nothing held.** Three catalogue entries
— `PR7-PIPELINE-014`, `PR7-SELECT-024`, `PR7-SELECT-033` — take an
entitlement before the step that can refuse and leak it on the refusing
path, and all three were green because no test asked this question.

## `pub fn holds_entitlement(&mut self) -> bool` › `self.broker.halves().0.cancel_any()`

`cancel_any` reports whether there was one *and* releases it, which
is exactly right here: the run is being inspected after the step it
was supposed to have released on, and leaving it held would make the
next assertion in the same test read a stale ledger.

## `impl TopologyRun` › `pub fn invocations_balance(&self) -> bool {`

Whether every Runner process this run registered was also settled.

R4's "registered and settled exactly once", as a question a test can
ask. It is the ledger's own answer; nothing here re-derives it.

## `impl TopologyRun` › `pub const fn spend(&self) -> &Spend {`

What this process believes the run has spent.

Paired with `Spend::replay` over the same log, this is the parity a
resumed run depends on.

## `impl TopologyRun` › `pub fn fold(&self) -> &TopologyFold {`

The fold this run derives every decision from.

## `impl TopologyRun` › `pub fn warnings(&self) -> &[String] {`

Warnings accumulated across the run, in order.

## `impl TopologyRun` › `#[allow(dead_code)]` (trailing)

never called at 610106b; see `PR7-NARROWED-SURFACE-19-UNCALLED` (§2)

## `impl TopologyRun` › `pub fn entitlements_held(&self) -> u32 {`

How many pipeline entitlements this run currently holds.

Exposed so a test can assert the provisional ledger is balanced after a
branch that refused partway. At `max_parallel = 1` a single leaked
entitlement is a full pipeline, and nothing is ever selected again.

## `impl TopologyRun` › `pub const fn reservations_cancelled(&self) -> u32 {`

How many provisional reservations this run cancelled.

Exposed so a test can tell a reservation that converted at its append
from one the failure path cancelled: the review of `79ddbffb` read the
empty ledger after an unresolved verification as a release, and the count
is what says it was a conversion.

## `impl TopologyRun` › `pub fn defer_round(&self) -> u32 {`

Which wait the defer backoff is on.

## `impl TopologyRun` › `#[allow(dead_code)]` (trailing)

never called at 610106b; see `PR7-NARROWED-SURFACE-19-UNCALLED` (§2)

## `impl TopologyRun` › `pub fn step(`

One iteration of `decisions.sequential_substrate.loop`.

**Select, checkpoint, then act — and the order is the guarantee.**
`select` appends nothing and performs nothing; `checkpoint` refuses on a
value nothing has acted on, so `checkpoint_refusals`' "before any
append" holds by construction rather than by this function remembering
to check early enough.

**Answers first.** Before selecting, `ingest_answers` polls every open
question through the non-blocking half of the answer source; the first
answer found is ingested and the step ends there (`Progress::Answered`),
so an answer a person left while the engine was away moves the run
before any other branch spends anything.

**Every step runs inside the run lock's cleanup scope.** A Unix reaper
reads its cleanup-lease paths from the thread-local scope when it is
spawned, and a reaper spawned with none active holds no lease: the next
coordinator's exclusive probe (R28, `INV-18.recovery`) then finds nothing
to refuse on while that reaper still reclaims a gate's process group. The
v0.1 coordinator enters the scope beside its lock; this loop's attempt
path never had, and the integration path routed its gates and reviewers
through the same omission — the cover review of `8a5f59e8` measured a
real reaper at `ReaperStarted` with the run's hold absent
(`PR8-R4-CLEANUP-LEASE`). The scope is entered at the top of the step and
dropped with it, on the thread that drives the step, which is what a
thread-local registration needs.

**The degenerate schedule (PR11 phase 3).** Every branch is a function the
coordinator (`coordinator.md`) calls too — selection through [`Self::admitted`],
the budget stop, the backoff, the dispatch and first-attempt start
([`begin_dispatch`]), the retry start ([`begin_retry`]), the
settlement ([`settle_judged`]), the integration's steps around the frozen
`integrate()`, the hard block and the closure — and the attempt between its
start and its settlement is [`attempt_body`], which `step` runs inline
([`Self::judge_inline`]) with its own hooks on its own thread, where the
coordinator spawns it. The same effect functions run in the same order as
before the split, so every kill point and hook test keeps its meaning, and the
frozen `recover/tests.rs`, which drives this function, is unchanged; the
coordinator's `a_chain_plan_projects_identically_at_widths_three_and_one`
drives it too, as the width-1 side of its comparison.

**The dispatch, the retry start, the settlement, the hard block and the run-end
closure are generic over their [`Operator`]** (follow-up B, repair rounds 3 and 6,
R1 and I2-2). `step` runs each through [`Stepping`], over its own run, seams and
hooks, and the coordinator runs the same function with itself as the operator.
`run::tests::both_drivers_run_each_transition_through_the_one_generic_function`
reads every call of each of the five in both drivers and checks its operator;
`coordinator::tests::every_append_of_the_width_one_step_a_retrys_settlement_included_folds_through_the_callers_hooks`
checks it in behaviour, for every append `step` makes.
A transition holds no borrow of the run across a manager call: it takes the run
for each of its own steps and lends the operator's registry hooks to the
manager, so that on the coordinator a registry access's waits answer its
messages. Under `step` those hooks are its own, whose waits sleep, as before
(`coordinator::tests::the_width_one_step_runs_the_same_transitions_and_its_access_waits_by_sleeping`).


### Errors

The checkpoint refusals — integration, run end, and a poisoned fold —
each of which ends the command. Otherwise whatever the branch returns,
or [`LoopBranch::unimplemented`] for a branch this build has not
written, which performs nothing and appends nothing.

## `impl TopologyRun` › `fn integrate(`

A width-1 integration through the frozen `integrate()`. When it returns an error, the passes
`IntegrationCx` kept are recorded first (`record_charged`), so a verification's own error, an
unresolved reviewer, or a refused repair registration after a judged rejection no longer leaves them
charged in memory only; then `integration_settled` runs as before. A width-1 step holds no stored
interrupt, so a failed record append simply becomes the step's error, and the verification's error is
kept as a warning (`superseded`).

## `impl TopologyRun` › `pub(super) fn admitted(&self) -> Result<Admitted, UpstrokeError> {`

`select` then `checkpoint`, over the fold, the ceiling and the settled spend:
the one call of each in this file (`run::tests::the_loop_selects_through_one_function`),
and the only way the coordinator selects too. A selection is never cached: the
coordinator asks again after every message it applies, because the fold's
append checks do not re-check admission (INV-21).

One hold of the run's own follows the checkpoint (J1): a fresh dispatch whose
spend [`Self::spend_unapproved`] says needs a person's approval is
`Admitted::ApproveSpend` instead. Because both drivers act on this one value,
neither can dispatch that attempt unapproved.

## `impl TopologyRun` › `pub fn with_spend_approval(mut self, threshold: Option<f64>) -> Self {`

The run, with `ask_before.frontier_escalation_over_usd` as the threshold at
which an escalation onto a frontier rung waits for a person (DESIGN §12). The
entry sets it from the run's config, and a resume from today's config, as the
sequential resume reads `ask_before` from today's analysis. At the reviewed
head nothing supplied it, so a configured approval never asked (regression
review #1, J1).

## `impl TopologyRun` › `pub fn with_notifiers(mut self, notifiers: Vec<&'static dyn Notifier>) -> Self {`

The run, with the notifiers its emitters announce each newly opened question
to (`RunEmitter`'s `notifiers`). The entry builds them from `[interaction]
notify`, a fresh run from its config and a resume from today's. `resumed`
starts with none, so a run nobody configured announces nothing.

## `impl TopologyRun` › `fn spend_unapproved(&self, key: TaskKey) -> Result<bool, UpstrokeError> {`

The sequential engine's `should_approve_spend`: the task's rung is a frontier
one its ladder reached from a cheaper rung, the run's reported spend has
reached the threshold, and (added here) no attempt has run on that rung yet
and no answer since the escalation approved it. It is asked before the
dispatch rather than at the settlement. A process that ended between the
escalation and the question therefore still asks on resume, and an approval
that landed before a crash is still honoured after it. A one-off human binding
has no ladder to escalate, so it is never held.

## `impl TopologyRun` › `fn spend_approved(&self, key: TaskKey, rung: u32) -> bool {`

The approval is read from the log, not from process memory. The answer must
be `answered` with the approve option, option 0 (`approves`), to an
`ApproveSpend` question raised for the task after its last escalation onto
`rung`. The fold gives a spend question's options no meaning of its own, so
any other record approves nothing, and the hold asks again (root's J1
audit). Each escalation resets it, so each needs its own approval.

## `impl TopologyRun` › `pub(super) fn ask_to_approve_spend(`

Append `question_raised` for the held escalation, worded by
`coordinator::spend_question_context` and offering
`topology_question_options(ApproveSpend)`. The fold parks the task
(`AwaitingInput`) and other tasks go on. An answer of its approve option
returns the task to dispatch. Its decline option, or a decline, fails the
task's lineage under the halt policy (`answer_for`). Under `interaction =
never` the run ends parked on the question.

## `impl TopologyRun` › `fn spend_question(`

The approval question for `key`'s escalation onto its frontier rung, in the
sequential engine's words (`spend_question_context`) and with its options: its
frozen form, whose context `spend_approval_context` words from the handle's fold
and log and the run's ledger total. The context is built before the question's id
is drawn, so a refusal draws none. Until J16 it built a `ParkSubject`, computing
an attempt count and rungs spent that the spend question never printed.

## `fn spend_approval_context(`

The approval's context: the subject is a `coordinator::SpendSubject` from the
registry entry (display id, title and acceptance), `onto` is the tier of the
rung the fold has the task on, and the reported spend is the run's ledger total,
a floor when [`spend_is_a_floor`] says so. A free function over the fold and the
log, so the guard words an approval from a replayed log without a run handle
(K5). A task the registry or the fold does not hold is refused, as before.

## `fn spend_is_a_floor(`

Whether the run's reported spend is a floor rather than a total, answered by the
run's own report: `RunReport::from_topology(..).total_is_floor()`. So the
approval and the report share one treatment of unknown spend (K5, regular review
4, finding 5; first bad `e8ab8838`, J1's repair): an attempt or a review pass
that reported no cost, an interrupted attempt (J12), an interrupted integration
verification (K4), and unknown spend no task carries. The report is projected
once per approval question, which is rare: an escalation onto a frontier rung
over the threshold.

Until K5 this scanned `attempt_finished` and `candidate_prepared` records and the
integration passes itself, and ignored `attempt_interrupted`. After a worker ran
and its coordinator died, resume settled the attempt interrupted, and a later
priced failure that escalated onto the frontier asked for approval with "Reported
spend so far: $0.0100. This is what the run has already cost…" and no floor
warning (the reviewer's focused guard), while the report of the same log said
its total was a floor.

## `impl TopologyRun` › `pub(super) fn offer_amendment(`

The `plan_amended` record a resume was handed, offered before the run's first
step (`entry`'s `drive`), with the `run_started` record of the log it was
composed from (`composed_from`) and the registry entries it was composed over
(`composed_over`): the entry of each task the offer edits as the offer read
it, in order of first mention. It appends the record unchanged through
[`Self::emit`], the run's one append funnel, whose [`emit`] asks the fold
first, and holds the run lock's cleanup scope for the append, as `step` does.

It refuses in this order, and each refusal appends nothing and dispatches
nothing:

1. **Another log.** A `composed_from` that is not the `run_started` record
   this run's fold replayed. An amendment's edits name tasks by their keys,
   and the fold holds a log's registry to the digest its `run_started`
   records, so one start record means one registry.
2. **The entry as read.** Then, entry by entry in the order the offer read
   them, a key at which the log's registry entry is not equal to the one
   read. The message begins
   `this resume's amendment was composed over a task this log does not hold as the offer read it: task {key}'s recorded entry differs`;
   it names the key and holds no stored text. A key the log has not
   registered is not refused here: it is left to the fold.
3. **The fold.** The fold's own refusal at the append.

After registration an entry changes only in its four text values
(`amend_text`), so a difference in any other field is another task. The
check refuses any difference, in those four as in the rest.
Two histories whose entries at a key are equal in every recorded field are one task to this check.

The comparison and the emit are one function under the run's locks, with
nothing appended between them, so the comparison is a guard, not a check
before an act.
No test places another resume between this resume's start and its lock, because a resume that meets a held lock is refused, not queued.
The comparison is under the lock because of what it reads: `self.handle.fold`, which exists only after recovery.

Any of the three ends the resume with `run_resumed` standing, nothing
appended for the amendment and nothing dispatched. Where `composed_from` or
`composed_over` is `None` its check is not made, and the record is offered as
before: only code inside the crate can hand one so.

So a refusal is one of the call's two or the fold's own text, and appends
nothing. The call's two refusals judge no edit and probe nothing: they ask
whether the record was composed from this log and over the tasks it still
holds as read. What the fold admits is appended, and what it refuses ends the
resume. The append ends in `?`, as every driver append does, which keeps the
append census whole (`tests::every_driver_append_propagates_its_error`).

## `impl TopologyRun` › `pub(super) fn exceed_budget(`

`loop`: "a breach appends `budget_exceeded` before any effect".
The append is the whole of this arm — there is no effect after it
to be before.

## `impl TopologyRun` › `pub(super) fn back_off(`

"sleep the defer backoff and append `defer_wait_elapsed`" — in
that order, and `Deferral::wait` owns it. The sleep is first
because the event records a wait that *elapsed*: appending it
first would put a claim in the log that a kill during the sleep
would make false. The coordinator takes this arm only when no pipeline
is live (R-AB), so a `defer_wait_elapsed` is never placed among in-flight
settlements.

**A known reset is waited out, not backed off.** When a deferred task's
limit named a reset ([`Self::awaited_reset`]), the run waits until two
minutes past the earliest one, in slices of at most ten minutes
(`Deferral::wait_toward`). The doubling backoff would otherwise wake the
task after a minute, run it into the same limit, and spend one of its
`max_defers` on each wake, long before a five-hour window clears. Each
slice that leaves the target ahead appends nothing and answers
`Progress::Waiting`. The next step selects again, so an answer, a task made
ready or the end of the run comes before the next slice, and a later
`Backoff` continues the same wait. The slice that reaches the target
appends its `defer_wait_elapsed`, for the whole wait, in the order and form
the plain backoff appends one ([`Self::wait_elapsed`]), and answers
`Progress::Waited`.

**The choice is handed the plans.** `back_off` passes `seams.plans` to
[`Self::awaited_reset`], which it did not before a worker's rate limit failed
over (`settle_failure`). A task such a limit deferred is now one whose agent
had no other pool left, and its next attempt can run on whichever of that
agent's pools comes back first. Only the plans list those pools
(`AttemptPlans::pools_for`). The choice used to read the one pool the task's
last attempt ran on, which is the pool that refused last and not the one that
resets first. With `claude-max` held until 05:30 and `claude-max-2`, the last
to refuse, until 07:00, the run slept from 03:00 to 07:02 and left idle for
an hour and a half a pool that could have served at 05:32
(`tests::with_every_pool_of_the_agent_exhausted_the_run_waits_for_the_earliest_reset_among_them`).
The wait itself, its slices, its margin, its one line and its record, did not
change.

**A held wait is continued before any reset is chosen.** The arm first
asks the deferral for the target of the wait it holds
(`Deferral::held_until`). With one held, it sleeps the next slice toward
that target and does not call [`Self::awaited_reset`] at all. Only with no
wait held does it choose: if [`Self::awaited_reset`] picks a reset, a wait
toward it starts, and if it picks none, the arm is the plain backoff
below. The order matters because the clock moves while the wait is
slept. Fifteen ten-minute slices from 03:00 bring it to 05:30, the reset
itself, and `interaction::reset_wait_until` waits only for a reset still
ahead. When the arm chose before every slice, that choice found nothing
at 05:30. The arm then slept the plain backoff's minute, recorded 60,000
ms after 9,060 seconds of sleep, and woke the task at 05:31, before the
05:32 it had announced (`PR390-HELD-RESET-LOSES-MARGIN`). Continued, the wait runs through its
two-minute margin, and its `defer_wait_elapsed` records every slice
(`Deferral::wait_toward`'s `Elapsed`).

The run says once that it is waiting, when the wait starts
([`Self::announce_reset_wait`]). A step that continues a held wait
chooses nothing and says nothing.

With no wait held and no known reset in range, the arm is the plain
backoff, unchanged. That covers a limit naming a reset more than
`interaction::RESET_WAIT_BOUND` ahead (the weekly one, usually), a pool
exhausted with no reset recorded, a recorded reset that does not read as
a date ([`unix_seconds_of`]), an earliest recorded reset the clock had
already passed, two-minute margin and all, when the back-off began (one
still inside its margin is waited out to the margin's end,
[`Self::awaited_reset`]), a worker's limit one of whose agent's pools has
been freed since it deferred the task, and a deferred queue verification,
which names no pool. A reset the clock passes during a held
wait is not one of these: that wait is continued to its target.

## `impl TopologyRun` › `fn wait_elapsed(`

Append a wait's `defer_wait_elapsed` and answer `Progress::Waited`. Both of
`back_off`'s waits end here, so the record of a wait that elapsed has one
shape whichever wait it was.

## `impl TopologyRun` › `fn awaited_reset(&self, now_unix: u64, plans: &dyn AttemptPlans) -> Option<AwaitedReset> {`

The reset a back-off starts a wait toward. It is asked only when the
deferral holds no wait (`Deferral::held_until`), so a held wait is never
chosen again, and a reset that has fallen behind the clock during the
wait cannot end it early. It chooses from the log, the plans and the run's
memory of exhausted pools:

1. each task the fold holds `Deferred`, and the resets that task waits on
   ([`Self::resets_awaited_by`]). A spent reset ([`spent_resets`]) is not
   among them, and neither is a reset at or behind the clock for a task
   whose limit cannot fail over;
2. the earliest of all those resets, which decides the wait:

| The earliest reset | Its margin | Answer |
|---|---|---|
| at or behind the clock | passed too | `None`: the plain backoff's minute |
| at or behind the clock | not passed | two minutes past that reset, for its pool |
| ahead of the clock | | `interaction::reset_wait_until`'s target, or `None` |

- **passed, and its margin too.** If the clock is at or past both the
  earliest reset and the two minutes after it
  (`interaction::RESET_WAIT_MARGIN`), there is no wait and it answers
  `None`. That pool can serve now ([`serving_pool`] serves a held pool from
  its reset plus the margin), so `back_off` takes the plain backoff's minute
  and the task wakes onto it.
- **passed, its margin not.** If the clock is at or past the earliest reset
  but short of the two minutes after it, the wait runs to two minutes past
  that reset, under two minutes, for that pool.
- **ahead.** Otherwise every reset is ahead of the clock, and the wait is for
  the earliest one ahead by at most `interaction::RESET_WAIT_BOUND`, the one
  `interaction::reset_wait_until` waits for. With none within the bound it
  answers `None`.

The two rows for a passed reset hold only for a worker's limit on an agent
with more than one pool: only there can a passed reset be another pool's
than the one that refused, waiting while that refusal's own pool is held.
For one pool, or a reviewer's limit, `resets_awaited_by` drops a reset at or
behind the clock, so only the third row is asked, as before the failover. An
agent with one pool whose limit names `resets 3am (UTC)` at 03:00:00 backs
off the plain minute, as it did then
(`tests::with_one_pool_a_reset_at_the_clock_backs_off_as_before`,
`tests::a_reviewers_limit_whose_pool_resets_at_the_clock_backs_off_as_before`).

A spent reset is left out for the reason it is left out of `serving_pool`'s
input: the pool refused past it, so it says nothing about when the pool
serves again. Waited for, the passed rows would wake the task onto that pool
again and again. With `spare` refusing again at 03:01 past its 02:59 reset,
the wait runs to 05:32 for `primary`
(`tests::a_reset_its_pool_has_refused_past_is_spent_and_the_wait_runs_to_the_other_pools_reset`),
and with `primary` refusing again at 03:03 past its 03:01 reset, to 05:32 for
`spare`
(`tests::a_pool_that_refuses_again_past_its_reset_with_none_readable_is_not_served_from_that_reset`).

A pool's reset plus the margin is when it can serve again, so the earliest
reset is also the earliest a pool comes back, passed or not. The two cases
for a passed reset are decided here, before `interaction::reset_wait_until`
is asked, because that rule waits only for a reset still ahead. Asked alone,
it dropped a held pool whose reset had passed and waited for a later pool's.
With `claude-max` reset at 03:01 and `claude-max-2` refusing until 07:00, a
back-off at 03:05 slept to 07:02, though `claude-max` could serve from 03:03
(`tests::a_held_pool_whose_reset_and_margin_have_passed_takes_the_ordinary_back_off`).
With `primary` reset at 02:59 and `spare` refusing until 05:30, a back-off at
03:00 slept to 05:32, though `primary` could serve from 03:01
(`tests::a_held_pool_whose_reset_passed_inside_the_margin_is_waited_for_only_to_two_minutes_past_it`).

The pool and reset text come back with the target, for the line
[`Self::announce_reset_wait`] prints. They are those of the pool whose reset
was chosen, which for a worker's limit need not be the pool that refused
last. A pool a later attempt proved serving is no longer in
`exhausted_pools`, so its old reset is not waited for.

`plans` is new with the worker's failover: the signature was
`fn awaited_reset(&self, now_unix: u64) -> Option<AwaitedReset>`, and the
choice read one pool for each task, the one its last attempt's failure
named. [`Self::resets_awaited_by`] says what it reads now and why.

## `impl TopologyRun` › `fn resets_awaited_by(`

The recorded resets one task's deferral waits on, each as Unix seconds with
its pool and its text. `None` when the task is not `Deferred`, when its last
`attempt_finished` ([`last_settled_record`]) is not a rate limit, or when a
pool it would run on is free.

Which pools those are depends on who was limited:

- **A worker's limit: every pool of the agent.** The candidates are the
  pools the plans list (`AttemptPlans::pools_for`) for the agent of the
  binding the task's next attempt runs under (`fold.rung_binding` at the
  task's rung). They are the candidates [`serving_pool`] chooses among when
  the task wakes, so the two agree about where it can run. A worker's limit
  defers only when it could not fail over (`settle_failure`), which leaves
  every one of them held, and the task can run again as soon as any one
  resets. So it waits on all their resets, and the earliest is the one
  `awaited_reset` takes.
- **A reviewer's limit: the reviewer's pool.** `capacity::limited_pool`
  names it, and the capacity evidence fold reads it through the same
  function. A reviewer runs on its agent's first pool whatever is held, so
  no other pool's reset helps it. This is the pool `awaited_reset` read for
  every limit before.

If any candidate is not in `exhausted_pools`, the task waits on no reset. A
pool a later attempt proved serving, for another task perhaps, can take this
one at its next wake. When no other task waits on a reset, the plain
backoff's minute gets it there. Waiting out the reset of a pool it no longer
needs would only hold it back.

Of the held candidates, one with no reset recorded gives none, and so does
one whose reset does not read as a date ([`unix_seconds_of`]), such as a
reset on a day its month lacks. So does one whose reset is in `spent`
([`spent_resets`], read once by `awaited_reset` for every task).

When the limit cannot fail over, a worker's on an agent with one pool or a
reviewer's, a reset at or behind `now_unix` gives none too. Only a limit that
fails over can leave a passed reset on another pool than the one that
refused, so only there does `awaited_reset` wait out its margin; for the
rest it asks `interaction::reset_wait_until` alone, as before the failover.

`spent` and `now_unix` are new with the spent rule: the signature was
`fn resets_awaited_by(&self, key: TaskKey, plans: &dyn AttemptPlans)`.

## `impl TopologyRun` › `fn held_unspent(&self) -> BTreeMap<String, Option<String>> {`

`exhausted_pools` with each spent reset ([`spent_resets`], read from
`self.handle.events`) read as no reset. It is the held map
`prepare_attempt` gives [`serving_pool`], so a pool whose reset is spent is
held with no known reset: it serves only when no pool is free and no other
held pool's reset and margin have passed, as a pool whose limit named no
reset does. `exhausted_pools` itself keeps the reset, so the failover and
`capacity::pool_exhausted_to_record` see the pool held as before.

## `impl TopologyRun` › `fn announce_reset_wait(&self, awaited: &AwaitedReset, now_unix: u64) {`

Hand each notifier [`interaction::reset_wait_line`] once, for the wait
from now to the target. The CLI notifier prints it to standard error, and a
production run always holds that notifier (`interaction::notifiers_for`).
A notifier named twice in `[interaction] notify` is told once.

## `struct AwaitedReset {`

What [`TopologyRun::awaited_reset`] chose.

## `struct AwaitedReset` › `pool: String,`

The pool whose limit named the reset.

## `struct AwaitedReset` › `reset_at: String,`

The reset as the pool's `pool_exhausted` recorded it.

## `struct AwaitedReset` › `until_unix: u64,`

The Unix second the wait ends, two minutes past the reset: the target
`Deferral::wait_toward` is given when the wait starts. The deferral then
holds it (`Deferral::held_until`), later slices are slept toward it, and
`Progress::Waiting` reports it.

## `fn last_settled_record(events: &[TopologyEvent], key: TaskKey) -> Option<&AttemptRecord> {`

The record of `key`'s latest settled attempt: its last `attempt_finished`.
A deferred task's latest settlement is the one that deferred it.

## `pub(super) fn begin_dispatch<O: Operator + ?Sized>(`

The ready-dispatch branch up to the attempt's body: the dispatch (or the
continuation of an open generation), the plan, and `attempt_started`, all on
the coordinator's thread. Dispatch and `attempt_started` stay together so the
fold never shows a generation `OpenNoAttempt` while a pipeline creates its
worktree, where `eligible_continuation` would select it a second time (R-S).

One function for both drivers, generic over the [`Operator`] that runs it: the
dispatch's registry accesses take the operator's registry hooks, and the plan
and the announcement ([`TopologyRun::first_attempt`]) take the run.

## `impl TopologyRun` › `fn first_attempt(`

The first attempt of a dispatched generation: rung and feedback from the run,
the plan and `attempt_started` through [`TopologyRun::prepare_attempt`]. It
names no pool (`pool: None`), because nothing has announced the attempt yet:
`prepare_attempt` chooses the pool it binds.

## `impl TopologyRun` › `fn judge_inline(`

The attempt's body run on this thread, `step`'s way: the synchronous
registrar over the broker's ledger, a [`Carried`] that cancels nothing, and the
attempt's standing read from the fold once, after `attempt_started` — nothing is
appended while it runs.

## `pub(super) fn settle_judged<O: Operator + ?Sized>(`

What an attempt's body produced, settled: [`settle`] and its `Progress`.
The width-1 loop calls it after the inline body; the coordinator after it has
checked a pipeline's completion against the pipeline's identity (R-AA).

## `impl TopologyRun` › `feedback: self.brief.lines(key),`

**Not empty.** A fresh generation is not a fresh
task: `settle::failed` closes the generation and
retries from a new one for every sessionless retry
and every escalation, and §11.4 says the accumulated
feedback goes with it. Empty here meant a retried
worker got attempt 1's prompt verbatim — a rung's
allowance spent to be told nothing.

## `fn dispatch_ready<O: Operator + ?Sized>(`

The first three clauses of the ready-dispatch branch: reserve, dispatch,
convert.

**The head is read before the reservation, through the frozen
`integrate::dispatch_head` as master has it, over a [`PausingRefs`]** (the
follow-up B record's §9.16, I2-7, which withdrew round 3's H2): the run's inputs
are taken owned first ([`TopologyRun::dispatch_inputs`]), so the head's
registry access holds no borrow of the run, and the adapter's
`assert_publishable` waits through the operator's registry hooks. The
reservation, the dispatch through [`dispatch_through`] with an
`OperatorJournal`, and the conversion or cancellation
([`TopologyRun::dispatch_settled`]) each take the run for themselves.

**The reservation is provisional and it is converted at the append, not
after it.** `permits.pipeline` counts unresolved transactions in the
held count, and O24's "converted at `task_dispatched`" is what stops a
dispatch that appended from still occupying an entitlement. A conversion
placed after the worktree effects would hold the entitlement across two
Git commands for no reason, and one placed before the append would
release it for a dispatch that never happened.

**And it is cancelled on every failure path**, which is
`refusals`' "cancellation on any pre-append failure". A leaked
reservation is not a hypothetical here: it is `PR7-O24-DOUBLE-VERIFICATION`,
where two verifications of one worktree could leave a generation neither
closed nor converted.

### Errors

Whatever [`dispatch_through`] refuses or fails at, with the reservation
cancelled first. Or [`UpstrokeError::Refused`] when the task is not one
the registry knows, which is a fold and a registry that disagree.

## `impl TopologyRun` › `fn reserve_dispatch(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {`

The dispatch's provisional reservation, below.

## `impl TopologyRun` › `fn dispatch_settled(`

The dispatch's reservation converted at its success, or cancelled with the
failure discharged after it, below — the order a dispatch that held one emitter
throughout had.

## `impl TopologyRun` › `self.broker.reserve(`

Provisional, before the effect it authorizes, and through the broker's
check: the fold-derived pipeline count plus the outstanding reservations
must leave room under `max_parallel`, read from the fold at the moment of
the reservation. The selection that chose this dispatch read the same fold,
so at width 1 the check is the selection's own count confirmed; at width
above one it is what keeps several outstanding reservations inside the
limit.

## `impl TopologyRun` › `let cancelled = reservations.cancel(key, ReservationKind::Dispatch);`

Cancel before returning, and do not let a cancellation
failure hide the failure that caused it: the first error is
the one an operator needs, and the cancellation's own result
rides along as its cleanup rather than being discarded. After an
append error the protocol has already cancelled every reservation,
and this one is then a counted duplicate, not a failure.

## `pub(super) fn hard_block<O: Operator + ?Sized>(`

The hard-block branch: **apply the hard-block rules.** Generic over its
[`Operator`] since follow-up B's repair round 6 (I2-2), so the closure it falls
through to runs on the coordinator with the coordinator's registry hooks. When
no question resolves to an answer — an unattended source, or a person who left
the prompt unanswered — the branch falls through to [`close_run`]
(record §3 R2): with nothing runnable, no backoff pending and only open
questions in the way, the run's derived outcome is Parked, and Parked is a
terminal a resume reopens with `run_resumed`. PR9 returned `Blocked` here.

`loop`: "else apply the hard-block rules (attached-terminal prompt or
`wait_on_block` for open questions)". Which of the two applies is
**not** decided here — `interaction::answers_for` decides it, and its
own doc says why: "`on_block` at an attached terminal means *prompt*,
and the identical config detached means *wait for `upstroke answer`*.
Deciding it here rather than in the engine keeps that distinction where
the channels live." This branch asks the source it is handed and does
not know which channel it got.

### What it does with an answer

Ingests it. Each open question is resolved in id order and the first
answer goes through `answer_for` and `ingest_answer`: `question_answered`
is appended and the fold routes it — `AwaitingMerge` for a verification
park, `Pending` for an admission (a `HumanBinding` one carrying the
override the answer derived), a failed lineage for a decline, halting
per the run's `halts_run` seam. `Answer::Unanswered` is not an answer:
it is the detached case reporting that nobody was there, and the run
stays blocked, which is exactly what the rule prescribes. The
non-blocking half of the same path is `ingest_answers`, which `step`
runs before it selects.

## `impl TopologyRun` › `fn open_question(&self, id: &QuestionId) -> Result<OpenAsked, UpstrokeError> {`

One open question, in the shape [`crate::interaction::AnswerSource`]
reads, with what `answer_for` needs beside it.

The fold froze the id, kind, context and options when the settlement
parked; `affected_tasks` is the display id the registry holds for the
key it froze. Nothing is re-decided — `T-FAILED` is explicit that a
question is rematerialized from the event and "never re-decided". The
rest of `OpenAsked` is what the fold kept with the question: the key,
the `QuestionOrigin`, and for a `HumanBinding` admission the authorized
agents its options index into.

## `fn continue_open<O: Operator + ?Sized>(`

**`T-DISPATCH`'s "continue attempt (no spend repeats)".** The open generation
and its kind come from the run ([`TopologyRun::open_to_continue`]); the
worktree's verification or recreation then runs with the operator's registry
hooks, holding no borrow of the run.

A run killed between `task_dispatched` and `attempt_started` leaves the
generation `OpenNoAttempt`. Its `task_dispatched` is already durable and
the fold refuses a second, so this reuses the ground instead of opening
it: `Worktree.Verify` at the recorded base, or a forced recreate, and
then the same attempt the fresh path runs. No spend repeats because
nothing was spent — no attempt started.

`resume_open_no_attempt` is what performs it, and this is the caller the
design was waiting for: recovery step (g) recreated these worktrees and
nothing then started an attempt in them, so the run stalled with the
pipeline entitlement held by a generation no branch could select.

## `impl TopologyRun` › `fn open_to_continue(`

The run's side of a continued dispatch: the open generation and its kind,
owned.

## `impl TopologyRun` › `source: match &kind {`

A repair's source is the candidate its own `task_dispatched` recorded
(`dispatched_source`), never re-derived from the registry: the
continuation re-materializes exactly what the interrupted dispatch
materialized.

**For a repair the continuation is where the materialization happens
again (`R6`).** Recovery (g) verifies or recreates the worktree at its
base and materializes nothing, so a repair worktree is at its base when
the loop reaches it — recreated there, or verified there still holding
the index a completed pick left — and `resume_open_no_attempt` runs the
pick once, afresh in either case: the materialization funnel restores the
base's tree before it picks, because a second pick onto the merged index
is not a no-op and applies the hunk again (the record's §12, finding 3,
measured it). Its observation is what `attempt_started` records.

## `pub(super) fn begin_retry<O: Operator + ?Sized>(`

The first half of the ready-retry branch: **reserve, verify, and start
the next attempt in the retained generation** — up to the attempt's body,
which the caller runs (inline or spawned): [`Retrying::Started`] carries the
job, [`Retrying::Closed`] a generation whose worktree failed its verify.

The request comes from the run ([`TopologyRun::retry_request`]); the reservation
and the outcome are `settle::retry_begin` and `settle::retry_end` over the fold
and the reservations; between them the worktree's verification runs with the
operator's registry hooks and no borrow of the run, and so does a closed
generation's scrub ([`TopologyRun::retry_started`], [`TopologyRun::retry_closed`]).

`loop`: "if a retained generation exists: {pipeline} reservation, next
attempt in the retained generation". `settle::retry` owns the order and
every step of it — the reservation before the verify, because
`permits.provisional_reservations` calls it "the bridge between a
selection decision and its first append" and the verify is already past
the decision; then `Worktree.Verify` for a worktree that is present,
quiescent and still holding the retained tree.

A retained repair generation retries in place like any other and
records `Materialization::Retained` rather than materializing again: the
worktree it re-enters is the one the previous attempt left, pick
included (`ST-15`, repair). The materialization funnel clears the pick's
state files for exactly this verification's sake.

**`Quiescence::HoldsTree`, not `AtBase`.** A retained generation's whole
point is that the worktree carries the previous attempt's cumulative
work, so HEAD is still the base and the index is what differs. That tree
comes from [`Self::retained`] — the note this process made when it
settled the attempt — and it is process-local on purpose: `T-RETAINED`'s
resume action is "the retaining incarnation proceeds to T-RETRY; a fresh
process closes it in recovery", and the fold's
`RetainedIdle { incarnation }` refuses one that tries otherwise.

A verify failure is not an error: the generation closes, the reservation
is cancelled, and `generation_closed{WorktreeMissing}` is appended.

## `pub(super) fn begin_retry<O: Operator + ?Sized>(` › `let verified = match verified {`

**Closure 2's second boundary** (the external-prune follow-up, F, under O2(a);
#329's record §8.5). Between the retained worktree's verification and
`settle::retry_end`: when the verification failed as not registered, missing or
not holding the retained tree, and an instance of the slot holds anything
while its worktree registration is not whole, the retry is a registry refusal
(`super::dispatch::kept_slot_refusal`), so that `retry_end`'s own error arm
cancels the `Retry` reservation and returns it, and nothing else of the retry
runs: no `generation_closed{WorktreeMissing}`, no scrub, the generation still
`RetainedIdle` and the retained session's unpinned output kept. A read error of
the check takes the same arm. A fresh process never continues a retained
generation: the next recovery closes it at step (e) as
`ResumeDiscardsRetainedSession`, and its reclaim meets the kept slot at the
guard, which keeps it while that check still finds it populated and not whole.

A verification that fails otherwise — administrative residue such as a held
index lock among it — closes the generation and scrubs the slot as before,
whatever its registration: #329's rule names three failures, and F does not
widen it. A genuine `TreeMismatch` in a whole registration is closed and
scrubbed as before.

## `impl TopologyRun` › `fn retry_request(`

The run's side of a retry, before its worktree is verified: the request, owned.

It takes no seams: everything it reads is the run's own fold, log and
retained tree. It took them for one call, `seams.plans.pool_for`, which the
`let pool =` section below replaced.

## `impl TopologyRun` › `let pool =`

**The retained attempt's own pool**, read from its record: the task's last
`attempt_finished` ([`last_settled_record`]), which for a retained generation
is the settlement that retained it. A retry resumes that attempt's session,
and a session lives under its pool's credential directory, so the retry stays
on the pool the session ran on. It does not ask [`serving_pool`]. A pool
earlier in file order may have come back since the attempt started, and
choosing it would hand a session to credentials that never held it.

This line read `seams.plans.pool_for(&binding.agent)`, the agent's first pool.
While every attempt bound the first pool, that was the retained attempt's pool
by construction. Once a dispatch can bind a later pool, it is not:
`tests::a_retained_retry_resumes_on_the_pool_its_session_ran_on` has the
retained attempt on `claude-max-2` and `claude-max` no longer held, and the
retry stays on `claude-max-2`.

## `impl TopologyRun` › `pool,`

A pool named by the record, not invented here. The dispatch arm's
`attempt_started` reads `plan.pool`; this arm appends before its plan
exists, so it names the pool first and `prepare_attempt` then plans on the
pool the event recorded ([`RunAs::pool`]). `R3-SEAMS-001` was this field
passed as `None`, so the ledger recorded no pool for an attempt whose plan
resolved one.

## `impl TopologyRun` › `feedback: self.brief.lines(key),`

§11.4: what the attempts before this one failed on.
From the task's brief, which every judged failure adds to
— not from the retained generation, which only a resumable
same-rung retry ever produces.

## `impl TopologyRun` › `fn retry_started(`

A started retry: `attempt_started`, the reservation converted, and the attempt's
plan. The plan is built on the pool the event recorded, which the retry's
`RunAs` carries (`pool: started.pool.clone()`), so the two cannot name
different pools.

## `impl TopologyRun` › `fn retry_closed(`

A retry whose worktree failed its verify: `generation_closed`, and the retained
tree forgotten; the caller scrubs the slot after it.

## `impl TopologyRun` › `announced: true,`

`settle::retry` built this event; appending it is what
announces the attempt, and the fold refuses a second.

## `impl TopologyRun` › `self.emit(`

The reservation was already cancelled by `retry`.

## `impl TopologyRun` › `const FIRST_ATTEMPT: crate::topology::events::AttemptNumber =`

The attempt number a fresh generation's first attempt carries.

## `impl TopologyRun` › `fn prepare_attempt(`

The fourth clause of the ready-dispatch branch, first half: **the attempt's
plan and its announcement.** The binding from the fold, the frozen registry
entry, the pool the attempt binds (the `let pool =` section below),
`plans.plan`, and `attempt_started` unless the retry already appended it
— on the coordinator's thread, as an [`AttemptJob`] that owns everything the
body reads. The worker, the exact-tree capture, the gate set on one shared
snapshot and each reviewer on a fresh one are [`attempt_body`]'s, in that order,
which is [`AttemptContext`]'s, not a second one; it is what makes the driver
`review::run_review`'s **second production caller**.

**The settle write is not here.** What the body returns is a judgement no
event records yet; [`Self::settle_judged`] appends it.

### This block was re-targeted, and two of its sentences went false

It was written for this function and an insertion moved it onto
`FIRST_ATTEMPT`, where it stayed while the code beneath it changed —
`PR7-R2-CONTRACT-005`, the doc-re-targeting class's second site. Both
corrections are recorded rather than quietly applied, because a doc that
has been wrong is worth more as a warning than as clean prose:

1. It said "the branch's `owes` says so". [`LoopBranch::owes`] has
   **zero call sites** in the crate. The clause it named was never a
   thing the code did.
2. It carried a section titled *"Attempt 1, rung 0, and why neither is
   read from the fold"*, arguing they were properties of the branch. That
   was true when written and is now the opposite of the code: both are
   read from the fold, because assuming them was `C1` — a task resumed
   mid-ladder dispatched at rung 0, attempt 1, forever. The argument the
   section made against a fold reader is the argument this slice had to
   abandon.

## `impl TopologyRun` › `let entry = self`

**Cloned once, before the emitter takes the fold.** The plan is built
before the worker runs and the review inputs after it, and the
emitter holds `&mut fold` across both — so a reference taken here
would not survive to the second read. One registry entry is a few
strings; the alternative is the driver copying the five fields
`inputs` reads, which is assembly logic in the one place that must
not hold any.

## `impl TopologyRun` › `let pool = if run_as.announced {`

**Which pool this attempt binds.** An attempt already announced keeps the
pool its `attempt_started` recorded ([`RunAs::pool`]): that is a retry, whose
pool `retry_request` took from the retained attempt. Any other attempt is the
first of its generation, in a fresh session, and binds [`serving_pool`]'s
choice among the pools the plans list for the binding's agent
(`AttemptPlans::pools_for`), read against `exhausted_pools` and the run's
clock. The choice goes to the assembler as `PlanRequest::pool`, and the
plan's `pool`, the slot the worker takes and its credential profile follow
from it.

So a task that a usage limit deferred is dispatched again on its agent's
next pool while a signal still holds the first one exhausted, and returns to
the first once an attempt it served has retired the signal. The reviewers'
pools are not chosen here. Each is its agent's first pool, as before.

`tests::a_task_dispatched_again_after_a_rate_limit_binds_the_next_pool_of_its_agent_in_a_fresh_session`
is the witness. Before this section's line the plan resolved the agent's
first pool on its own, so the second generation ran on the pool that had just
refused the first.

## `impl TopologyRun` › `if !run_as.announced {`

**`attempt_started` is the retry branch's, not this one's.** A retry
appends it inside `settle::retry`, after the worktree verified, so a
second append here would be refused by the fold — and rightly: the
verify is what makes the claim true.

The context is lent reborrows of the hooks and the ledger, so that after
`announce`'s one append both are still in hand for [`brokered`].

## `pub(super) fn close_run<O: Operator + ?Sized>(`

Run-end closure, the acting half of `closure.md`, in `closure_procedure`'s
order.

**Generic over its [`Operator`]** (follow-up B, repair round 6, I2-2). Its
appends take the operator's run; every call that reaches the worktree registry
— the reclaim of interrupted work, the promotions' and the publication's
completion, the closable generations' scrub and the frozen `finalize::finalize`
— takes the operator's registry hooks. On the coordinator those are the
coordinator, so each wait of those accesses answers its messages; at width 1
they are `step`'s own, and sleep. Finalization is handed the registry hooks for
its whole call, and the frozen `Finalize` borrows the fold and the events, so it
reads an owned record of them ([`TopologyRun::finished_record`]): nothing is
appended after `run_finished`, so the record is what the borrow would have
shown. The ending outcome is read first (`closure::ending_outcome`). Step (2):
the in-flight work its caller vouches for (`closure::Cancelled`) is settled
interrupted — each attempt's `attempt_interrupted`, then its own snapshots and
its task worktree reclaimed; the verification's `merge_verification_interrupted`,
then its pin deleted expected-old, its staging removed and this sequence's
snapshots reclaimed ([`reclaim_interrupted`]) — and any other in-flight
work is refused before any append (`closure::settleable`). Steps (3) and (4):
a promoting generation is promoted and an authorized publication completed
([`complete_promotions`], [`complete_publication`]). Then every
closable generation is closed `RunEnding { outcome }` with its close appended
and its slot scrubbed after the append, a provisional reservation still held is
cancelled with a warning, the derivation is confirmed against the closed fold,
`run_finished` is appended, and terminal finalization runs
(`finalize::finalize`). The `Progress::Finished` it returns carries what
finalization did.

`step` and the coordinator's idle arm vouch for nothing, so at width 1 step (2)
is PR10's refusal unchanged; the coordinator's halt hands over the identities
whose pipelines it cancelled and saw end (`coordinator.md`, `finish`). Each
effect of steps (2)–(4) is the one recovery's steps (d) and (f) perform, through
the same public functions of the frozen modules and the same `WorkspaceManager`
funnels, on this run's own journal: recovery's own helpers take its typestate,
and `integrate.rs`'s reclaim helpers are private (the working record's R-AF,
R-AG).

A kill or an append error inside the sequence leaves a prefix the next
process's recovery completes: an in-flight identity left without its terminal is
settled by recovery step (d) or (f), a `generation_closed` without its
`run_finished` is a closed generation the sweep reclaims and a closure the next
loop repeats, and a torn `run_finished` is truncated by the next open and
appended again (ST-17, `kill_inside_closure_recovers`,
`append_error_inside_closure_ends_command_and_resume_completes_closure`, and at
width three the coordinator's `kill_inside_closure_recovers_at_width_three` and
`append_error_inside_closure_ends_command_and_resume_completes_closure_at_width_three`).

## `fn reclaim_interrupted<O: Operator + ?Sized>(`

The residue of what step (2) just settled, after its terminal: an attempt's own
snapshots (the names `JudgeNames::Attempt` owns, R-Y's scope) and its task
worktree, the effects `AttemptContext::discard_residue` performs; a
verification's pin, staging and the snapshots `JudgeNames::Integration` owns for
its sequence — never another sequence's or an attempt's, which at width > 1 may
still be another pipeline's (R-W).

## `pub(super) fn settle_cancelled_verification<O: Operator + ?Sized>(`

The live settlement of a verification a lineage failure cancelled, which the
coordinator makes once `verify` has abandoned it and the passes it charged, if
any, are recorded: the same [`closure::InFlight`] the halt closure builds for it,
and the same two steps [`close_run`] takes for each item — its terminal,
`merge_verification_interrupted` with the cancellation's detail, appended through
the run's emitter, then [`reclaim_interrupted`] with the operator's registry
hooks, so its pin is pruned expected-old, its staging worktree and intent removed
and its sequence's snapshots reclaimed only after the terminal is durable.

### Errors

A refusal, with nothing appended, when the fold holds no verification of that
sequence that a lineage failure cancelled; the append-error protocol's report
for the terminal; and the reclaim's own refusals.

## `fn complete_promotions<O: Operator + ?Sized>(`

Step (3): each promoting generation's candidates ref (created if absent),
`task_candidate_created`, then its pin pruned and its worktree reclaimed —
`candidate::owed_for` supplies the typestate value recovery's step (f)
starts from. It is that classification without recovery's keeping
(`candidate::recovery_for`), so run-end closure removes a promoting
generation's worktree whatever its registration, as P-6′ has run-end closure
do.

## `fn complete_publication<O: Operator + ?Sized>(`

Step (4): an authorized transaction (`integrate::Authorized::from_fold`, which is
`None` for a verification still started) is published by the frozen
`integrate::publish` — `assert_publishable`, the CAS when the ref is at the
expected head, `task_merged`, the pin and staging reclaimed. A halt never
publishes unverified work: only a prepared transaction is authorized. The
journal is the operator's ([`OperatorJournal`]), so its appends take the run and
its effects the operator's registry hooks.

## `impl TopologyRun` › `fn finished_record(&self) -> (TopologyFold, Vec<TopologyEvent>, String) {`

The fold, the events and the run id, owned: what [`close_run`] hands
finalization once `run_finished` is appended (above). A copy of the whole log,
made once per run, at its end (§6: a clone visible at a boundary).

## `impl IntegrationJournal for RunJournal<'_, '_> {`

The run's own journal for the frozen integration functions: the run's own
emitter, discharging an append error's in-flight obligation against the run's
ledger exactly as the candidate journal does.

## `impl TopologyRun` › `pub(super) fn cancel_provisional(&mut self) -> bool {`

Cancel any provisional reservation still held and say whether there was one:
the coordinator's shutdown, which must cancel provisional reservations and
normally finds none.

## `fn reclaim_snapshots_of(`

Remove every snapshot intent and worktree whose name `names` owns, and no other.
The walk enumerates through `intents_pausing` with the caller's hooks, so the
registry read that discovers earlier incarnations' instances waits through
them: on the coordinator, a closure's reclaim answers its messages while that
read waits (the follow-up C record, §6.11).

## `fn settle<O: Operator + ?Sized>(`

The branch's last clause: **settle the attempt.** The record is built here; a
success is promoted ([`promote_candidate`]); a failure is settled by the run
([`TopologyRun::settle_failure`]), and a closed generation's scrub follows with
the operator's registry hooks and no borrow of the run.

`settle_failed` decides the transition, the parking, the deferral count,
whether the generation survives, the lease disposition and the
allowance — all of it, once. Nothing here re-decides any of them: the
lease disposition comes from `GenerationLease::expected`, which is the
whole of that rule, and the allowance from `ladder::spends_allowance`.
This function's job is to hand that module the three answers only the
run has — what the ladder decided, what the record says, and what the
run's policy does with a terminal failure.

### Every case of the branch, and nothing refused

A success goes through the candidate sequence; a retry, an escalation
and a terminal failure settle directly; an outage defers from
`TaskFold::defers` (`PR7-FOLD-DEFERS-ACCUMULATOR`); and a park raises
its question through [`Self::park_question`] before the settlement that
records it. Two of those were refusals until the readers they needed
existed, and both refusals are gone with their causes.

### A closed settlement scrubs its slot

Every `Closed` transition — retry, escalation, deferral, park, terminal
failure — closes the generation in the fold, and R9's lifecycle says of a
closed generation "pruned (forced); intent removed". Since PR10 the slot is
scrubbed right after the `attempt_finished` append, as the retry path's
`Close` arm and run-end closure already did for the closes they make.
Before that every closed settlement other than a promotion left its
worktree and intent for the next resume's sweep, and the ledger at Parked
found the execution root not removed (record §6). The order is the durable
close first, then the scrub: a kill between the two leaves a closed
generation whose residue recovery reclaims, never a scrubbed generation
the fold still holds open.

## `impl TopologyRun` › `feedback: crate::engine::classify::FeedbackCarrier::AttemptRecord,`

Schema 4 has no other carrier: no `SettlementTransition`
variant holds feedback, so this record is where §11.4's text
survives a crash or it does not survive one.

## `impl TopologyRun` › `return Ok(crate::ladder::spends_allowance(None));`

Through the authority, not as a literal. `spends_allowance`'s
`None` arm is "the worker ran, and its work was judged and
accepted" — the same sentence, decided in the one place that is
total over `FailureKind`. A `true` here would be a second answer
to a question the ladder already owns, and the next cell someone
changes there would not reach this path.

## `impl TopologyRun` › `fn settle_failure(`

The run's side of a failed attempt's settlement, below: the ladder's next step,
its question and `attempt_finished`, answering whether the generation closed and
whether the attempt was spent.

Since the worker's rate limit fails over, the step the settlement carries is
not always the ladder's own. One deferral is replaced by a retry, in the
`let next = match next {` section below. Nothing else here changed for it:
the question, `settle_failed`, the `pool_exhausted` that precedes a
rate-limited `attempt_finished`, and the two answers are as they were.

## `impl TopologyRun` › `let position = self.ladder_position(site.key)?;`

Where the task stands on its ladder, from the log rather than from
this branch's assumptions.

## `impl TopologyRun` › `let attempts_on_rung =`

**The rung's allowance, including the attempt in hand.**

The fold counts an attempt at its *settlement*, because that is when
`spends_allowance` can answer — its line is "the worker ran and
produced work to judge", which `attempt_started` cannot know.
`next_step` runs one step earlier: it *decides* the transition this
settlement will carry, so the append has not happened and the fold's
count does not yet include this attempt.

So the driver asks the same question about the one attempt the fold
has not seen. That is one rule with one implementation consulted about
two subjects — the settled attempts and the live one — and not a
second implementation: change a cell in `spends_allowance` and both
move together, which is exactly what failed to happen while the fold
counted starts.

Bound once and read twice, by the ladder and by the question a park
raises. A park that quoted a different number than the ladder decided
on would send an operator looking for a run that did not happen.

## `impl TopologyRun` › `resumable: plan.session_resume && assessed.outcome.session_id.is_some(),`

Three conjuncts: the two `LadderState::resumable` documents —
the agent's CLI advertises `session_resume` and this attempt
actually returned a session to resume — and, since this slice,
`capture.unresolved.is_empty()`: a refused capture (an unmerged
entry undeclared, a manifest that does not parse, a path
declared both ways or in another case) carries the base's tree
and the attempt it fails is not resumed, so a refused manifest
is corrected in a fresh generation, not in place (`design/26`
§26.4). Any one false closes the generation and retries from a
fresh one. (Until PR #249's sixth repair round this paragraph
named the first two only.)

## `impl TopologyRun` › `let next = match next {`

**A worker's rate limit fails over before it defers.** The ladder knows
nothing about pools. It answers every outage with `Next::Defer` while the
task has deferrals left (`ladder::next_step`), and a deferred task waits for
its pool's reset, hours for a five-hour window. When the agent has another
pool that no signal holds exhausted ([`Self::another_pool_can_serve`]), that
wait buys nothing, because the pool could serve the task now. So the
deferral becomes `Next::RetrySameRung { resume: false }`, and `settle_failed`
closes the generation with the `Retry` transition. The next dispatch is the
first attempt of a fresh generation, and [`serving_pool`] gives it the first
pool no signal holds, which is one of the pools found here: the pool that
refused is held by then, signalled a few lines below.

`resume` is false because a session lives under its pool's credential
directory, and the next pool's credentials never held this one. A retained
retry would also keep the pool that refused ([`RunAs::pool`]).

Only `Next::Defer` is replaced. A limit the ladder parks instead, because the
task has spent its `max_defers`, still parks with its question, and every
other step is untouched. The failover spends none of `max_defers`: the fold
counts a deferral from the `Deferred` transition, and this settlement does
not carry one. It spends none of the rung's allowance either, since a rate
limit is an outage (`ladder::spends_allowance`).

A task cannot move between pools for ever. Each failover leaves the pool
that refused held exhausted, and only an attempt a pool serves retires its
signal, so the pools left to move to shrink by one each time. When the last
of the agent's pools refuses, every other pool is held and the limit defers
as it always did. `back_off` then waits for the earliest of their resets
([`Self::awaited_reset`]).

`tests::a_rate_limit_fails_over_to_the_next_pool_of_the_same_agent_in_a_fresh_session`
is the witness. Before this section's lines the limit deferred the task, and
the run slept until two minutes past the first pool's reset while the second
pool stood idle.

## `impl TopologyRun` › `fn another_pool_can_serve(`

Whether a failed attempt is a worker's rate limit that another pool of the
same agent could take over. All three must hold:

1. `failure.kind` is `RateLimited` and `failure.origin` is `Worker`. A
   reviewer's limit names the reviewer's pool, and a reviewer runs on its
   agent's first pool whatever is held (`prepare_attempt`'s `let pool =`
   section), so a retry would run the reviewer into the same limit. It
   defers as before
   (`tests::a_reviewers_rate_limit_still_defers`).
2. The record names the pool that refused (`AttemptRecord::pool`). An
   attempt on no pool has no other pool to move to.
3. Some pool the plans list for the agent (`AttemptPlans::pools_for`), other
   than the one that refused, is not in `exhausted_pools`.

The pool that refused is excluded by name, not by looking it up.
`settle_failure` asks this before it records the refusal, so on a pool's
first limit `exhausted_pools` does not hold it yet. Counted as free, it would
turn the limit of an agent's only pool into a retry on that same pool, and
the retry into another, with no deferral to bound them
(`tests::a_rate_limit_with_no_other_pool_for_the_agent_still_defers`).

The candidates are the agent's own pools. A pool another agent's is never
one, however free it is: it holds another subscription's credentials.

Held means held by a signal, whatever its reset says. A reset behind the
clock frees nothing here: the signal stands until an attempt the pool serves
retires it (`capacity::retire_served_pools`). The pool that refused is the
sharpest case. Its limit can name a reset a minute old, and the next attempt
still goes to another pool
(`tests::a_failover_never_returns_to_the_pool_that_refused_even_when_its_reset_reads_as_past`).

## `impl TopologyRun` › `let question = match next {`

**The question a park raises, built once here.** `settle_failed`
refuses a parking settlement that carries none, and
`rematerialize_question` reads it back out of the event on resume
rather than re-deciding it — so a question invented at the resume
would have to word itself identically, which is the duplication this
slice keeps paying for.

## `impl TopologyRun` › `if matches!(`

**The retaining incarnation's own note.** `T-RETAINED`'s resume action
is "the retaining incarnation proceeds to T-RETRY; a fresh process
closes it in recovery", so the tree a retry re-gates is legitimately
process-local: a different process may not use it, and the fold's
`RetainedIdle { incarnation }` is what refuses one that tries.

The retained *tree* is per-generation where the brief above is
per-task: `Quiescence::HoldsTree` is a claim about a worktree this
process left in place, and only a `Retained` settlement leaves one.

## `impl TopologyRun` › `self.spend.record(site.key, &settled.event.record);`

The ceiling's ledger, before the append: `Spend::replay` rebuilds it
from the log on resume, so this keeps the in-process copy current for
the next iteration's ceiling check rather than being a second source
for it.

## `impl TopologyRun` › `self.brief.record(site.key, &settled.event.record);`

**§11.4's brief, from the record being appended.** Not from the
`AttemptFailure` beside it: `Brief::replay` reads this event back off
the log, and applying the event as it will be read back is what makes
a live run and a replay of its own log one computation rather than two
that agree by inspection (§15, "one fold, not two").

## `fn spent_resets(events: &[TopologyEvent]) -> BTreeSet<String> {`

The pools whose recorded reset is spent: the pool refused an attempt again,
two minutes or more past that reset (`interaction::RESET_WAIT_MARGIN`), after
the `pool_exhausted` that recorded it. Read from the log alone, so a resumed
run reads the same set as the process that wrote it. Resumed at 05:32 after
`primary` refused at 03:03, two minutes past its 03:01, the woken task binds
`spare` and not `primary`
(`tests::a_resumed_run_reads_a_reset_its_pool_refused_past_as_spent`).

| Event | Effect on its pool |
|---|---|
| `pool_exhausted` | records the reset it names (or none), and the pool is not spent |
| `attempt_finished` limited on the pool, its `ts` at or past the recorded reset plus `interaction::RESET_WAIT_MARGIN`, not the refusal that recorded it | spent |
| any other | none |

**The margin.** A refusal is counted from the recorded reset plus
`interaction::RESET_WAIT_MARGIN`, added as [`serving_pool`] adds it: the
instant a held pool serves from, and the one a wait toward the reset runs
to. A pool can come back a little after the reset it names, which is what
the margin is for, so a refusal inside it says nothing yet about whether
the reset brought the pool back. Counted from the reset itself, such a
refusal dropped the reset, and the wait ran to the other pool's. A resumed
run woken at 03:02, with `primary` held to 03:01 and `spare` to 05:30,
binds `primary`, which refuses naming 03:01 again: the reset is kept, and
`awaited_reset` waits to 03:03 for `primary`, not to 05:32 for `spare`
(`tests::a_refusal_a_minute_past_a_reset_leaves_it_unspent_and_the_wait_runs_to_its_margin`).
Refused at 03:01:00, 03:02:00 or 03:02:59 the reset is kept; refused at
03:03:00 it is spent
(`tests::a_reset_is_spent_only_by_a_refusal_two_minutes_or_more_past_it`).

The refusal that recorded a reset is the `attempt_finished` that follows its
`pool_exhausted` with nothing between, as `capacity::exhausted_pools_of`
reads it. It is not counted, even when the reset it named was already
behind the clock: a pool that names 02:59 at 03:00 is waited for to 03:01
(`tests::a_held_pool_whose_reset_passed_inside_the_margin_is_waited_for_only_to_two_minutes_past_it`).
A later refusal past the reset and its margin is the evidence that the reset
did not bring the pool back. It names the same reset, or none it can read, so
`capacity::pool_exhausted_to_record` writes no new signal for it, and
without this rule the run would keep the old reset and serve the pool from
it again and again. A later `pool_exhausted` for the pool, with a reset of
its own, makes it unspent.

`held_unspent` (for `serving_pool`) and `awaited_reset` (through
`resets_awaited_by`) read it; `exhausted_pools` and the failover do not.

## `fn serving_pool<'a>(`

The pool a new attempt binds, among `candidates`: its agent's pools in file
order (`AttemptPlans::pools_for`). `held` is the run's `exhausted_pools` and
`now_unix` its clock. Pure, so the rule is tested on its own
(`tests::the_serving_pool_is_the_first_in_file_order_no_signal_holds_exhausted`).

1. The first candidate `held` does not contain. Whether a held pool earlier
   in the order has a reset behind the clock does not matter here: a pool no
   signal holds is taken before any pool one does.
2. With every candidate held, the first whose recorded reset, plus
   `interaction::RESET_WAIT_MARGIN`, is at or before `now_unix`. That is the
   moment a wait toward the reset ends (`interaction::reset_wait_until`), so
   a pool whose reset the run waited out counts as passed when the task it
   deferred wakes. The reset is read by [`unix_seconds_of`]. A pool held with
   no reset, or with one that does not read as a date, has not passed.
3. With every candidate held and none passed, the first candidate. The
   attempt runs into the limit again, which is what a single pool always did,
   and the ladder's deferral bounds how often.
4. `None` when there are no candidates: an agent no pool names binds none.

A pool that is held but is not a candidate is another agent's and changes
nothing.

## `fn unix_seconds(clock: &dyn TimeSource) -> u64 {`

The run's clock in Unix seconds: the "now" a limit message's reset is
read against (`capacity::pool_exhausted_to_record`), and the "now"
[`serving_pool`] compares a held pool's reset with. It is read through
the same seam that stamps every event. A reading that is not RFC 3339 UTC
falls back to the host clock, which is what the sequential engine reads.

## `fn unix_seconds_of(reading: &str) -> Option<u64> {`

The reading in Unix seconds when it is, byte for byte,
`YYYY-MM-DDTHH:MM:SS`, then optionally `.` and one or more ASCII digits,
then `Z`, and `None` for anything else. Each letter is one ASCII digit.
The month is 01 to 12, the day one that month has, the hour 00 to 23,
and the minute and second 00 to 59. A fraction is accepted and dropped.

**Nothing reads but the writer's shape**
(`PR390-RESET-YEAR-OVERFLOW-PANIC`, `PR390-MALFORMED-RESET-SUFFIX-WAITS`).
The parser split the reading on `T`, `-` and `:` and handed each piece
to `str::parse`, which takes any number of digits and a leading `+`. It
read the seconds up to a `.` and never looked at what followed. So a
persisted reset with the year `9223372036854775807` reached
`util::days_from_civil`, whose `era * 146_097` overflows `i64`, and the
back-off panicked reading it ([`TopologyRun::awaited_reset`]). And
`2026-11-11T05:30:00.not-a-fractionZ` read as 05:30, so the run waited
toward a reset no writer had written. A bare `.`, seconds of `+0`, a
one-digit month, a five-digit year and a 60th second read the same way.
Every reset the engine records and every reading of `SystemClock` comes
from `util::rfc3339_utc` (through
`agent::adapter::reset_at_from_limit_message` and
`util::rfc3339_utc_now`), which writes four digits of year, two of every
other field and `Z`. The parser now matches that shape with a slice
pattern over the bytes, plus the one widening the old grammar promised,
a fraction of digits. Four digits keep the year far below anything
`days_from_civil` can overflow on. What reads is what the writer writes
for the value read, less any fraction.

**A day its month lacks is no date** (`PR390-INVALID-RESET-DRIVES-WAIT`).
The range checks admit a day from 1 to 31 in any month, and
`util::days_from_civil` counts a day past the month's end on into the
next month, so `2026-02-31T01:00:00Z` read as 01:00 on 3 March. A reset
read back from the log comes through here ([`TopologyRun::awaited_reset`]),
and no fold validates `pool_exhausted.reset_at`, because the field is
informational. So a corrupted or hand-edited log could start a wait of
hours toward a reset no limit named. The parser now keeps a date only when
`util::civil_from_days` gives the same year, month and day back, which is
the check `agent::adapter` makes on a date it reads from a limit message.
29 February reads in a leap year and in no other.

A reset that does not read is no known reset, so a deferred task whose
pool records one backs off as if no reset were recorded. The run's own
clock goes through the same parser ([`unix_seconds`]), and a reading
refused here falls back to the host clock, as any other unreadable
reading does.

## `fn promote_candidate<O: Operator + ?Sized>(`

The candidate sequence for an attempt nothing rejected. Its registry accesses
— the changed paths, the candidate's object check, the reclaim — take the
operator's registry hooks; its appends and its records take the run, one step at
a time ([`TopologyRun::judged_tree`], [`TopologyRun::record_promoted`],
[`TopologyRun::with_journal`]).

`side_effect_vs_event_ordering`: "commit object (R27) before pin
(IdUnread between); pin before candidate_prepared; candidates ref after
candidate_prepared and before task_candidate_created".

**The settlement is `candidate_prepared`**, so there is no append between
the pin and it. This said the settlement "lands between the pin and
`candidate_prepared`" and cited settle_succeeded's note — the note that
reinterpreted INV-07, and the function the 2026-08-27 CONFORM ruling
deleted. `T-CAND-OBJ`'s window covers the commit object and the pin with
`authoritative_state: attempt unsettled`, and it stays unsettled until
this event.

**The reinterpretation that stood here is deleted, not softened.** It
read: INV-07's "candidate_prepared is the sole successful attempt
settlement" is about which event records the *candidate*, not which
settles the attempt, so without `attempt_finished(Succeeded)` the
generation never reaches `Promoting`. Both halves are now false and the
second was the mechanism the first was invented to justify:
`apply_candidate_prepared` sets `Promoting` itself, in the same block
that records the candidate, and `check_attempt_finished` refuses
`Succeeded` outright. The sentence survived the 2026-08-27 CONFORM
ruling by sitting three paragraphs under the paragraph that corrects
it, which is how the `b1f54a5` review found it and why
`drivers/deleted-mechanisms.sh` now reads a claim's own sentence rather
than the block around it.

### Why `complete_promotion` was split to make this callable

It took `hooks` **and** a journal. The driver's journal must hold
`hooks` to emit through [`emit`], and one `&mut dyn TopologyHooks`
cannot be both. The test journal sidesteps that by holding a *different*
events bundle — the two-observation-surface divergence
`48f2af7a:reviews/FINDINGS.md` records — and production must not, because then
the candidate sequence's appends would not be the ones the harness sees.

So `complete_promotion` is now the composition of three halves that
alternate between the two borrows, with its own typestate carrying the
order. Its signature is unchanged and every existing caller still
compiles.

## `fn promote_candidate<O: Operator + ?Sized>(` › `manager.changed_paths_pausing(operator.registry().effects(), site.slot, &capture.parent)?;`

**The region the diff actually touched**, read through the manager
rather than predicted: `lease_effect` is `ReplacesPredicted`, and the
whole point of that variant is that the prediction is replaced by the
measurement.

## `impl TopologyRun` › `fn judged_tree(`

The tree to commit, from the run's registry, lineage and identity.

## `impl TopologyRun` › `fn record_promoted(&mut self, key: TaskKey, record: &AttemptRecord) {`

The promoted attempt's record, into the spend and the brief, below.

## `impl TopologyRun` › `self.spend.record(key, record);`

Between the pin and `candidate_prepared`, and in that order.
**No `attempt_finished` here.** `candidate_prepared` is the sole
successful settlement for a candidate-producing attempt —
`design/26_design_merge_queue_protocol.md` §26, which adds
"`attempt_finished` is not also emitted for that attempt" — and this
path appended both until the 2026-08-27 ruling. The fold now refuses
either half of that pair, so the omission is enforced rather than
remembered.

The record still reaches the ledger: `append_candidate_prepared`
carries it on the event that settles the attempt, which is where the
record was always specified to live.

## `impl TopologyRun` › `self.brief.record(key, record);`

A succeeded record carries no failure and adds no brief line. Called
anyway so that `Brief::record`'s coverage is identical to
`Brief::replay`'s by construction rather than equal by argument —
replay walks every settlement, and this is one.

## `fn promote_candidate<O: Operator + ?Sized>(` › `run.with_journal(seams, hooks, |journal| {`

The three halves alternate between the hooks bundle and the journal,
and the journal must hold the bundle to emit through `emit`. So each
half runs with the borrow it needs and the typestate carries the
order between them: only `append_candidate_prepared` makes a
`PromotingCandidate`, only `create_candidates_ref` makes a
`ReferencedCandidate`, and only `append_candidate_created` makes a
`CreatedCandidate`.

## `impl TopologyRun` › `fn with_journal<T>(`

Lend the run's state to the candidate sequence as a [`CandidateJournal`].

A closure rather than a stored field because the journal borrows the
fold, the log and the hooks, and the sequence's effect halves need the
hooks back between appends.

## `impl TopologyRun` › `fn display_id(&self, key: TaskKey) -> Result<String, UpstrokeError> {`

The display id the frozen registry gave this task.

## `impl TopologyRun` › `fn park_question(`

The question a parked attempt raises.

Every word of it comes from the legacy authorities:
`coordinator::question_context` for the prose the human reads and
`coordinator::topology_question_options` for what they can answer — the
schema-4 list, which does not promise that typed text reaches the agent,
because `question_answered` carries no field for it. The driver
supplies only what the frozen registry knows — the display id, the
title, the acceptance list — and what this branch knows about the
attempt.

**`attempts` is the task's spend on this rung, from the fold.** It was
`plan.attempt` — this generation's attempt number — which restarts at
one for a same-rung retry that did not resume, so a park after two
attempts told the human "1 attempt(s)".

**And `rungs_spent` was the literal `1`**, with a comment saying a
multi-rung count was "owed with the escalation lane" — while this slice
claimed that lane delivered. A two-rung chain at `attempts_per = 1` that
exhausts told the operator *"1 attempt(s) across 1 rung(s) all failed"*
when two attempts across two rungs had. The frontier review of
`75da796`, finding 3.

**Both numbers now come from the fold, and both match the legacy
authority's rule.** `coordinator::ParkSubject::of` — the schema-3 path
that ships today — counts `attempts` as the task's total across every
record and `rungs_spent` as the number of *distinct tiers* those records
name, floored at one. Here:

* total attempts is the sum of every generation's `attempts`, because
  `GenerationFold::attempts` is the highest attempt number started in
  that generation and the number restarts at each new generation — so a
  single generation's count is what the old code passed, and the sum is
  the task's;
* rungs spent is `task.rung + 1`, floored at one. Rungs are dense and
  monotonic — `settle`'s escalation moves a task to `rung + 1` and
  nothing moves it back — so the count of distinct **rungs** a task has
  occupied *is* its current rung plus one.

**It is not always the same number the legacy path computes, and this
used to claim it was.** `ParkSubject::of` counts distinct *tiers* with a
`BTreeSet`; a rung is an index into the chain, and `ChainSummary.tiers`
is a `Vec<Tier>` that nothing deduplicates. For a chain naming the same
tier twice — `chain = ["small", "small"]`, which config accepts — a task
that exhausts both rungs is 2 here and 1 there. The 2026-08-26 re-review
of `c2c0294` found the claim, finding C.

**The two are answering different questions and this one is the right
one for the sentence it builds.** The question is "how much of your
ladder did this task spend before it asked for you", and a chain with a
repeated tier really does have two rungs to spend: the task ran twice,
at two allowances, and telling the operator "1 rung" would understate it
in exactly the direction finding 3 was about. The legacy count is the
one that is wrong for such a chain; it is not changed here because that
is the shipped path and a question's wording is not worth a behaviour
change to it.

Held by `recover::tests::the_driver_escalates_onto_the_rung_above`,
which asserts the sentence for a two-tier chain.

## `impl TopologyRun` › `let _ = attempts_on_rung;`

`attempts_on_rung` stays a parameter: it is what the caller has in
hand at the park, and dropping it would let a future caller pass a
number nothing reads. It is deliberately not what the human is told.

## `impl TopologyRun` › `attempts: total_attempts,`

The task's **total** attempts and the rungs they
spent, both derived from the fold, because that is what
the sentence the operator reads says: "N attempt(s)
across M rung(s) all failed". `attempts_on_rung` is this
rung's spend and is what the ladder reads; it is not what
the human is told.

## `impl TopologyRun` › `fn ladder_position(&self, key: TaskKey) -> Result<(u32, u32), UpstrokeError> {`

Where this task stands on its ladder: the rung its next attempt runs
at, and the attempts already spent there.

**Both from the fold, because a ladder position survives a resume.** A
settlement that escalates closes the generation and leaves the task
`Pending`, so this branch selects it again — and a driver that assumed
rung 0 would dispatch it at rung 0 forever, never reaching the tier its
chain escalated it to. A driver that assumed attempt 1 would hand
`next_step` the first attempt of the allowance every time, so the task
would retry forever and never escalate at all. Both were true of this
driver until `PR7-FOLD-LADDER-POSITION`.

## `impl TopologyRun` › `fn deferrals_recorded(&self, key: TaskKey) -> Result<u32, UpstrokeError> {`

How many times this task has already settled `Deferred`.

**The fold's count, not a tally this process kept.** `next_step` reads
it on the outage branch alone, and a process-local number agrees with
the log on every reading except the one after a resume — where it reads
zero while the log holds the deferrals, and the run defers past its
allowance forever.
`fold::tests::a_deferral_count_is_derived_by_replay_and_not_by_a_process_local_tally`
is the witness for that property.

**Witnessed at this level too.** The value is load-bearing only on the
outage branch — `next_step` ignores it otherwise, and so does
`settle_failed`, which reads `FinishedAttempt::defers` only to build
`SettlementTransition::Deferred` — so replacing this expression with a
constant zero once left the whole suite green.
`the_driver_settles_an_outage_from_the_folds_deferral_count` closes
that: it seeds one deferral in the log before the run, so the settlement
must record `defers: 2`, and the constant-zero mutation records `1`.
A prior deferral is what makes the read observable at all.

## `impl TopologyRun` › `fn ladder_policy(&self, key: TaskKey) -> Result<crate::ladder::LadderPolicy, UpstrokeError> {`

The frozen ladder's shape, as `next_step` reads it.

Every field from a record the run already froze: the entry's own ladder
for the allowance and the rung count, and `run_started(4).limits` for the
deferral ceiling. None of it is re-derived. With a validated override the
rung count is one: E2 binds every later attempt to the override, so there
is no rung above it to escalate onto.

## `impl TopologyRun` › `fn dispatch_inputs(`

What a first dispatch of `key` asks for, ordinary or repair, before its head is
read: the kind, the run's start record and the log's last `task_merged`, owned,
so that the head's registry access holds no borrow of the run. Those two are the
whole of what the frozen `integrate::authorized_head` reads — the last
`task_merged` in the log, or the start record's base when there is none — so the
frozen `dispatch_head` derives the same authorized head from them as from the
whole log; the start record is small, and one event is copied rather than the
log (§6).
`dispatch_kind` decides which: an entry with a lineage is a repair,
dispatched inside its root's lineage lease from the candidate the
latest `merge_rejected` registering it names (`rejected_source`), which
R11 keeps reachable for as long as the run can resume.

Every field is read from the run's own record, its log or the frozen
registry, never invented: the base is the run's current authorized
integration head and the predicted region is the task's `path_hints`.
**An empty hint list is `RepoWide`, not an empty prefix set** —
`PathSet::RepoWide` is documented as the classification for an absent
answer, and a task with no hints has given one. An empty `Prefixes` would
be a region that overlaps no bounded region, which would let every task
run against every other.

**The base is the head at dispatch, not the head the run started at.**
This read `run_started(4).base_sha` until the seventh repair round, which
was the same commit as the integration head at every dispatch of a run
that could not publish, and stopped being it the moment this slice made
publication real: a task dispatched after its dependency merged got a
worktree without the dependency's merged work in it
(`PR8-R7-DISPATCH-BASE`). [`super::integrate::dispatch_head`] answers with
the head the log's latest publication put there, having first confirmed
the integration ref is at it, so a foreign head refuses here — before the
reservation is taken, before `task_dispatched` is appended and before any
worktree exists.

## `impl TopologyRun` › `let paths = self.handle.fold.predicted_region(key).ok_or_else(|| {`

**The fold's answer, not a second one.** `dispatch_lease_check`
admitted this task by computing the region and asking the lease table
what it overlaps; recording a different region here would leave the
fold admitting on one answer and the log holding another, and the
log's is the one the lease table keeps. This module derived it
independently for exactly one commit, and took the plan's hints
literally where the fold strips globs to a literal prefix — so a hint
of `src/auth/*.rs` became a prefix that overlaps nothing while the
fold had admitted on `src/auth`.

## `impl TopologyRun` › `fn emit(`

Append one event through the run's own emitter.

Every append this type makes goes through [`RunEmitter`], which is
[`emit`] and nothing else. There is no second append path in this file
and there must not be one: three of this slice's findings were a second
implementation of this protocol.

## `impl TopologyRun` › `fn emit_undischarged(`

The same append, its failure returned undischarged: a dispatch's
`task_dispatched` through its `OperatorJournal`, whose failure
[`TopologyRun::dispatch_settled`] discharges after the reservation is cancelled.
When the append succeeds, [`brokered`] shows the hooks the reservations the
emitter holds and the invocation ledger `halves` split off beside them.

## `impl TopologyRun` › `emitter`

The driver owns the ledger, so obligation (3) is discharged here
and the loop keeps one error type. `emitter` borrows the fold, the
log, the reservations and the warnings; `invocations` is the broker's
other half, split off by `PermitBroker::halves`, which is the whole reason
it is not inside `EmitState`.

## `struct IntegrationCx<'a, 'h> {`

The run's integration context: the emitter for the appends, the hook
bundle for the funnels, and the seams and ledgers the verification runs
through. One object, so `emit`, `verify` and `converted` are all `&mut
self` methods over disjoint fields rather than three overlapping borrows.

## `struct IntegrationCx<'a, 'h>` › `charged: Vec<crate::events::ReviewRecord>,`

A copy of every review pass `verify` charged, kept beside the account's own vector so that
`TopologyRun::integrate` can record them when the frozen `integrate()` returns an error, after which
it appends nothing. It is copied before `verified` maps the outcome and consumes the vector, and it
dies with the `IntegrationCx`, so a width-1 step offers its passes once.

## `pub fn verification_body(` › `let (diff_parent, diff_tree) = if job.already_present {`

The review diff: the proposal against the head for a stale
candidate, and the candidate's own patch (base..commit) for an
already-present one, whose proposal is the head itself.

## `pub fn verification_body(` › `match crate::engine::classify::unjudgeable_diff(&diff, !plan.reviewers.is_empty()) {`

What the attempt path decides before it judges (`assess`), less the
Test-provenance rule: a diff no reviewer can judge — too large, or
opaque — and the review-input policy's answer for the proposed tree,
read in the staging worktree. Either stands in for the gates and
reviewers as the prior failure, and the sequence parks the candidate for
a person: a Fix task cannot be asked to edit code without code
evidence, and waiting cannot make the same diff fit.

## `pub fn verification_body(` › `super::dispatch::read_in_whole_checkout(`

**C1-4** (the decision appendix §6.1, with the external-prune follow-up's
answer arm; F, under O1 option A): the review-input read of the staging
checkout is passed through `super::dispatch::read_in_whole_checkout`. A Git
error read while the staging checkout's worktree registration is not whole is
a registry refusal, which [`verified`] passes on through its last arm rather
than settling an outage, so the frozen `integrate.rs` receives a resumable
error and appends no deferral or park; and an answer read while it is not
whole is refused too, since a deleted `index` reads as an empty one and hides
an unstaged change. A refused verification is settled interrupted by the next
resume and verified again under a new sequence.

## `fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError> {` › `self.spend.record_reviews(key, &judgement.reviews);`

The ceiling's ledger, charged before the terminal is
appended, as an attempt's reviews are charged in `settle`:
`Spend::replay` rebuilds it from the terminal's record.

## `impl TopologyRun` › `fn answer_for(`

One reading of an answer, for every origin. A decline becomes
`Declined { decline_halts_run }` from the run's seam. An `ApproveSpend`
answer approves only by its approve option; its decline option's text is a
decline, and any other text is refused before anything is appended, so words
are never read as an approval (J1). For a
`HumanBinding` admission the answer must be one of the frozen options
(`chosen_index`, exact text), the option indexes the authorized agents
the fold kept beside the question, and the override is
`repair::one_off_binding`, derived once, here, at ingest (`R2`): the
repair ladder's frozen floor, pinned, the catalogue's lowest model for
that agent at or above the floor, the policy's effort for it. Text that
names no option is refused before anything is appended. Any other
origin records the chosen option index (0 for free text) and no
override.

## `impl TopologyRun` › `fn ingest_answer(`

Append `question_answered` for whichever origin `answer_for` read, and
report `Answered { declined }`. An `answered` record keeps the person's
words (`text`, J2), and the brief then takes them from the appended record
(`Brief::record_answer`). The fold does the routing: `AwaitingMerge`
for a verification park (the candidate re-verifies under a new
sequence), `Pending` for an admission, a failed lineage for a decline
with its queue position consumed and its lease released, halting per
`decline_halts_run`.

## `impl Verification for IntegrationCx<'_, '_> {` › `verification_body(&mut work, &job, &mut account)`

The reviews are charged as each pass completes, inside `judge` (`SpendAccount`
below), and **not** from the judgement returned here: a judgement that fails
after a paid pass carries no reviews, and the Git-error arm settles the sequence
*unavailable* rather than ending the command, so the loop would go on to admit
another sequence in the same incarnation against a total that pass is missing
from.

`charged` is why that same failure no longer loses the record as well as the
judgement. The account fills it as it charges, so it holds every pass the
verification paid for whether or not a `Judgement` came back, and each
[`Verified::Unavailable`] arm carries it to the terminal. The list is the
account's, not the judgement's, which is the only reading under which the
unjudged arm has anything to record.

## `struct SpendAccount<'a> {`

The run's live account: each completed integration review is charged to the
run's `Spend` as it returns, so the ceiling the next selection is admitted
against has already paid for it. It also keeps the record it charged, in
`charged`, because the terminal that ends this verification has to carry the
same passes: without them a restart replayed a total without whatever a park or
an infrastructure deferral had already paid for, and the incarnation after the
restart admitted an integration the one before it refused
(`PR8-R2-SPEND-REPLAY`).

The seam takes the whole `ReviewRecord` rather than its cost for that reason,
and the charge happens where the record is built, before the ledger and
snapshot steps that can fail — so nothing is charged that is not also
retained, and nothing is retained that is not also charged.

## `struct OpenAsked {`

An open question as the loop reads it: the `Question` the answer source
sees, and beside it the key, the `QuestionOrigin` and — for a
`HumanBinding` admission — the authorized agents the fold froze, which
the chosen option indexes.

## `fn chosen_index(options: &[String], text: &str) -> Option<u32> {`

The option an answer's text names, by exact text. A one-off binding
activates only through an option the spawn froze, so anything else is
`None` and refused; for other origins `None` records index 0.

## `impl TopologyRun` › `fn ingest_answers(`

The non-blocking half of answer ingestion: every open question polled in
id order while the run is not ending, the first answer ingested through
`answer_for` and `ingest_answer`. `Ok(None)` when nothing has been
answered, and the step goes on to select.

## `impl TopologyRun` › `fn retry_materialization(&self, key: TaskKey) -> Option<Materialization> {`

What a same-generation retry records as its materialization: `Retained`
for a lineage member (the worktree keeps the pick the first attempt ran
on), `None` for an ordinary task. The fold requires the field present
exactly for lineage members.

## `impl TopologyRun` › `fn dispatch_kind(&self, key: TaskKey) -> Result<DispatchKind, UpstrokeError> {`

Ordinary or repair, from the frozen registry entry: an entry with no
lineage dispatches on its predicted region; one with a lineage is a
repair, executed inside the root's lineage lease from the candidate
`rejected_source` reads.

## `fn rejected_source(events: &[TopologyEvent], key: TaskKey) -> Result<CandidateRef, UpstrokeError> {`

The candidate a repair is materialized from: the latest `merge_rejected`
whose spawn registered `key`. Read from the log rather than kept on the
fold (a Class A reading: the fold's tables stay as PR8 froze them), and
refused when no rejection registered the key, since a repair with no
recorded source has nothing to run against.

## `pub(super) fn dispatched_source(`

The source a specific generation of a repair was dispatched with: its
own `task_dispatched`'s `source_candidate`. Recovery (g) and the
continuation both read this, so what is re-materialized is what the
interrupted dispatch materialized. Refused when the generation has no
dispatch or its dispatch names no source.

## `impl Verification for IntegrationCx<'_, '_>` › `Err(JudgeError::Runner(error)) if error.is_cancelled() => Err(error.into()),`

A cancelled Runner error is never an outage (the working record's R-AB, phase
1's obligation): only a coordinator cancels a pipeline — on a halt, a shutdown
or an error that ends the command — and what follows is decided by its own
interrupt state, so an `Unavailable` terminal with an outage cause would record
something that did not happen. This arm is tested before the fate is read. The
width-1 loop never cancels, so the arms below it behave as they did.

## `pub fn verified(`

The mapping from what the verification body returned to what `integrate()`
records, shared by [`IntegrationCx::verify`] and the coordinator's `verify`: the
arms below are the ones `IntegrationCx::verify` had before PR11 phase 3, behind
the cancellation arm above.

## `pub struct VerificationJob {`

What a verification's body needs that only the fold can say — the frozen
registry entry, the candidate's recorded base, the implementer's binding —
read once, on the coordinator's thread, together with the request's own
values, owned so the body can run on a pipeline's thread.

## `impl VerificationJob` › `pub fn of(fold: &TopologyFold, request: &VerifyRequest<'_>) -> Result<Self, UpstrokeError> {`

The reads `judge_proposal` made first, in its order, each refusal the error
`verify` returned for it before.

## `pub struct SpendAccount<'a>` › `pub spend: Option<&'a mut Spend>,`

`None` on a pipeline's thread, which holds no `Spend`: the passes are collected
in `charged` and the coordinator charges them when the verification's
completion arrives, before `integrate()` appends the terminal
(`TopologyRun::charge_reviews`). The total and its position before the terminal
are the width-1 loop's.

## `pub(super) struct Charged {`

The passes a verification charged, for the sequence they belong to: what `record_charged` appends as
`merge_verification_charged`. The width-1 step builds one from `IntegrationCx`'s copy; the
coordinator keeps one from a live verification pipeline's completion until the integration or the
command ends.

## `pub(super) fn superseded(cause: &str) -> String {`

The warning both widths keep when the record's own append fails: that error ends the command, and
what had ended the verification (its own error, another interrupt, a halt or a shutdown) survives as
this warning (T-APPEND's "a returned append error ends the command").

## `pub(super) trait Operator {`

What runs a transition: the run, the seams and the hooks at once (`parts`, one
borrow for the three), the run alone, and the hooks a registry access of the
transition waits through (`registry`). [`Stepping`] is `step`'s; the coordinator
is one too, and lends itself as the registry hooks, so that each wait of an
access it makes answers its messages (R-F, R-R; the follow-up B record's
§9.13, and §9.16 for the hard block and the run-end closure).

## `pub(super) trait Driver: Operator {`

What the coordinator supplies so that [`DrivenJournal`] can implement the
frozen `IntegrationJournal` and `Verification` over it: an [`Operator`], the
seams alone, and the re-entrant `verify`. The journal is here rather than in the
coordinator because its `fold()` names the fold's type, and a frozen census
(`events::log::tests`, `FOLD_MENTIONS`) lists the production modules that may;
this one is on it and the coordinator is not (R-N).

## `pub(super) struct Stepping<'a, 's> {`

The width-1 operator: `step`'s run, seams and hooks, whose hooks are also its
registry hooks.

## `struct OperatorJournal<'o, O: ?Sized>(&'o mut O);`

A dispatch's journal over its operator: each append through the run with the
operator's own hooks, undischarged ([`TopologyRun::emit_undischarged`]), and the
operator's registry hooks lent to the manager.

## `impl<O: Operator + ?Sized> IntegrationJournal for OperatorJournal<'_, O> {`

The same journal for the frozen `integrate::publish` the run-end closure
completes a publication with ([`complete_publication`]): each append through
[`TopologyRun::emit`], the fold read, the operator's registry hooks for the
publication's effects, and the integration reservation converted.

## `struct PausingRefs<'a, 'h> {`

The `create::IntegrationRefs` the dispatch's head check is handed (the
follow-up B record's §9.16, I2-7): the manager, and the operator's registry
hooks, lent for the check. The frozen `integrate::dispatch_head` asks
`assert_publishable` with `&self`, and the wait inside it needs the hooks
mutably, so they sit in a `Cell` (§6): taken for the one call and put back.
The check asks once; a second, re-entrant ask would find the cell empty and is
refused, never a panic. `direct_target` and `create_zero_old` are the manager's.

## `impl<'a, 'h> PausingRefs<'a, 'h>` › `fn new(`

The adapter over `manager`, with `hooks` lent until the check returns.

## `impl super::create::IntegrationRefs for PausingRefs<'_, '_>` › `fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {`

The manager's `assert_publishable_pausing` with the lent hooks: a registry list
another process's write fails is attempted again through the operator's waits,
which on the coordinator answer its messages.


## `pub(super) struct DrivenJournal<'d, D: ?Sized>(pub &'d mut D);`

The coordinator's integration journal: every append through
[`TopologyRun::emit`], the fold, the hooks the frozen `integrate()` hands the
manager — the coordinator's registry hooks, so that the integration's registry
accesses answer its messages while they wait — the conversion of the
integration reservation, and a `verify` that is the coordinator's (R-V).

## `pub enum Retrying {`

What starting a retry produced: the attempt to run (boxed: a job is large and
the other arm is a key), or the generation its failed verify closed.

## `impl TopologyRun` › `pub(super) fn integration_request(`

The integration's request, read from the fold and the log with nothing taken:
the coordinator predicts a stale integration from it (`base_sha` against the
authorized head, `decide`'s fast test on a non-foreign ref) before it reserves
anything (R-W).

## `impl TopologyRun` › `pub(super) fn reserve_integration(`

The provisional `{pipeline, merge}` reservation, through the broker's check.

## `impl TopologyRun` › `pub(super) fn integration_settled(`

After `integrate()`: the deferral's progress and the `Progress` of a terminal,
or, on an error, the integration reservation cancelled when it is still held.

## `impl TopologyRun` › `pub(super) fn record_charged(`

Append the known-spend record, once, when no terminal carries the passes. It asks the fold first: a
record is refused only when a terminal already recorded the passes (nothing to do), when the
sequence already has a record (an appender defect the fold catches; warned), or when the fold is
poisoned (T-APPEND: no further append; warned, and the next open's stable-prefix barrier decides which
lines survived). The driver's error mapping turns a refusal and an append failure into the same
`Refused`, so the helper asks before it appends rather than guessing afterwards; whether the sequence
already has a record it reads from the log the fold admitted. Its append goes through `self.emit(…)?`,
so the append-error protocol runs for it like every driver append. A stopped run (`stop`, above: a
registry access's wait inside a transition met an interrupt on the coordinator) refuses this append as
it refuses every append a transition makes, before the protocol runs. So the coordinator never offers
the record from a transition on a stopped run: its integration's recording point leaves the passes to
`finish`, which offers them through `record_charged_past_the_stop` (below) once every transition has
returned (`O14B2-1`). The width-1 run never stops.

## `impl TopologyRun` › `pub(super) fn record_charged_past_the_stop(`

`record_charged`, offered with the run's stop lifted for that call alone, and the stop put back after
it whatever the call returned (`O14B2-1`). Only the coordinator's `finish` calls it, after its last
receive, when every transition has returned, the one whose wait met the interrupt included. So the
record is appended for no stopped transition (`design/15`: nothing further is appended, published or
spawned for the transition the wait was in), and the passes a cancelled verification charged, or an
accepted result dropped by the interrupt, are recorded as `design/26`'s record paragraph says, rather
than charged live only. On a run that is not stopped it is `record_charged`. The fold's admission, the
append protocol and the record's own append error, which `finish` makes the command's error, are
`record_charged`'s; everything after it in `finish` meets the stop as before.

## `impl TopologyRun` › `pub(super) fn limit_slots(`

The coordinator's slot limits are the command's `[engine]` configuration
(R-K): the broker is replaced by one with those limits, which is sound only
while nothing is outstanding in it — so it refuses otherwise. The new broker
is built `for_pipelines`: from here on every invocation is run by a pipeline
that reports its end, and an append error's discharge leaves each running
registration to that report (round R5 of the PR11 record, `FULL-CONC-1`).

## `impl TopologyRun` › `pub(super) fn record_discard(`

A completion or a pipeline operation the coordinator discarded (R-AA): counted,
and warned about unless it was a cancelled pipeline's, whose discard is the
expected end of a cancellation.

## `impl TopologyRun` › `pub const fn reservations_peak(&self) -> usize {`

The most provisional reservations ever outstanding at once in this process —
one, at every width, because each admission converts at its first append on the
coordinator's thread before the next selection (memo §5; ST-04).
