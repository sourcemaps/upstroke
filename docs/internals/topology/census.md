# `src/topology/census.rs`

Extended notes for [`src/topology/census.rs`](../../../src/topology/census.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

The bounded reachability census (ST-14).

`decisions.bounded_census` asks for an executable breadth-first exploration
of abstract fold states: at every state, every event class is offered to the
real [`TopologyFold::plan_transition`], and each offer is either refused or
yields a next state. Nothing is simulated — the transition function under
test is the one a live run and a replay both use.

### What a census is evidence for, and what it is not

Bounded evidence for the stated bounds. It is not closure of the unbounded
system, and it proves nothing at all about effect phases — those are the
typed site registry's business ([`crate::topology::effects`]). What it *can*
settle is the shape of the transition table: that no `(state, event class)`
pair is unmapped, that a replay of every explored trace reaches the state
the exploration reached, and that [`TopologyFold::derived_outcome`] is total
— `NotEnding` or exactly one outcome at every state, with the
[`DerivedOutcome::FoldError`] arm never reached.

That last one is why the arm is a value rather than a `panic!`: "this is
unreachable" is a claim, and a claim wants a census rather than an
assertion.

### What the skeleton shipped, and what PR10 runs

PR3 shipped the explorer, the bounds, the recording and the totality
assertions over a two-original fixture. PR10 raised the fixture to the
packet's bounds (`decisions.bounded_census.bounds`) and holds the census
to them:

- **The fixture and the generator.** Three originals (`aleph`, `bet`,
  `gimel`) in the packet's plan shapes (`PlanShape`: the chain, the fan-out
  that the shared census explores, and the join — a task after two
  independent ones, which is the diamond's join with three originals), and
  `classes` offers every event class the packet's `event_payload_classes`
  names, for every task the fold registers, within the bounds: two
  generations per task, two attempts per generation, every settlement
  transition, the publication dispositions each in a matching and a
  mismatching shape, a repair's publication with its lineage closure and
  with the repair alone, rejections (offered where the fold can accept one,
  each registering the repair the production repair module derives), one
  hand spawn over merged work, at most two open questions, verification
  deferrals to the bound, a resume only where a run resumes, the ceiling
  where the loop consults it, the close reasons per generation class with
  the run-ending close on the closure's own precedence, and `run_finished`
  for each outcome.
- **The census family, and where each member stops.** Since the owner's
  ST-14 decision of 2026-09-13 (option 3; the packet amendment
  `2026-09-13-AMENDMENT-st14-census-family.md`) the contract is a family:
  the breadth-first prefix under the packet's abstraction and bounds
  explores to a stated state ceiling and reports truncation, one seeded
  census per dimension the prefix does not reach closes under its own
  ceiling, and every coverage assertion holds over the union of explored
  states. `family()` names the members: the prefix, and one seeded census
  per plan shape of the bounds line — the chain, the fan-out and the join,
  which `2026-09-15-AMENDMENT-clause1-census-bounds.md` names; Gate 5's
  second run failed clause 1 because the family held two fan-out members
  while the chain and the join were explored only outside it, truncated,
  and since 2026-09-16 each shape has a closing member. The prefix
  (`census()`) explores
  the fan-out breadth-first to `max_states` (20,000) and is **truncated**
  there by design — the space under these bounds is orders of magnitude
  larger — and says so ([`Census::truncated`], set at the state ceiling
  and at the trace ceiling alike); measured (`reached_dimensions`), it
  reaches every one of the ten declared bounds on its own at that
  ceiling, and did at PR10's round-2 code head too. Each seeded census
  (`seeded_census`) seeds its shape's integration path
  (`engaged_originals_prefix`: every original the shape has ready carried
  to a queued candidate, and where that engaged one original alone, it is
  integrated at sequence 0 and the originals it releases are carried too),  explores it under the restricted generator `integration_path_classes`
  and **closes** — measured 2026-09-16, with the generator publishing its
  repairs (`fn seeded_census`, below): the chain in 25 states from an
  11-event seed, the fan-out in 31 from a 15-event seed (the seed the
  family's one seeded member held before, event for event), the join in
  75 from a 9-event seed, none truncated — each reaching the fourth
  integration sequence and
  the second repair, the fan-out and the join the second lineage besides;
  the chain reaches one lineage and names two dimensions, not three
  (`fn seeded_census`, below). Since the prefix reaches every bound too,
  no seeded census is the only route to any bound (until round 6 these
  notes and the record said the prefix could not reach three of them,
  which the measurement refutes); the seeded members are the family's
  closing censuses, one per shape.
  `the_prefix_reports_its_truncation_and_every_seeded_census_closes`
  holds each member to its part of the contract, every dimension the
  prefix misses to a seeded census that names it — an empty set today, said
  so — and the seeded members to one per shape;
  `every_plan_shape_is_a_closing_member_of_the_family` holds each member's
  declared shape to the dependencies its fold was started with and each
  shape to exactly one closing member;
  `every_declared_dimension_is_reached_at_its_bound` holds the union to
  every declared bound by equality and says which member reaches each. The
  chain and the join are also explored under the full generator to a
  smaller ceiling, truncated by design (`every_plan_shape_is_explored`);
  that exploration reaches the outcomes the restricted generator cannot,
  and it is not a member of the family.
- **Every arm.** `every_plan_transition_arm_is_executed_by_the_census`
  enumerates the arms of the production dispatch from its source
  (`fold/start.rs`) and requires every arm executed by an offer, and every
  offered kind to have an arm.
- **The classifier over every state.** The resume classifier
  (`engine::topology::reachability`) runs over every explored state, live
  equal to replay; every fault row's durable prefix is a reachable state
  classified as the row's resume action, with row membership read from the
  fold alone rather than from the classifier's plan; the `run_resumed`
  runner-identity sweep; and the summary the G5 gate dumps
  (`UPSTROKE_CENSUS_SUMMARY`).

What is deliberately *not* claimed is stated by [`Census::truncated`] and
by this module's tests: a census that stopped early says so rather than
reporting the states it did reach as if they were all of them, and every
assertion over the shared census is over its explored prefix.

## `pub struct CensusBounds {`

The exploration bounds (`decisions.bounded_census.bounds`).

Recorded as data rather than as constants so a census can say which bounds
it ran under, and so the two numbers that actually stop the search —
[`Self::max_trace`] and [`Self::max_states`] — are visible beside the
design's own bounds instead of buried in the loop.

## `pub struct Census {`

An exploration, stopped where a ceiling stopped it or where the space ran out.

## `pub struct CensusBounds` › `pub originals: u32,`

Original tasks in the plan.

## `pub struct CensusBounds` › `pub repairs: u32,`

Repairs, and therefore lineages.

## `pub struct CensusBounds` › `pub generations_per_task: u32,`

Generations per task.

## `pub struct CensusBounds` › `pub attempts_per_generation: u32,`

Attempts per generation.

## `pub struct CensusBounds` › `pub sequences: u32,`

Integration sequences.

## `pub struct CensusBounds` › `pub lineages: u32,`

Distinct lineage roots among the registered repairs — the packet's
"repairs <= 2 (lineages <= 2)" as its own dimension, measured as the
number of roots and not inferred from the repair count: two repairs of one
original are one lineage.

## `pub struct CensusBounds` › `pub defers: u32,`

Verification defers per candidate, bounded by the fixture's `max_defers`
(2). The fold parks the `max_defers`th outage rather than deferring it
(`check_defer_allowance`), so the deferrals a candidate can carry are one
fewer than the allowance, and one is the bound the census reaches by
equality; the parked second outage is a class of its own
(`merge_verification_unavailable/parked`). Until PR10's round 2 the
dimension was measured from a task's worker backoff (`task.defers`), which
the packet does not bound; that count is no longer measured, and the
dimension reads the queue entries alone.

## `pub struct CensusBounds` › `pub questions: u32,`

Open questions.

## `pub struct CensusBounds` › `pub resumes: u32,`

Resumes.

## `pub struct CensusBounds` › `pub max_trace: usize,`

The longest trace the search will extend.

## `pub struct CensusBounds` › `pub max_states: usize,`

The most states the search will record before stopping.

## `impl CensusBounds` › `pub const fn dimensions(&self) -> [(&'static str, u32); 10] {`

Every dimension of the *explored space* this census declares, as
`(name, bound)`.

The two search limits are deliberately absent: [`Self::max_trace`] and
[`Self::max_states`] bound the search, not the space, and a census that
reached neither of them has still only generated whatever its fixture
generates. This list exists so "every declared dimension" is something
a test can quantify over rather than a list someone retypes — a bound
that is declared here and never generated is a boundary the skeleton
would otherwise report without evidence.

## `impl Default for CensusBounds` › `fn default() -> Self {`

The packet's bounds, with the two search limits set wide enough that
the fixtures below reach their terminals and narrow enough that the
search finishes in a unit test.

## `pub struct Candidate {`

One event class offered at a state.

## `pub struct Candidate` › `pub label: String,`

The class's name, used as its identity in the coverage record.

## `pub struct Candidate` › `pub event: TopologyEvent,`

The event the class produces at this state.

## `impl Candidate` › `pub fn new(label: impl Into<String>, event: TopologyEvent) -> Self {`

A candidate with a label.

## `pub enum TransitionOutcome {`

What happened when a class was offered.

## `pub enum TransitionOutcome` › `Accepted { to: usize },`

The fold accepted it; `to` is the id of the state it reached.

## `pub enum TransitionOutcome` › `Refused { reason: Arc<str> },`

The fold refused it, and `reason` is the refusal, rendered — interned, since
the same refusal is recorded at thousands of states.

## `pub enum TransitionOutcome` › `Truncated,`

The fold accepted it and the state it reached was new, but the search
had already recorded [`CensusBounds::max_states`] states.

Recorded rather than dropped: an offer that vanished because the search
was full is exactly the kind of silent cap that makes a coverage report
read as exhaustive when it is not.

## `pub struct CensusTransition {`

One `(state, event class)` pair and its answer.

Every offer is recorded, accepted or refused. "No `(state, event class)`
pair is unmapped" is then a property of this list rather than of the
explorer's control flow: an offer that produced neither would be an offer
that is not here.

## `pub struct CensusTransition` › `pub from: usize,`

The state the class was offered at.

## `pub struct CensusTransition` › `pub label: String,`

The class.

## `pub struct CensusTransition` › `pub outcome: TransitionOutcome,`

The answer.

## `pub struct CensusState {`

One explored abstract state.

## `pub struct CensusState` › `pub id: usize,`

The state's id, in discovery order.

## `pub struct CensusState` › `pub trace: Vec<TopologyEvent>,`

A shortest trace that reaches it.

## `pub struct CensusState` › `pub fold: TopologyFold,`

The fold at that state.

## `pub struct CensusState` › `pub outcome: DerivedOutcome,`

What the total outcome function says here.

## `impl Census` › `pub fn explore<F>(`

Explore breadth-first from `start`, offering every class `classes`
produces at every state.

States are identified by the fold state they hold, not by the trace that
reached it: two different histories that leave the run in the same state
are one state, which is what makes the search finite and what makes
"reachable" mean something.

Each state is read once through a checked lookup — the frontier holds ids
this loop pushed, so each names a state, and the lookup keeps that a fact
the code establishes rather than one it assumes (§7's indexing rule; PR10's
round-3 contract lens, F4) — and its offers are planned in one pass over
that read before the state table grows in a second, since the table is what
the read borrows. `Planned` is one offer between the two passes: its label,
its kind, the fold the transition reaches or the reason it was refused, and
the event, which becomes the new state's trace when the destination is new.

## `pub fn explore<F>(` › `if state.trace.len() >= bounds.max_trace {`

The trace ceiling stops expansion here; if anything legal
was left to explore, the census says so, the way it says
so at the state ceiling.

## `impl Census` › `pub fn bounds(&self) -> CensusBounds {`

The bounds this census ran under.

## `impl Census` › `pub fn states(&self) -> &[CensusState] {`

Every state reached.

## `impl Census` › `pub fn transitions(&self) -> &[CensusTransition] {`

Every `(state, class)` offer and its answer.

## `impl Census` › `pub fn truncated(&self) -> bool {`

Whether the search stopped at [`CensusBounds::max_states`] rather than
because it ran out of new states.

A truncated census has explored a *subset*, and every assertion over it
is an assertion about that subset. Reported rather than inferred,
because a coverage claim over a silently truncated search reads exactly
like a coverage claim over an exhausted one.

## `impl Census` › `pub fn outgoing(&self, id: usize) -> impl Iterator<Item = &CensusTransition> {`

The offers made at one state.

## `impl Census` › `pub fn has_legal_transition(&self, id: usize) -> bool {`

Whether any class is accepted **at this state**.

Two halves, and both are promises rather than incidental properties of
the expression below, so both are asserted by
`has_legal_transition_is_local_to_the_state_and_excludes_refusals`
against censuses built to make each fail on its own:

* *local* — a state with no accepted offer of its own answers `false`
  even when some other state has one. A global existential would read
  as an answer about a dead end and be an answer about the census.
* *accepted only* — a refusal is not a transition. `plan_transition`
  returning `Err` normally is the fold working, not the run moving, and
  an out-of-range id has no offers and so answers `false`.

## `impl Census` › `pub fn accepted_labels(&self) -> BTreeSet<&str> {`

Every class the fold accepted somewhere — a `Truncated` transition among
them, since it is an acceptance whose destination the state ceiling had no
room for. Until PR10's round 3 the set held `Accepted` alone, and its
complement counted a truncated offer as a refusal, so the publication tests
could read "refused / never accepted" of a relation the fold accepts (the
round-3 contract lens, F1); `a_census_that_hits_its_ceiling_says_so` holds
the two sets to the fold's answer with a one-state census.

## `impl Census` › `pub fn refused_labels(&self) -> BTreeSet<&str> {`

Every class the fold refused somewhere: `Refused`, and nothing else.

## `impl Census` › `pub fn states_with(&self, outcome: &DerivedOutcome) -> Vec<&CensusState> {`

Every state whose outcome is this one.

## `impl Census` › `pub fn totality_audit(&self) -> TotalityAudit {`

Re-evaluate [`TopologyFold::derived_outcome`] once at every explored
state and report what it found, raw.

See [`TotalityAudit`] for why the totality assertion runs over this
rather than over [`CensusState::outcome`].

## `pub struct TotalityAudit {`

One raw [`TopologyFold::derived_outcome`] evaluation per state, and what it
disagreed with.

### Why this exists rather than a loop over `state.outcome`

[`CensusState::outcome`] is written by [`Census::explore`], which is also
the thing the totality assertion is evidence about. A checker whose input
is chosen by what it checks establishes nothing: an explorer that dropped a
[`DerivedOutcome::FoldError`] successor before recording it, recorded it as
a refusal, or wrote `NotEnding` in its place would leave every such loop
green. This audit closes three of those four doors and names the fourth:

* *normalising* — every state's recorded outcome is compared with a fresh
  evaluation of the very same fold, and a disagreement is reported by id
  rather than silently preferred one way or the other.
* *filtering* — [`Self::fold_errors`] counts an id when **either** side is
  `FoldError`, so a checker cannot arrive at zero by discarding one side.
* *skipping* — [`Self::evaluated`] holds one entry per state in the order
  they were given, so a caller can require it to equal the explored id set
  computed from somewhere else (the accepted transitions, say) instead of
  from the same list it is auditing.
* *dropping the successor entirely* — outside this type's reach, because a
  state that was never recorded is not in `states`. That is what
  `the_census_transition_table_is_reproducible_from_the_folds_alone`
  settles, by re-deriving every offer from the folds and requiring each
  accepted one to land on a recorded state with the same fingerprint.

## `pub struct TotalityAudit` › `pub evaluated: Vec<usize>,`

The ids evaluated, one entry per state, in the order given.

## `pub struct TotalityAudit` › `pub fold_errors: Vec<usize>,`

The ids where the recorded outcome or the fresh evaluation — either —
is [`DerivedOutcome::FoldError`].

## `pub struct TotalityAudit` › `pub disagreements: Vec<usize>,`

The ids where the recorded outcome and the fresh evaluation disagree.

## `pub struct TotalityAudit` › `pub not_ending: usize,`

How many fresh evaluations answered [`DerivedOutcome::NotEnding`].

## `pub struct TotalityAudit` › `pub ending: usize,`

How many fresh evaluations answered [`DerivedOutcome::Ending`].

## `impl TotalityAudit` › `pub fn over(states: &[CensusState]) -> Self {`

Audit an arbitrary list of states.

Takes the slice rather than the [`Census`] so that the checker itself
can be given a list containing a `FoldError` and shown to report it. A
negative control that cannot be constructed is not a control.

## `fn fingerprint(fold: &TopologyFold) -> String {`

The abstraction: the fold state, rendered.

`decisions.bounded_census.abstraction` asks for concrete state with commit
SHAs replaced by symbolic labels, paths replaced by regions, and timestamps
dropped. Timestamps are dropped by construction — they live on the event
envelope and never enter the fold — and the fixtures are written in symbolic
SHAs and named regions already, so the abstraction of a fixture state is the
state. Rendering it is then a faithful key: two states with the same
rendering agree on every relation `plan_transition` reads, because every one
of those relations is a field of what is rendered.

### The obligation this key carries, and why a paragraph is not it

The argument above is an argument about *this* body. Any projection of the
state — dropping the lease regions, collapsing `verification_deferred` to a
count, rendering the transaction without its `expected_head` — keeps the
function compiling, keeps it deterministic, and keeps every existing
assertion green, because two states that alias here are *one* state
everywhere downstream: the second is never recorded, so nothing later can
notice it is missing. A weakened key cannot be caught by looking at what
the census explored.

It is caught by looking at what the census *distinguishes*. Every relation
`decisions.bounded_census.abstraction` names as retained has a witness pair
in `the_abstraction_key_separates_states_that_differ_in_one_retained_relation`:
two reachable folds whose traces are identical but for one event, differing
in one field of that event — or, where the fold refuses a log that records
one symbolic label in one place and a different one elsewhere, differing in
that one label throughout — required to have different fingerprints. Path
regions get a second witness in
`an_overlapping_region_is_explored_and_changes_a_transition_answer`, where
A and AB are separate explored states whose answers to the same offer
differ — an overlap the key forgot would make that pair one state and the
differing answer unreachable.

## `mod tests` › `enum PlanShape {`

The plan shapes the packet's bounds name. Three originals admit a
chain, a fan-out and, as the diamond's join, a task after two
independent ones; a four-node diamond needs a fourth original. `ALL`
lists the three in the order the family's seeded members take, so a
shape added here is a member owed, and a test that quantifies over the
shapes quantifies over this list rather than over a copy of it.

## `mod tests` › `const MAIN_SHAPE: PlanShape = PlanShape::FanOut;`

The shape the shared census explores: aleph first, then bet and
gimel interleaving under it.

## `mod tests` › `fn sha(label: &str) -> CommitSha {`

-----------------------------------------------------------------------
Fixtures

Written for this module rather than shared with the fold's own tests: a
census that explored the same fixture the transition table was built
against would agree with it about a shape neither had questioned.

Symbolic SHAs and two disjoint regions, so the state rendering that
identifies a census state is already the abstraction the design asks
for. Every independently meaningful field takes a value of its own —
`the_fixture_varies_every_field_a_relation_reads` counts them.
-----------------------------------------------------------------------

## `mod tests` › `fn sha(label: &str) -> CommitSha {`

A 40-character symbolic sha, one per role.

## `mod tests` › `fn plan_for(shape: PlanShape) -> Plan {`

Three originals over three disjoint regions, in the shape asked for
(`PlanShape`), so the queue can hold more than one candidate at once and
a lease has something to be wrong about.

## `fn run_started_unauthenticated() -> RunStarted4` › `limits: TopologyLimits {`

Three different numbers, so a fold that read one limit where it
meant another lands on a value this fixture does not hold.

## `fn run_started_unauthenticated() -> RunStarted4` › `enabled: Some(true),`

**Enabled, because the fixture's attempt records are
reviewed.** This froze verification *off* while every
`candidate_prepared` the census builds carries a passed
`review` — a combination production never produces
(`plan_for`'s disabled branch resolves no `primary` at all)
and one `check_candidate_prepared` now refuses, because a run
that judged nothing obliges no pass and a record that names
one is claiming a review the run never ran.

## `mod tests` › `fn started() -> TopologyFold {`

A fold that has recorded its `run_started` and nothing else.

## `mod tests` › `fn region(key: TaskKey) -> PathSet {`

An original's region — the region the entry's frozen hint **derives**, not
the hint; a repair's is its lineage root's, and a key beyond the three
originals is a repair of aleph unless the fold says otherwise
(`region_of`).

The hints are `src/aleph/`, `src/bet/` and `src/gimel/`, and the derivation
trims the trailing separator, so the literal here carries no slash. It used to
carry one, which made every `task_dispatched` this fixture built record
a region the fold does not derive — refused by `check_dispatched` since
the region became derivation-checked, and invisible before that because
the two spellings name the same components to
[`crate::topology::leases::paths_overlap`]. A region the fold does not
derive is refused at the first dispatch, so the two cannot drift apart
again silently.

## `mod tests` › `fn overlap_region() -> PathSet {`

Region AB: the union of the two disjoint regions, so it overlaps each
of them and neither of them contains it.

`decisions.bounded_census.abstraction` names "paths replaced by regions
A, B, AB" — three labels, not two — and AB is the only one of the three
under which the overlap relation answers differently from the others.

## `mod tests` › `fn binding_of(fold: &TopologyFold, key: TaskKey, rung: usiz…`

The rung's binding, or `None` for a ladder without rungs — a merge
repair whose root's rungs all lie below the repair floor, which the
registry admits only through a human binding.

## `fn attempt_record(attempt: u32) -> AttemptRecord` › `reviews: vec![ReviewRecord {`

The primary pass §11.2 requires, present and passed. Empty
`reviews` satisfies `is_successful` vacuously — the premise then
exercises none of the clause it is the positive witness for.

## `mod tests` › `fn dispatch_over(key: TaskKey, generation: u32, paths: PathSet) -> TopologyEvent {`

The same dispatch with its predicted region named, so a fixture can
vary the one field the overlap relation reads and vary nothing else.

## `mod tests` › `fn dispatch_at(`

The same dispatch cut from a named base.

The base a generation is dispatched at is the base its candidate must
record — `check_candidate_prepared` refuses a record that disagrees
with it — and it is the left operand of the fast publication's head
relation. So a witness that varies the candidate's base varies this
event and the prepared record together, and can vary nothing less.

## `mod tests` › `fn attempt_started(`

A fresh attempt of `key`'s open generation. A repair's attempt records
what its worktree was materialized from (the fold refuses one that
does not) and an original's records nothing.

## `mod tests` › `fn is_repair(fold: &TopologyFold, key: TaskKey) -> bool {`

Whether the registry holds `key` as a merge repair (an entry with a
lineage); a key it does not hold is no repair.

## `mod tests` › `let mut record = attempt_record(attempt);`

The record says failed, because every settlement this
builds is one: `candidate_prepared` is the sole successful
settlement and `check_attempt_finished` refuses a failure
whose record reports success.

## `mod tests` › `fn candidate_prepared_over(`

The same record with the region its diff touched named. `actual_paths`
and the lease it replaces the prediction with are one region by
`check_candidate_prepared`'s own rule — "the region it takes is not the
region its diff touched" — so one parameter is the honest shape.

## `mod tests` › `fn candidate_prepared_for(`

The candidate `key`'s in-flight attempt prepares over its region: an
original's replaces the predicted region and a repair's widens its
lineage, which is what the fold requires of each.

## `mod tests` › `fn candidate_prepared_at(`

The same record at a named base and a named commit.

The two labels the fast publication relations compare a candidate
against, as parameters. `parent_sha` moves with `base_sha` because
`parent_is_base` requires it, which is why the base is one parameter
and not two.

## `mod tests` › `fn candidate_at(key: TaskKey, generation: u32, commit: CommitSha) -> CandidateRef {`

The same candidate at a named commit. Its commit is part of its
identity, so every later record that names it carries the same label or
the fold refuses the log.

## `mod tests` › `fn satisfies_for(fold: &TopologyFold, key: TaskKey) -> Vec<TaskKey> {`

The keys a publication of `key` settles, read from the fold: the
candidate's own lineage closure (`TopologyFold::satisfies_closure`), which
is `key` alone for an original and the whole parent chain for a repair —
the root, every earlier repair of the lineage, and the repair itself. The
production emitter derives the same value from the same fold
(`engine::topology::integrate`, the prepared request's `satisfies`), so
an offer built here is the offer a live run makes. Until 2026-09-16 every
publication the generator built named `key` alone; the fold refused every
publication of a repair that reached its closure check as
`InvalidSatisfies` ("settles [3], and the fold derives [2, 3] as this
publication's closure"), and no member of the family ever merged a
repair — filed and fixed as
`G5-CLAUSE1-CENSUS-NO-REPAIR-IS-EVER-PUBLISHED` after #302's first
review. The inline `merge_prepared/fast/with-verification` offer takes
its `satisfies` from here too, and nothing can observe it there: the fold
refuses a fast publication carrying a verification record before it reads
`satisfies`, so that offer was never refused for its closure, before the
fix or after. The relation's negative is kept as
`merge_prepared/fast/self-satisfies/` in `classes`.

## `mod tests` › `fn lease_release_for(fold: &TopologyFold, key: TaskKey, generation: u32) -> MergeLeaseRelease {`

The lease a merge of `key`'s candidate releases: the candidate's own for
an original, the lineage's for a repair, whose publication settles the
lineage's root. `check_lease_release` refuses the other one either way,
and the production emitter chooses the same way
(`integrate::lease_release`). Until 2026-09-16 the generator released the
candidate's lease for every key, so a repair's publication, had it been
accepted, could not have been followed by its merge.

## `mod tests` › `fn merge_prepared_for(`

The same publication naming its candidate outright, so a witness whose
whole point is a candidate at a label the fixture does not otherwise
derive can still be published. Its `satisfies` is the caller's:
`merge_prepared` passes the fold's closure (`satisfies_for`), the
self-satisfies negative passes the repair alone, and `fast_publication`
names aleph, an original whose closure is itself.

## `fn merge_prepared_for(` › `VerificationSource::Verification { .. } => Some(Verificatio…`

A verified publication records its one review pass:
the bounds' `review_passes`.

## `mod tests` › `fn task_merged(`

The merge that resolves an open publication.

`merged_sha` and `satisfies` are read off the transaction the fold is
holding, because a merge is the ref move a publication already
authorized: a class that invented either would only ever be refused,
and the census would then never resolve a transaction. The lease it
releases is derived from `key`'s lineage (`lease_release_for`), as the
emitter derives it: a repair's merge releases the lineage lease and
settles the lineage's root. So while a publication is open, every repair
of one lineage offers the same merge under its own labels, at either
generation, and an accepted `task_merged/` label of a repair says that a
repair of its lineage merged, not which one: the open transaction's
candidate says that.

## `mod tests` › `fn rejection_of(`

A rejection of `key`'s candidate at `sequence`, registering the repair
the production repair module derives — or nothing when the fold is
not in a state the derivation accepts (a failed ancestor, a full
registry), which is the generator's own bound on repairs.

## `mod tests` › `fn raised_question(key: TaskKey) -> TopologyEvent {`

A question a task raises on its own (`question_raised`), one per key.

## `mod tests` › `fn classes(fold: &TopologyFold) -> Vec<Candidate> {`

-----------------------------------------------------------------------
The event classes
-----------------------------------------------------------------------

## `mod tests` › `fn classes(fold: &TopologyFold) -> Vec<Candidate> {`

Every event class the packet's `event_payload_classes` names, offered
at every state for every task the fold registers — originals and the
repairs rejections registered — within the bounds: two generations,
two attempts, a parked settlement or a verification park only while
fewer than the bound's questions are open, a resume only while the
epoch is below the bound's resumes. Refusals are offers too: every
arm of `plan_transition` executes on something.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let may_integrate = fold.transaction().is_some() || sequenc…`

The sequences bound: an integration opened at the next sequence
beyond it is not offered; an open one is driven to its end.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let repairs = entries`

The repairs bound: a rejection or a spawn registers a repair, and
the fold registers as many as a run asks for.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `out.push(Candidate::new(`

The fast relation, matching and each way of missing it.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `if entry.lineage.is_some() {`

The satisfies relation's negative, for repairs only: the fast
publication settling the repair alone, which the fold refuses wherever it
reaches the closure check ("settles [3], and the fold derives [2, 3] as
this publication's closure"). An original's closure is itself, so for an
original the negative would be the positive, and it is not offered.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `out.push(Candidate::new(`

A stale verification, then the stale_clean relation both
ways, and already_present both ways.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let dispatchable = fold.ready(key) && fold.pipeline_reserva…`

A dispatch is offered where the sequential run admits one:
the task ready (its dependencies merged) and the pipeline
reservable, which at `max_parallel = 1` is one open
generation at a time. The fold trusts its emitter here — it
refuses a dispatch of a task that is not Pending and
nothing else — so without the run's own rule the census
would explore interleavings no sequential run performs.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `defers: fold.task(key).map_or(1, |task| task.defers + 1),`

The record carries the count the fold
expects next, so a second deferral is one.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let class = fold.task(key).and_then(|task| {`

The close reasons, each offered for the class it is about:
run-ending for any open generation, a missing worktree for
one no attempt has started in, a discarded session for a
retained one. Every reason at every generation multiplies
the closed states by three for no new arm.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let mut reasons = Vec::new();`

The run-ending close is the closure's, offered where the
closure performs it — a halt, a budget stop, or a derived
ending — with the outcome the closure's own precedence
selects; offered elsewhere it closes every open generation
at every state for no arm the closure does not already
execute.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let rejectable = match fold.transaction() {`

A rejection is of a queued candidate with no transaction
open, or of the candidate an open verification is about,
and the fold refuses any other; the derivation is the
costly part of an offer, so it is made where the fold can
accept it.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let spawnable = may_repair`

The same spawn a person could make by hand, offered where
a person would: over merged work, once, before anything
else is dispatched. The fold registers a spawn at almost
any state, and a spawn at every state copies the space per
repair.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let awaiting = fold.task_state(key) == Some(TaskState::Awai…`

One task raises questions of its own; a raised question for
every task would multiply every other state by the eight
combinations of three, and the questions bound is reached
through the parks the settlements and verifications record.
The fold parks a lineage's task only with nothing of the
lineage in flight or under integration; a candidate awaiting
its merge is where a task raises one on its own.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `"merge_verification_charged/one-pass",`

The known-spend record's candidates: for the open verification's sequence with one pass (admitted
while it verifies) and with none (always refused), and, when no transaction is open, for the latest
sequence (admitted only for a verification a lineage failure released). Offered at every state, so
in a state that already has a record the same record again and the carrying terminals of its sequence
are offered and refused there. The restricted generator of the seeded censuses does not offer them,
so those members explore what they did.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `if fold.finished().is_none() {`

The ceiling's event class is offered at every state of a run that is
not over: `decisions.bounded_census.event_payload_classes` names
`budget_exceeded` "as an event class applicable at any state, since its
trigger is a live ceiling", and the loop appends it at the halting
drain's settlement as well as where it selects. Until PR10's round 2 it
was offered only with the pipeline reservable, which withheld the class
from every in-flight state; the cost is that it creates more states
than any other class (the round's measurement: 28% of the 20,000).

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `let resumes_here = matches!(`

A resume is offered where a run resumes: after a Parked or
budget-stopped end (the reopening resume) and over a retained
session (the resume that retries or discards it). Accepted
mid-run at every state it would copy the whole space once per
epoch; the classification of every mid-run state as a resume
action is the classifier tests' claim, over the same states.

## `fn classes(fold: &TopologyFold) -> Vec<Candidate>` › `"plan_amended/unregistered-key",`

The full generator offers amendments the fold refuses: an edit of a key
no registry here holds, and a record with no ops, both under
`REFUSED_AMENDMENT`. So the prefix executes the `plan_amended` arm by
refusal only. An edit the fold accepted would branch the run at every
state where a task may still be edited, and those amended branches would
spend the states the prefix needs to reach all ten bounds at its 20,000-state
ceiling. The accepted edit is the seeded members' (`amended_body_offer`),
and `an_amended_run_explores_under_the_full_generator` explores this
generator from a seed that already holds one.

## `mod tests` › `fn integration_path_classes(fold: &TopologyFold) -> Vec<Can…`

The classes of the integration path alone: what each seeded census
explores from its shape's seed, so that four sequences and two repairs
are a few steps away rather than forty. The one publication negative that
concerns a repair, `merge_prepared/fast/self-satisfies/`, is admitted
too, so each seeded census answers the satisfies relation both ways.
One amendment is offered beside them (`amended_body_offer`), so each
seeded census accepts an edit of a task's text and refuses its repeat.
No `question_answered` is among
them, so a repair whose admission asks a person — in this fixture a
repair of bet, whose one small rung lies below the repair floor of mid
(`repair_ladder`, `admission_for`) — parks the run where it stands, and
the `run_finished` offers reach `Complete` and `Parked` and no other
outcome.

## `mod tests` › `fn amended_body_offer(fold: &TopologyFold) -> Option<Candidate> {`

The seeded members' one accepted edit: a `plan_amended/edit-body/<task>`
offer that replaces one task's body with `AMENDED_BODY` and restates its
title, acceptance and path hints as they stand, so its region does not
move. One offer per state, not one per task: for the lowest-keyed task
the fold would let it edit, or the lowest-keyed task where it would let
it edit none, so the offer is still made, and refused, there.

Every offer carries the same id, `BODY_AMENDMENT`, and the fold applies
an id once: after a path has accepted the edit, every later offer on it
is refused, as `AlreadyApplied` while the run is taking records and as
`RunIsOver` in a state where the run has finished, a check the fold
makes first, so a path holds at most one amendment. An id per offer
would let a path edit each task in turn, and every combination of edits
would be states of its own; the fixed id keeps each seeded census small
enough to close. The seeded members' sizes measured in these notes
predate this offer.

## `mod tests` › `fn apply_seed_event(`

One event of a seed, applied to the fold and appended to the trace, or a
panic naming the refusal: a seed is a prefix the fold accepts event by
event, never a trace assumed.

## `mod tests` › `fn carry_to_queued_candidate(`

One original carried from its dispatch to a queued candidate: dispatched,
its attempt started, its candidate prepared and created — four events.

## `mod tests` › `fn carry_ready_originals(`

Every original the fold has ready, in key order, carried to a queued
candidate; readiness is read before each, since the fold answers it and
the census does not assume it.

## `mod tests` › `fn engaged_originals_prefix(shape: PlanShape) -> (TopologyFold, Vec<TopologyEvent>) {`

The seed of a shape's seeded census, by one rule for the three shapes:
every original the shape has ready is carried to a queued candidate, and
where that engaged one original alone, it is integrated at sequence 0
and the originals its merge releases are carried too. So the chain seeds
aleph merged and bet queued (11 events: the only two-original engagement
a chain admits), the fan-out seeds aleph merged and bet's and gimel's
candidates queued (15 events: the seed the family's one seeded member held
before this rule existed, event for event), and the join seeds aleph's
and bet's candidates queued with nothing merged (9 events: its two roots,
each a rejection away from a repair, so two lineages are as near as two
repairs). Each seed engages at least two originals, which
`every_plan_shape_is_a_closing_member_of_the_family` holds it to.

## `mod tests` › `fn seeded_census(shape: PlanShape) -> &'static Census {`

The seeded census of one plan shape: from [`engaged_originals_prefix`],
the integration path alone (`integration_path_classes`) — each queued
candidate integrated or rejected, each repair dispatched, carried to a
queued candidate and integrated in its turn — explored to closure under a
ceiling of 5,000 states, memoised per shape. Measured 2026-09-16 from the
family artifact (`UPSTROKE_CENSUS_SUMMARY`) at the tree whose generator
publishes repairs: the chain closes in 25 states from its 11-event seed
(1,317 offers, 25 accepted), the fan-out in 31 from its 15-event seed
(1,756 offers, 32 accepted), the join in 75 from its 9-event seed (4,477
offers, 91 accepted); none is truncated, no state sits past a trace of 27
under the trace ceiling of 48, and the only unfinished dead ends are at
the sequence bound with no transaction open and a candidate still queued
— one in the chain, one in the fan-out, three in the join
(`no_seeded_census_has_a_dead_end_below_the_sequence_bound`). Each
reaches the fourth sequence and the second repair; the fan-out and the
join reach the second lineage, one rejection of each of two originals'
candidates; the chain reaches one lineage, because its seed merges aleph,
a rejected bet's repair has no rung at or above the repair floor and asks
a person — a question this generator never answers, so the run parks with
gimel pending — and gimel's rejections repair one lineage. Its `reaches`
names the two dimensions it reaches and not the third.

**Until 2026-09-16 no repair was integrated in any member, the prefix
included, and these notes said the opposite of the fan-out member.**
Every publication the generator built carried `satisfies: [key]`, the
fold derives a repair's closure as its whole parent chain, so a repair's
`merge_prepared` was refused wherever it was otherwise admissible, no
`task_merged` of a repair followed, and three of the seeded members' six
unfinished dead ends sat below the sequence bound with that wrongly built
publication as their only way forward (the chain then closed in 22
states, the fan-out in 25, the join in 49). Filed as
`G5-CLAUSE1-CENSUS-NO-REPAIR-IS-EVER-PUBLISHED` and fixed in the same
pull request after its first review: `satisfies_for` and
`lease_release_for` build every publication and merge from the fold, as
the emitter does, and
`every_seeded_census_publishes_a_repair_and_releases_its_lineage_lease`
holds every seeded member to a repair publication accepted, its lineage
lease released at the merge, its root merged, and the self-satisfies
negative refused with the closure. With the fix the prefix makes 175,800
offers of a repair's `merge_prepared` or `task_merged`, the negative
apart, and the fold accepts 379 of them: 169 whose successors the prefix
explores and 210 `Truncated`, accepted where the state ceiling left no
room. The chain accepts 3 of 32, the fan-out 6 of 88 and the join 14 of
232, none truncated (measured for #302's round-1 repair, the split by its
second review). The artifact's `accepted` counts the first kind alone and
its `truncated_offers` the second. Until
PR10's round 2 the fan-out seed had two originals merged and one
candidate, whose two repairs were one lineage. The prefix reaches every
bound at its own ceiling (measured in round 6), so these members exist as
the family's closing censuses, one per shape, rather than as the only
route to any bound.

## `mod tests` › `fn reached_dimensions(censuses: &[&Census]) -> BTreeMap<&'s…`

What each census reached in every declared dimension, from its states
and traces: the largest value any state holds.

## `mod tests` › `fn census() -> &'static Census {`

The prefix census of the family: the fan-out plan under the packet's
bounds, explored breadth-first to `CensusBounds::default().max_states`
states. The bounded space is larger than that ceiling by orders of
magnitude, so the census stops there and says so (`truncated`); every
assertion over it is over the explored set. At that ceiling it reaches
every declared bound on its own (`reached_dimensions`, held by
`every_declared_dimension_is_reached_at_its_bound`); the seeded censuses
(`seeded_census`) close, one per plan shape, and reach the sequence and
repair bounds again from their seeds, the fan-out's and the join's the
lineage bound too.

## `mod tests` › `struct FamilyMember {`

One member of the census family the amended `decisions.bounded_census`
describes: its name, the plan shape its fold was started with (`shape`,
held to the root fold's registry by
`every_plan_shape_is_a_closing_member_of_the_family`, so the field cannot
name one shape while the census explores another), its census, the
dimensions it exists for and reaches at their bound, whether its generator
is the restricted one of a seeded census, and that generator — so a test
that re-offers a member's classes at its states offers the ones the member
was explored under, and a test that replays a member's traces replays
them under its shape's inputs.

## `mod tests` › `fn family() -> [FamilyMember; 4] {`

The family: the prefix, then one seeded census per plan shape in
`PlanShape::ALL`'s order — the chain, the fan-out and the join. The union
of their explored states is what every coverage assertion of
`bounded_census` runs over; a member's `reaches` is what
`the_prefix_reports_its_truncation_and_every_seeded_census_closes` holds it
to, and its `shape` what
`every_plan_shape_is_a_closing_member_of_the_family` holds it to. Until
2026-09-16 the family was two members, both fan-out; Gate 5's second run
failed clause 1 on exactly that, since the bounds line names three shapes
and the union explored one.

## `mod tests` › `fn declared_bound(name: &str) -> u32 {`

The packet's bound for one named dimension, read from
`CensusBounds::default().dimensions()`.

## `mod tests` › `fn declined_sibling_of(fold: &TopologyFold) -> Option<Vec<TopologyEvent>> {`

The census reaches no cancelled verification: no explored state of the family has a lineage failure
meet an open verification of its lineage, and none has a candidate queued behind an open
verification, because a lineage failure that meets a verification needs a second, concurrently
active member of the verifying lineage and only a `task_spawned` registers one. So the cancelled
verification, which the record and then its one interrupted terminal meet, is witnessed on planted
states, as the coordinator's L13 tests plant them: a sibling spawned into the verifying lineage,
dispatched, parked with a question and declined, applied to an explored verifying state.

## `mod tests` › `fn the_prefix_reports_its_truncation_and_every_seeded_census_closes() {`

The amended ST-14, member by member: the prefix explores to its stated
state ceiling and reports truncation; every seeded census closes — not
truncated, the frontier exhausted under its state ceiling, no state at the
trace ceiling — names the dimensions it exists for and reaches each at its
bound; and every dimension the prefix does not reach at its ceiling is named
by some seeded census. Measured, that last set is empty: the prefix alone
reaches all ten bounds at 20,000 states, and the test says so rather than
leaving the contract's per-dimension clause to hold vacuously in silence — a
generator change that left a dimension to the prefix's ceiling would fail
here and would need a seeded census named for it. And the seeded members
are one per plan shape: the set of their shapes is `PlanShape::ALL` and
their count its length, so a shape dropped from the family fails here as
well as in `every_plan_shape_is_a_closing_member_of_the_family`.

Memoised rather than re-explored per test: the search is deterministic
and the value is shared behind `&`, so a second run would be the same
bytes at the price of another five million `plan_transition` calls. Sharing it is what makes the independent re-derivation in
`the_census_transition_table_is_reproducible_from_the_folds_alone`
affordable.

## `mod tests` › `fn every_key(fold: &TopologyFold) -> Vec<TaskKey> {`

Every key the fold registers: the originals and the repairs.

## `mod tests` › `fn common(fold: &TopologyFold) -> bool {`

-----------------------------------------------------------------------
The independent oracle

Every expectation below is computed from the *dimension tuple* by
`run_end_policy.derived_outcome`'s own chain — not by calling
`derived_outcome`, and not from a constant the fold also reads.
-----------------------------------------------------------------------

## `mod tests` › `fn common(fold: &TopologyFold) -> bool {`

`common`: no generation in {OpenNoAttempt, InFlight, Promoting,
RetainedIdle} and no unresolved integration transaction.

## `mod tests` › `fn backoff_pending(fold: &TopologyFold) -> bool {`

`backoff_pending`: any task Deferred or any candidate
verification-deferred.

## `mod tests` › `fn questions_open(fold: &TopologyFold) -> bool {`

`questions_open`: any open question.

## `mod tests` › `fn blocked(fold: &TopologyFold, key: TaskKey) -> bool {`

Whether `key` can never run: one of its dependencies, transitively,
has failed, so the task stays Pending and the run completes around it.

## `mod tests` › `fn complete_shape(fold: &TopologyFold) -> bool {`

The Complete arm's own condition, read off the durable state.

## `fn complete_shape(fold: &TopologyFold) -> bool` › `let every_task_terminal = every_key(fold).iter().all(|key| {`

"every task is Merged, Failed, or Pending with a Failed task in its
transitive dependency closure". `every_key` ranges over the originals and
the repairs the fold registered, and `blocked` reads the Pending case's
transitive closure — the fan-out, chain and join shapes all have
dependencies to fail.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `for member in family() {`

ST-14's headline: `NotEnding` or exactly one outcome at every
explored state, and the `FoldError` arm never reached — over every member
of the family, so over the union.

Run through `TotalityAudit` rather than over `state.outcome`,
because `state.outcome` is written by the explorer this assertion is
evidence about: see that type's own documentation, and
`the_totality_audit_reports_a_fold_error_a_normalisation_and_a_short_domain`
for the three failures it is shown reporting.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `assert!(`

The arm the design argues is unreachable, counted from the recorded
value and from a fresh evaluation of the same fold alike.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `let reached: BTreeSet<usize> =`

The domain first, and named from somewhere other than the list being
audited: the seed, plus every state some accepted offer landed on.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `assert!(not_ending > 0 && ending > 0, "{not_ending}/{ending}");`

Both answers occur, so totality is a statement about a range rather
than about a constant.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `for state in census.states() {`

And each answer is the one the dimension tuple implies, by the
packet's precedence chain rather than by the function under test.

## `fn the_derived_outcome_is_total_over_every_explored_state()` › `match &state.outcome {`

The necessary conditions of the two arms the oracle above does
not compute forwards, asserted backwards.

## `fn a_state_with_admissible_work_and_no_budget_exceeded_clas…` › `for member in family() {`

Over every member of the family; the seeded members' restricted generator
offers no `budget_exceeded`, so each has a pre-budget interval and no
post-budget state, and the test asserts that rather than skipping them. The
pre-`budget_exceeded` counterexample the packet names: a run
with structurally admissible work and no budget record is NotEnding
*whatever the unmodeled spend*, and BudgetExceeded only after the
record exists.

## `fn a_state_with_admissible_work_and_no_budget_exceeded_clas…` › `let admissible_work = every_key(fold).iter().any(|key| {`

The prefix itself: a dispatched, un-attempted generation is
admissible work, and there is no budget record.

## `fn a_state_with_admissible_work_and_no_budget_exceeded_clas…` › `assert!(before > 0, "no pre-budget_exceeded prefix was explored");`

Both halves of the counterexample are populated, so neither branch
above is vacuous.

## `fn every_deferred_state_has_a_legal_next_transition()` › `for member in family() {`

Over every member of the family, each re-offered its own generator's
classes; the seeded members' generator offers no deferral, so they hold no
deferred state, and the test asserts that rather than skipping them.
`coverage_assertions`: "every state with a Deferred task or
verification-deferred candidate has at least one legal next
transition (defer_wait_elapsed when neither halting nor
budget-stopped; otherwise a closure transition or
run_finished(Halted | BudgetExceeded))".

*Every* state, and a state the search recorded and declined to
extend is a state it recorded — unexpanded is not unreached. So the
condition is evaluated where the packet states it, against the fold,
rather than read off the offers the explorer happened to write down.

The recorded table is evidence for a different claim: that the
answers the explorer wrote are the answers the fold gives. That is
asserted too, below the ceiling where there are any, and asserted as
agreement with the evaluation rather than in place of it.

## `fn every_deferred_state_has_a_legal_next_transition()` › `if !backoff_pending(&state.fold) || state.fold.finished().is_some() {`

A run that has appended its `run_finished` has ended; its
deferred items are void with it (Halted) or resumably open
(BudgetExceeded), and neither is a transition this log can still
make. The assertion is about live states.

## `fn every_deferred_state_has_a_legal_next_transition()` › `let accepted: BTreeSet<String> = classes(&state.fold)`

The semantic answer, evaluated against the fold: every class the
census was explored with, offered to the real `plan_transition`
at this state. No successor is built, nothing is recorded, and
the search's ceiling is untouched — so a state the search
declined to extend is still a state this condition can be asked
of.

## `fn every_deferred_state_has_a_legal_next_transition()` › `assert_eq!(`

Nothing is recorded here, which is what makes the evaluation
above the only evidence rather than a second reading of the
explorer's own record. Pinned rather than assumed: were a
ceiling state extended after all, this branch would be
asserting about a state the other branch already covers.

## `fn every_deferred_state_has_a_legal_next_transition()` › `assert_eq!(`

And the accessor over that record. Both halves of what
`has_legal_transition` promises — that it is about *this*
state and about acceptance rather than about
`plan_transition` returning at all — are pinned by
`has_legal_transition_is_local_to_the_state_and_excludes_refusals`,
which is what makes this line depend on a tested predicate
rather than on a second reading of the same record.

## `fn every_deferred_state_has_a_legal_next_transition()` › `let recorded: BTreeSet<String> = census`

Below the ceiling the explorer did record answers, and they
are the fold's — label for label. Asserted so the evaluation
above cannot be a weaker oracle quietly standing in for the
recorded one.

## `fn every_deferred_state_has_a_legal_next_transition()` › `assert!(`

`precedence_consequences`: after a halting settlement or
budget_exceeded, no defer_wait_elapsed is appended — halt and
budget outrank backoff. What remains is the closure
procedure: drain the in-flight settlements, complete the
owed promotions and publications, close the open
generations, and end.

## `fn every_deferred_state_has_a_legal_next_transition()` › `assert!(`

PR3-ST14-006: the ceiling branch is the one this assertion used to
skip, and a branch that runs over nothing asserts nothing. Both arms
of the packet's condition are required to reach it, so neither is
carried by the states below the ceiling alone.

## `fn every_deferred_state_has_a_legal_next_transition()` › `assert!(`

The packet's condition names two classes — "a Deferred task **or**
verification-deferred candidate" — and this fixture's class set
offers no `merge_verification_unavailable`, so the only one it can
reach is the first. Stated as an assertion rather than left to be
discovered, and answered beside it: the second class is reached by
`a_verification_deferred_candidate_is_a_deferred_state_with_a_way_out`.

## `mod tests` › `fn deferral_classes(fold: &TopologyFold) -> Vec<Candidate> {`

The classes the verification-deferral census offers.

## `fn a_verification_deferred_candidate_is_a_deferred_state_wi…` › `let census = Census::explore(`

The other half of `coverage_assertions`' deferred-state condition.
`every_deferred_state_has_a_legal_next_transition` runs over a
fixture whose only deferred item is a Deferred *task*, so the
verification-deferred candidate — a different field, on a different
record, cleared by a different rule — gets its own census rather
than a claim that the first one covered it.

## `fn a_verification_deferred_candidate_is_a_deferred_state_wi…` › `assert!(`

And the deferral is what makes the candidate ineligible: the
verification it just refused cannot be restarted from here.

## `fn a_verification_deferred_candidate_is_a_deferred_state_wi…` › `assert!(state.fold.halted_at().is_none());`

Neither halting nor budget-stopped, so the packet's first arm
applies verbatim: `defer_wait_elapsed` is the way out.

## `fn a_verification_deferred_candidate_is_a_deferred_state_wi…` › `assert_eq!(`

A deferred candidate holds the run open whatever else is true.

## `fn the_publication_relations_are_exercised_in_both_directio…` › `let members = family();`

The accepted and refused label sets are the unions over the family's
members. `coverage_assertions`: every `merge_prepared(fast)` matching the
relation is accepted and every mismatch refused, and the stale_clean
and already_present relations exercised both ways. Both directions
of each, over the states the census actually reached.

## `fn the_publication_relations_are_exercised_in_both_directio…` › `assert!(census.transitions().iter().any(|transition| {`

A fast publication with a prepared pin is refused everywhere. Of the
four fast clauses, two are about a field's presence rather than about
two SHAs agreeing: the prepared pin, checked here, and the
verification record, whose own hostile candidate
(`merge_prepared/fast/with-verification`) is asserted refused the same
way.

## `fn no_offer_is_unmapped_and_every_class_is_offered_everywhe…` › `for member in family() {`

Over every member of the family, each held to its own generator's offers;
the prefix explored exactly to its state ceiling and reports truncation,
each seeded member closed with no truncated offer at all. "no (state, event
class) pair is unmapped": every offer produced an
acceptance or a refusal, and the count is the product rather than
whatever survived.

## `fn no_offer_is_unmapped_and_every_class_is_offered_everywhe…` › `assert!(!census.accepted_labels().is_empty());`

Both directions occur for the census as a whole, and the search ran
to exhaustion rather than stopping at its state ceiling.

## `fn replaying_every_explored_trace_reaches_the_state_it_was_…` › `for member in family() {`

INV-02 over the whole explored set of every member of the family: the live path and the replay
path are one transition function, so a trace folded event by event
during exploration and the same trace replayed from nothing must be
the same state. Each trace is replayed under its member's own shape
(`inputs_for(member.shape)`): a chain's `run_started` freezes a registry
the fan-out's plan does not derive, so a replay under the wrong plan is a
refusal and not a comparison.

## `fn replaying_every_explored_trace_reaches_the_state_it_was_…` › `let again = TopologyFold::replay(inputs_for(member.shape), &state.trace)`

Replaying twice is equal, which is the property a resume needs
and a fold with hidden state would not have.

## `fn the_census_reaches_every_outcome_and_says_what_it_did_no…` › `let mut compared = 0;`

And each is accepted as a `run_finished` exactly where it is derived
and refused everywhere else: the guard is a comparison, not a
validity check.

## `fn the_census_reaches_every_outcome_and_says_what_it_did_no…` › `if state.fold.finished().is_some() {`

A second `run_finished` is refused whatever the derived outcome,
so the comparison the guard makes is only visible before the
first one. Both halves are asserted.

## `mod tests` › `fn the_census_runs_at_the_packets_bounds_and_says_where_it_stopped() {`

The bounds the census runs under are the packet's
(`decisions.bounded_census.bounds`: three originals, two repairs and two
lineages, two generations per task, two attempts per generation, four
integration sequences, verification defers per candidate under the
fixture's `max_defers` of two — one, the allowance's last outage parking —
two open questions, one review pass, two resumes), asserted number by
number, and the fixture is what they name:
three originals fanning out from aleph, rejections registering repairs, a
repair dispatched, a lineage lease held somewhere in the explored set. And
the census is truncated at its state ceiling and says so: the space under
these bounds does not close under 20,000 states — nor under the 50,661,094
abstract states the PR10 orchestrator's research reached without closing —
and a census that stopped there must not read as exhaustive.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `let started = run_started();`

Distinct-value counts, so "hostile" is checkable.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `let limits = BTreeSet::from([`

Three limits, three numbers.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `let efforts = BTreeSet::from([`

Four efforts, four values.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `assert_ne!(started.chains[0].tiers.len(), started.chains[1].tiers.len());`

The two tasks differ in ladder length, attempts allowance, kind and
region, so no relation over them can pass by symmetry.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `let shas = BTreeSet::from([`

Every symbolic sha a relation compares is a different literal: base,
the two candidate commits, the moved head, the proposal, and the
three deliberate non-matches.

## `fn the_fixture_varies_every_field_a_relation_reads()` › `assert_ne!(started.registry_digest, String::new());`

The digest is derived from the record rather than pinned, so a
fixture whose plan moved fails to start rather than folding on a
guess.

## `fn a_census_that_hits_its_ceiling_says_so()` › `let tight = CensusBounds {`

The truncation flag is the one thing standing between "explored
everything" and "explored the first six hundred", so it is asserted
in both directions rather than trusted.

## `fn a_census_that_hits_its_ceiling_says_so()` › `let shallow = CensusBounds {`

And the trace ceiling bounds the search without silently dropping
offers: a state at the ceiling is recorded and simply not extended.

## `fn a_census_that_hits_its_ceiling_says_so()` › `max_trace: 2,`

The seed trace already holds `run_started`, so a ceiling of two
extends the root and nothing beyond it.

## `fn a_transaction_class_is_reachable_and_blocks_the_run_from…` › `let census = census();`

The one relation the totality oracle above leans on hardest — that
an unresolved integration transaction makes `common` false — needs
a state that actually has one, or the oracle is asserting over an
empty set.

## `fn a_transaction_class_is_reachable_and_blocks_the_run_from…` › `let classes_seen: BTreeSet<&'static str> = with_transaction`

Both transaction classes are reached, so `common` is false for the
verification-running case and for the publication-owed case alike.

## `mod tests` › `fn state_at(id: usize, fold: TopologyFold, outcome: DerivedOutcome) -> CensusState {`

-----------------------------------------------------------------------
PR3-ST14-001 — the totality assertion's own independence
-----------------------------------------------------------------------

## `mod tests` › `fn state_at(id: usize, fold: TopologyFold, outcome: DerivedOutcome) -> CensusState {`

A hand-built state, for feeding the checker something the explorer
would never produce.

## `mod tests` › `fn fold_with(outcome: &DerivedOutcome) -> TopologyFold {`

A fold the census actually reached whose outcome is this one.

## `fn the_totality_audit_reports_a_fold_error_a_normalisation_…` › `let ending = fold_with(&DerivedOutcome::Ending(RunOutcome::Complete));`

`the_derived_outcome_is_total_over_every_explored_state` asserts
through `TotalityAudit`, and on the real census every list it
returns is empty — which is also what a checker that does nothing
returns. So the checker is shown three failures it must report,
built by hand because a census cannot be asked to produce them.

## `fn the_totality_audit_reports_a_fold_error_a_normalisation_…` › `let sentinel = vec![`

(1) Filtering. A `FoldError` is reported even when it is only the
*recorded* value and a fresh evaluation of the fold beside it
disagrees: a checker that quietly preferred one side could reach
zero by discarding the other.

## `fn the_totality_audit_reports_a_fold_error_a_normalisation_…` › `let normalised = vec![state_at(0, ending.clone(), DerivedOutcome::NotEnding)];`

(2) Normalising. A state recorded `NotEnding` over a fold that ends
is a disagreement, named by id rather than resolved.

## `fn the_totality_audit_reports_a_fold_error_a_normalisation_…` › `let short = vec![`

(3) Skipping. The domain is what it was handed, in order, so a
caller comparing it with the ids something else computed sees a gap
rather than a shorter list that still looks total.

## `fn the_totality_audit_reports_a_fold_error_a_normalisation_…` › `let clean = vec![`

And the honest list, so the three above are differences rather than
the only thing this checker ever says.

## `fn the_census_transition_table_is_reproducible_from_the_fol…` › `for member in family() {`

Over every member of the family, each under the generator it was
explored with: until PR10's round 7 this ran over the prefix alone, and
it is the only test that holds a row's `from` to the state it was
recorded at, its label to the offer, a refusal to the fold's own reason
and an acceptance to the fingerprint applying the offer reaches — so a
seeded census with a wrongly mapped row passed every family-wide check
(the round-7 fix-check lens, P1; the recipe
`census-seeded-row-misattributed`, `from = usize::MAX` on the seeded
census's first row, fails it now at the seeded member's state 0).

PR3-ST14-001, the half no loop over `states()` can reach: a
successor that was dropped before it was recorded is not in
`states()`, so nothing that reads `states()` can miss it.

This does not read the record and check it for consistency with
itself. It re-derives the whole table from the folds and the class
function — the real `plan_transition`, the real `apply_delta` — and
requires the record to be what that derivation produced. Every way
the explorer could edit its own evidence lands here: an accepted
offer filed as a refusal, a refusal filed as an acceptance, an edge
pointing at a state that is not the one applying the delta reaches,
an outcome rewritten on the way in, or a row no offer produced.

## `fn the_census_transition_table_is_reproducible_from_the_fol…` › `assert_eq!(`

And the public accessor, re-derived without reading the
transition list at all: an accepted delta exists *at this state*
or it does not.

## `fn the_seed_state_is_evaluated_rather_than_assumed_not_endi…` › `let ended = census()`

A3-ST14-021: an explorer that writes `NotEnding` for its seed — the
one state no transition produced — and evaluates only the
successors. Every assertion over a census seeded from `started()`
survives it, because that seed *is* NotEnding.

So the seed is one the answer cannot be guessed at: a state the
census itself reached with the run already over, re-explored under a
trace ceiling that extends nothing.

## `mod tests` › `fn unresolvable_merge() -> TopologyEvent {`

-----------------------------------------------------------------------
PR3-ST14-003 — what `has_legal_transition` promises
-----------------------------------------------------------------------

## `mod tests` › `fn unresolvable_merge() -> TopologyEvent {`

A merge no state of this fixture accepts: there is no open transaction
for it to resolve.

## `fn has_legal_transition_is_local_to_the_state_and_excludes_…` › `let refusals = Census::explore(`

PR3-ST14-003. `every_deferred_state_has_a_legal_next_transition`
only ever asserts this accessor *true*, so a predicate that answers
true too often passes it: a global existential over the whole
census, or one that counts a refusal as progress. Both are answered
here by censuses in which the honest answer is `false`.

## `fn has_legal_transition_is_local_to_the_state_and_excludes_…` › `let refusals = Census::explore(`

Refusals only. `plan_transition` returning `Err` is the fold
working, not the run moving.

## `fn has_legal_transition_is_local_to_the_state_and_excludes_…` › `let mixed = Census::explore(`

Locality: one state that can move beside one that cannot. A global
existential answers `true` at both.

## `fn has_legal_transition_is_local_to_the_state_and_excludes_…` › `assert_eq!(mixed.outgoing(1).count(), 1);`

The dead state's offers were made and answered; it is not a state
the search declined to extend.

## `fn has_legal_transition_is_local_to_the_state_and_excludes_…` › `assert!(!mixed.has_legal_transition(2));`

An id no state carries has no offers, and so no legal transition —
the answer a whole-census existential cannot give.

## `mod tests` › `fn verification_started(`

-----------------------------------------------------------------------
PR3-ST14-002 — what the abstraction key must keep
-----------------------------------------------------------------------

## `mod tests` › `fn verification_started(`

A stale-clean verification of a candidate, with the three fields the
`merge_prepared` relations are about named.

## `mod tests` › `fn consumed_verification_defers_survive_publication() {`

R14's `verification_defers` after the candidate it counts is published (the round-4 contract
lens, F1): the deferred-verification trace observed reads `Present(1)`; the wait elapses, the
verification starts and prepares stale-clean, and `task_merged` removes the queue entry — and
the observation still reads `Present(1)`, because the ledger counts the outage events of the
durable prefix rather than the entries of the current queue, where the unit vanished until PR10's
round 4.

## `mod tests` › `fn deferred_verification_trace() -> Vec<TopologyEvent> {`

The queued candidate's trace with its verification started and deferred by one outage; the fold
helper beneath replays it, and the ledger's observers take both.

## `mod tests` › `fn queued_candidate_trace(paths: PathSet) -> Vec<TopologyEvent> {`

The prefix every abstraction witness below shares: one task's
generation carried as far as a queued candidate over `paths`.

## `fn queued_candidate_trace(paths: PathSet) -> Vec<TopologyEv…` › `candidate_prepared_over(ALEPH, 0, 1, paths.clone()),`

No `attempt_finished{Succeeded}` between them: `candidate_prepared`
is the sole successful settlement for a candidate-producing
attempt, and the fold refuses the pair since the 2026-08-27
CONFORM ruling. A prefix that still built it would be refused
here rather than silently exploring a shape no run can write.

## `mod tests` › `fn queued_candidate_at(base: CommitSha, commit: CommitSha) -> Vec<TopologyEvent> {`

The two candidate-side witnesses' shared prefix: `aleph`'s first
generation carried to a queued candidate, with the two labels the fast
publication relations compare a candidate against as parameters.

Each label is carried by more than one event, and the fold is why: it
refuses a `candidate_prepared` whose base disagrees with its
generation's dispatch, one whose parent is not its own base, and a
`task_candidate_created` promoting a commit the prepared record does not
hold. So the reachable unit of variation is one *label* across a trace
rather than one field of one event — checked on the trace by
[`WitnessShape::OneLabel`] and on the state the fold kept by
[`RecordedOperand`].

## `fn queued_candidate_at(base: CommitSha, commit: CommitSha) …` › `candidate_prepared_at(ALEPH, 0, 1, region(ALEPH), base, commit.clone()),`

The settlement is `candidate_prepared` itself; see the sibling
prefix above.

## `mod tests` › `fn fast_publication(base: CommitSha, commit: CommitSha) -> TopologyEvent {`

The fast publication of `aleph`'s first candidate at one head, settling
aleph alone — its closure, as an original.

The two labels are the offer side of the two relations
`decisions.bounded_census.abstraction` retains, so an offer built from
one witness leg's own labels is exactly the question the other leg has
to answer differently. How each is compared differs, and the refusals
the witnesses draw say which:

* *the base* — `check_merge_prepared`'s own line, refusals[9]: the head
  a fast publication expects is the candidate's recorded base.
* *the commit* — through the identity the publication cites, because
  `self_consistency` refuses a fast publication whose `proposed_sha` is
  not the commit it names and `prepared_candidate` refuses a citation of
  a commit the log never recorded. The two compose into "proposed_sha
  versus the candidate's commit label", and the fold's own later
  comparison of the two is unreachable for a well-formed fast event.

## `mod tests` › `fn prepared_record(fold: &TopologyFold) -> PreparedCandidate {`

The `candidate_prepared` record `aleph`'s first generation kept.

## `mod tests` › `enum WitnessShape {`

How a witness pair's two traces are known to differ by one thing.

## `enum WitnessShape` › `OneField { from: String, to: String },`

One event replaced, and one string-valued field of it changed:
substituting the old value for the new in the replaced event's own
rendering reproduces it exactly, which no two-field change does.

## `enum WitnessShape` › `OneLabel { from: String, to: String },`

One symbolic label replaced throughout, in however many events
carry it: substituting the old label for the new across the whole
trace's rendering reproduces it exactly, so nothing else moved.

Distinct from [`Self::OneField`] rather than a laxer version of it
— a pair that moves one event is required to declare itself
`OneField`, so this variant cannot become the place a two-field
change hides.

## `enum WitnessShape` › `OneRegion,`

One event replaced through a helper that takes the region as its
only parameter.

## `enum WitnessShape` › `OneAppend,`

One event appended whose whole documented effect is the relation.

## `enum WitnessShape` › `Reordered,`

The same events in a different order.

## `mod tests` › `enum RecordedOperand {`

The one field of the recorded [`PreparedCandidate`] a candidate-side
witness moves.

[`WitnessShape`] is a claim about the two traces; this is the same claim
about the state the fold kept, and they are not the same claim. A trace
that varies one label could still leave the fold recording two
differences, or none, and it is the record that the relations read.
Checked the way `OneField` checks an event: copy the named field across
and require the two records to become equal.

## `struct RelationWitness` › `opposed: Option<(TopologyEvent, TopologyEvent)>,`

A pair of offers, the first accepted at `left` and refused at
`right` and the second the mirror. A fingerprint difference says
the key kept the relation; this says the relation was worth
keeping.

## `struct RelationWitness` › `recorded: Option<RecordedOperand>,`

What the two legs' recorded candidates differ in, when the witness
varies the candidate side.

## `fn abstraction_witnesses() -> Vec<RelationWitness>` › `let mut aleph_first = vec![run_started_event()];`

Two candidates, queued in each order. The same events, so nothing
but the queue's order can tell the two states apart.

## `fn abstraction_witnesses() -> Vec<RelationWitness>` › `candidate_prepared(key, 0, 1),`

`candidate_prepared` settles the attempt; see the prefix
helpers above.

## `fn abstraction_witnesses() -> Vec<RelationWitness>` › `let shared_commit = candidate_of(ALEPH, 0).commit_sha;`

The candidate side of the two fast relations. `expected_head` and
`proposed_sha` above vary the *offer*; these vary what an offer is
compared against — the candidate's own base and its own commit —
which no offer-side witness reaches, because the fixture hardcodes
one base and derives one commit per key and generation. So a key
that dropped either operand would confuse two states the fast
relation answers oppositely, and every witness above would stay
green. See `fast_publication` for which comparison each draws.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `let witnesses = abstraction_witnesses();`

PR3-ST14-002. A key that forgets a relation cannot be caught by
looking at what the census explored: the two states it confuses
become one, and the second is never recorded, so nothing downstream
has anything to miss. It is caught by handing it two states that
differ in exactly one retained relation and requiring two answers.

`decisions.bounded_census.abstraction`: "all relational predicates
used by plan_transition retained (... overlap ... verification_deferred
and defers per candidate ... queue order ... and the merge_prepared
relations — expected_head versus the candidate's base label,
proposed_sha versus the candidate's commit label or the pinned
proposal label, prepared_ref presence)".

PR3-ST14-005: two of those relations have an operand on each side.
`expected_head` and `proposed_sha` are the offer's; the candidate's
base and the candidate's commit are the state's, and a key that
dropped either would leave every offer-side witness green. They get
witnesses of their own below, and a second obligation with them:
distinct fingerprints, *and* one fast publication that the two legs
answer in opposite directions.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `assert!(`

And the two answers the key owes.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `match &witness.shape {`

The witness is one difference, checked rather than asserted into
being by the way it was written.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `assert_eq!(`

And the second obligation is carried by both candidate-side operands
rather than by whichever one was written first.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `if let Some(operand) = &witness.recorded {`

The trace's one difference, again as one difference in the
record the relations actually read.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `if let Some((for_left, for_right)) = &witness.opposed {`

For the candidate-side pairs, what the difference is *for*: one
publication, accepted at one leg and refused at the other. Both
directions, so a leg that refuses everything — an unreachable
trace, a candidate that never queued — cannot pass for a witness
by refusing the one offer aimed at it.

## `fn the_abstraction_key_separates_states_that_differ_in_one_…` › `let named: BTreeSet<&str> = witnesses.iter().map(|witness| witness.relation).collect();`

Every relation named once, so a witness cannot be counted twice.

## `mod tests` › `fn overlap_classes(fold: &TopologyFold) -> Vec<Candidate> {`

The overlap census: one route, branching only where a region is chosen.

## `fn an_overlapping_region_is_explored_and_changes_a_transiti…` › `let census = Census::explore(`

PR3-ST14-002's other half: A3-ST14-014 normalises AB to A or drops
path regions from the key. `decisions.bounded_census.abstraction`
names three regions, and AB is the only one under which the overlap
relation answers differently. The join shape is explored here: aleph and
bet independent, so region A leaves bet dispatchable while aleph is parked
and region AB does not.

The two states here differ in one thing: whether `aleph`'s candidate
lease covers `bet`'s region as well as its own. Under A, `bet` is
still dispatchable, so the run has structurally admissible work and
does not end. Under AB it is lease-blocked, `aleph`'s own queued
candidate is ineligible behind its open question, and the run is
Parked — so `run_finished(Parked)` is refused at one and accepted at
the other. Alias the two and one of those two answers is not in the
census at all.

## `fn an_overlapping_region_is_explored_and_changes_a_transiti…` › `assert_eq!(wide.trace.len(), narrow.trace.len());`

The traces differ in exactly one event, and in that event only the
region.

## `fn an_overlapping_region_is_explored_and_changes_a_transiti…` › `assert_eq!(differing, vec![3], "more than the region moved");`

**Index 3, because the trace is one event shorter than it was.** The
explorer keeps the transitions the fold accepts, and since the
2026-08-27 CONFORM ruling `attempt_finished{Succeeded}` is not one:
`candidate_prepared` is the sole successful settlement, so that edge
is gone from the graph and every trace through a promotion loses a
step. The index is regenerated from the shorter trace rather than the
assertion being loosened — it is still "exactly one event differs,
and in it only the region".

## `fn an_overlapping_region_is_explored_and_changes_a_transiti…` › `assert_ne!(wide.id, narrow.id);`

Two states, and two different answers to the same offer.

## `fn an_overlapping_region_is_explored_and_changes_a_transiti…` › `assert_ne!(region(ALEPH), overlap_region());`

Both regions really are in play, and AB is neither of the other two.

## `mod tests` › `fn every_declared_dimension_is_reached_at_its_bound() {`

`dimensions()` is every dimension `CensusBounds` declares, read off the
struct's own rendering minus the two search limits, so a bound added to the
struct and forgotten there fails. Each declared bound is then measured from
the explored states themselves (`reached_dimensions`: the registry's
originals and repairs, the generations and attempts per task, the next
sequence, the defers, the open questions, the epoch, the review passes a
verified publication records) and held by **equality**, never merely below:
the family's union reaches every declared bound, the test says which
member reaches each (a member that names a dimension must be among them),
the prefix reaches all ten on its own at its state ceiling (until round 6
the assertion covered seven, and the notes said the deep census was the
only route to the other three; the measurement says otherwise), and each
seeded census reaches the fourth sequence and the second repair, the
fan-out's and the join's the second lineage and the chain's one
(`fn seeded_census` says why), each closing under its ceilings. A boundary
the family did not reach
is not evidence it explored it — which is what `PR3-ST14-004`'s below-bound
assertion used to read as, and what the round-1 review of PR10 refused.

## `mod tests` › `fn production_arms() -> BTreeSet<&'static str> {`

The arms of the production dispatch, read from the source of
`check_started_run` (`src/topology/fold/start.rs`): every
`TopologyEventBody::Variant` the match names, mapped to its wire kind
through the `kind()` table in `src/topology/events.rs`.

## `mod tests` › `fn every_plan_transition_arm_is_executed_by_the_census() {`

`coverage_assertions[0]`: every `plan_transition` arm executed at
least once — the arms enumerated from the production source, the
executions from the transitions of every member of the family, whose
kinds the explorer records as it offers. Both ways: an arm no offer reached fails, and
an offered kind the dispatch has no arm for fails.

## `mod tests` › `fn expected_dependency_keys(shape: PlanShape) -> Vec<Vec<TaskKey>> {`

The dependencies each shape's registry must hold, as a literal beside
`PlanShape::deps` rather than derived from it: the chain's bet after
aleph and gimel after bet, the fan-out's bet and gimel after aleph, the
join's gimel after aleph and bet.

## `mod tests` › `fn every_plan_shape_is_explored() {`

The packet's plan shapes under the **full** generator: every shape but the
main one — the chain and the join, since the fan-out is the prefix —
explored under `classes` to a smaller ceiling of 3,000 states, truncated
by design and asserted so. What it covers that the family's seeded members
cannot: the full generator's settlements, halts, budget stops, parks and
resumes over a dependency structure the prefix never holds, so every
outcome — `Complete`, `Halted`, `BudgetExceeded`, `Parked` — is reached on
each shape, the fold's error arm is never reached there, and every
explored state classifies alike live and on replay under the shape's own
inputs. What it does not do is close, and since 2026-09-16 it no longer
has to: the closing exploration of each shape is the family's seeded
member, and this test asserts that member exists beside its own
truncation, so the two readings of one shape — closed under the
integration-path restriction, truncated under the full generator — are
stated together rather than left to read as a contradiction. Its
dependency oracle is `expected_dependency_keys`, the literal each shape's
registry is held to here and in
`every_plan_shape_is_a_closing_member_of_the_family`.

## `mod tests` › `fn every_plan_shape_is_a_closing_member_of_the_family() {`

The regression test Gate 5's clause 1 asked for: the family's shape
coverage asserted directly, not its member count. `PlanShape::ALL` names
the bounds line's three shapes; every member's declared `shape` is the
shape its root fold's registry holds (`expected_dependency_keys`) and its
seed replays to its root under that shape's inputs, so the field cannot
name one shape while the census explores another; and for each shape
exactly one seeded member closes, from a seed that engaged at least two
originals, reaching a completed run. A shape dropped from `family()`, or
a member whose census was started from another shape's plan, fails here.

## `mod tests` › `fn merge_prepared_diff(left: &MergePrepared, right: &MergePrepared) -> Vec<&'static str> {`

Which fields of two publication records differ, by name.

## `fn every_publication_negative_differs_from_its_positive_in_…` › `let fast = merge_prepared_of("merge_prepared/fast/match/aleph/g0");`

PR3-ST14-004's other half. A3-ST14-044 changes `proposed_sha` in the
moved-head payload as well as `expected_head`. The class named
`moved-head` stays refused — because the proposal is wrong — so a
fold that stopped comparing heads altogether passes a test that
reads as evidence the head relation is checked.

So each negative is required to be its positive with exactly one
field moved, before anything is asserted about the answer.

## `fn every_publication_negative_differs_from_its_positive_in_…` › `let rendered = format!("{fast:#?}");`

The diff names every field of the record, checked against the
record's own rendering: a field added to `MergePrepared` and
forgotten here would make "exactly one" a claim about a subset.

## `fn every_publication_negative_differs_from_its_positive_in_…` › `let negative = merge_prepared_of(label);`

And only then the answers: the positive accepted somewhere, this
negative refused everywhere.

## `mod tests` › `fn every_explored_state_classifies_and_the_classification_is_the_same_live_and_on_replay() {`

"the explorer … classifies every reachable state with a resume action
by running the recovery classifier over it (Complete and Halted
classify as finalize-then-terminal)", and "the classification computed
during live emission equals the classification recomputed from the
durable prefix alone": the incremental fold each state was reached
with, against a replay of its trace under its member's shape, at every
state of every member of the family, the three kinds counted over the
union.

## `mod tests` › `fn every_fault_rows_durable_prefix_is_a_reachable_state_classified_as_its_resume_action() {`

"every fault row's durable prefix is a reachable census state and its
fold-derived classification matches the row's resume action". Row
membership is read from the fold alone (`rows_reached`) and the
classification checked item by item (`matches_row`), so a classifier that
drops an item cannot also drop the assertion about it, over every state of
every member of the family. The prefix reaches nineteen of the twenty-one
rows on its own — the repair rows
through the rejections the generator offers, the retained and retry rows
through its retained settlements and resumed attempts, where the
two-original skeleton reached fifteen and seeded the other four — and the
two rows outside the fold (a container, an append) have no fold state to
classify and say so in the summary. The seeded tests that follow keep the
repair and retained prefixes as constructed witnesses beside the census.

## `mod tests` › `fn a_rejection_and_its_repairs_dispatch_are_reachable_prefixes_classified_as_tabled() {`

The repair rows: a conflict rejection registers a repair of aleph
inside a new lineage (T-REJECT), and the repair's dispatch inherits the
lineage and names its source candidate (T-REPAIR-DISPATCH). Both
prefixes are explored as census states from that seed and classify as
tabled: nothing to settle for the rejection, an open repair generation
to recreate at its base for the dispatch.

## `pub(crate) mod tests` › `use crate::engine::topology::reachability::{`

-----------------------------------------------------------------------
PR10: the resume classifier over every explored state, the fault rows,
the runner identity in both directions, and the summary (ST-14).
-----------------------------------------------------------------------

## `fn a_rejection_and_its_repairs_dispatch_are_reachable_prefi…` › `let seeded = Census::explore(`

Both prefixes are census states when explored from the seed.

## `fn a_rejection_and_its_repairs_dispatch_are_reachable_prefi…` › `assert!(seeded.truncated() && seeded.states().len() < 500);`

One step deep by construction, so the trace ceiling stops legal
continuations and the census says so; the state ceiling is not hit.

## `mod tests` › `fn a_retained_generation_and_its_retry_are_reachable_prefixes_classified_as_tabled() {`

The retained rows: a retained settlement leaves the generation idle
with its session (T-RETAINED: a fresh process closes it), and the
same-session retry the retaining incarnation starts is in flight at
attempt two (T-RETRY: a fresh process settles it interrupted). Both
prefixes are explored as census states from that seed.

## `fn a_retained_generation_and_its_retry_are_reachable_prefix…` › `assert!(seeded.truncated() && seeded.states().len() < 500);`

One step deep by construction, so the trace ceiling stops legal
continuations and the census says so; the state ceiling is not hit.

## `mod tests` › `fn run_resumed_is_accepted_with_an_identical_runner_and_refused_with_any_different_field() {`

"every run_resumed with an identical runner identity is accepted and
every run_resumed with any different field (kind, policy, reference,
id, digest, volumes) is refused" — offered at every explored state of
every member of the family. A Complete or Halted state refuses the
identical one too, because the
run is over; every other state accepts it, and the state it reaches
has the next epoch, no budget stop, no deferral and no end.

## `mod tests` › `fn the_census_summary_names_every_fault_row_and_serializes() {`

The summary the G5 gate dumps, for the prefix as before — every fault
row, the two outside the fold marked, every action and outcome counted,
the bounds it ran under — and, since round 6, the family artifact around
it: one entry per member with its name, its plan shape, whether its
generator is restricted, whether it closed, the dimensions it reaches at
their bound, its seed's length and its own summary (ceiling, states,
offers, truncation), the union's reach in every dimension, and whether the
union reaches every bound; since 2026-09-16 the artifact carries one
seeded member per plan shape, each closed, and the test holds it to that.
Written to `UPSTROKE_CENSUS_SUMMARY` when that names a file.

## `mod tests` › `fn names_a_repair(label: &str) -> bool {`

Whether a class label is about a repair: the registry's fourth, fifth and
sixth entries, which `label` names `r3`, `r4` and `r5`.

## `mod tests` › `fn every_seeded_census_publishes_a_repair_and_releases_its_lineage_lease() {`

The regression test of `G5-CLAUSE1-CENSUS-NO-REPAIR-IS-EVER-PUBLISHED`:
in every seeded census some repair's fast publication is accepted; some
repair's merge is accepted, and at each such merge the source state held
the lineage lease of the repair's root, the landed state holds it no
longer, and the root is merged; the self-satisfies negative is offered,
refused everywhere, and somewhere refused with the closure the fold
derives; and the prefix merges a repair too. On the generator that named
the repair alone it fails at its first assertion — the chain's accepted
publications were bet's and gimel's and no repair's.

## `mod tests` › `fn no_seeded_census_has_a_dead_end_below_the_sequence_bound() {`

An unfinished dead end is a state with no `run_finished`, below the trace
ceiling, at which no offer is accepted. In a seeded census the only
legitimate ones are where the sequence bound withholds integration: the
next sequence at the bound and no transaction open, so `classes` offers
no publication, merge or rejection, and a candidate stays queued. The
test holds every unfinished dead end of every seeded member to all three,
and every seeded member to at least one. The next sequence alone would
not do: a fast publication advances it as it opens its transaction, and
while that transaction is open `classes` still offers its merge, so a
dead end at the bound holding one is a merge the generator could not
build, not the bound. On the generator that named the repair alone the
fan-out's state 18 and the join's 26 and 42 were dead ends below the
bound, their only way forward the repair publication the generator could
not build. With a merge that settles a repair's root and the repair
rather than the open transaction's `satisfies`, the join's state 53 is a
dead end at the bound holding the transaction of r4's publication at
sequence 3, and only the transaction assertion catches it (#302's second
review, M12).

## `mod tests` › `fn census_mount(target: &str, read_only: bool, object: u64) -> RecordedMount {`

A recorded mount for the census fixture's container runner, its source
`/srv/census<target>`. The fold never opens a path, so these need not
exist.

## `mod tests` › `fn a_run_resumed_whose_mounts_moved_is_refused_by_the_existing_runner_equality() {`

Root's recorded-mounts disposition: "use the existing fold's RunnerPolicy
difference/equality enforcement" and prove it. A run that recorded two
mounts admits a `run_resumed` that re-established them, and refuses, as
`RunnerMoved` naming the configured mount set, each of five moves: the
mounts dropped, a source rebound (another object), a mount made writable,
a target moved, one mount more. A run recorded without mounts refuses a
resume that brings some. No fold code changed: `check_run_resumed` was
already `started.runner.difference(&resumed.runner)`.

## `mod tests` › `fn the_report_projects_the_recorded_mounts_and_an_unmounted_record_projects_as_before() {`

`report.json.runner` is derived from the record, never from today's
config. For the mounted record it carries the recorded mounts, the digest
covers them, the rendering names their count and each mount, and a stored
report that lost them under the same digest is not fresh. For the
unmounted record the runner projects exactly the four historical keys and
the rendering has no mount line, so a historical report keeps its bytes.
Both read back fresh. A record with a Windows identity renders its drive
path, its volume serial and its full file id.

## `mod tests` › `fn every_seeded_census_accepts_one_amendment_and_refuses_its_repeat() {`

Every seeded member, over its own transitions. Each accepted
`plan_amended/edit-body/` offer leads from a state whose trace holds no
`BODY_AMENDMENT` to one whose trace holds it, and some offer is accepted.
At every state an accepted edit landed on, the edit is offered again and
refused: by the generator's own offer, as `AlreadyApplied` for
`BODY_AMENDMENT`, and with the fold's own refusal text in the census's
record.

## `mod tests` › `fn an_amended_run_explores_under_the_full_generator() {`

The amended run the prefix never reaches, since its own amendments are
refusals: the fan-out started, then one edit of aleph's title, body and
acceptance, explored from that seed under `classes` to a ceiling of 3,000
states. Aleph's path hints are restated rather than edited, because its
region derives from them and every dispatch the generator offers names
the region the fixture's hints derive (`region`). The seed's trace is the
start and the edit and nothing else, the census explores past it, every
explored state replays from its trace to the state the exploration
reached, and every state still holds aleph's edited text.
