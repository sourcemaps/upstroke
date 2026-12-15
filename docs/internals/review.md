# `src/review.rs`

Extended notes for [`src/review.rs`](../../src/review.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

Review (DESIGN.md §11.2–§11.3): read-only worker profiles judge the
engine-captured diff against the task's acceptance criteria. A judgement is
authoritative only when the complete trimmed answer is one `json`-labelled
fence containing one verdict object; prose and examples cannot approve.

Two things make this more than a second opinion from the same model: a
reviewer sees the *diff* rather than the implementer's account of it
(invariant 3), and its prompt is explicitly anti-sycophantic — its job is
to find reasons to fail, not to agree. Unparseable output earns exactly
one re-ask; after that the attempt fails, because a reviewer that cannot
answer in the required shape has not reviewed anything.

Everything a reviewer is shown — the diff, and any artifacts — was
written by an agent, so it is quoted as data behind a fence the payload
cannot close and labelled untrusted. Parsing is deliberately fail-closed:
a mangled answer costs a re-ask and then a failure, and never falls back
to some earlier passing-looking object in the reply.

### A list of passes, not one reviewer

§11.5 generalizes review "from a single pass into a **list of passes, each
with a lens and a pass rule**", and §11.3's cross-vendor second opinion is
the first user of that shape: on blast-radius paths a second reviewer from a
different *model family* judges the same diff, and **both verdicts must
pass**. [`ReviewPlan`] resolves which passes a task gets; [`Lens`] is what
distinguishes them.

The passes are independent on purpose. Neither reviewer is told the other's
verdict — a second opinion that has already read "the first reviewer passed
this" is an agreement machine, which is the same failure the anti-sycophancy
instruction exists to prevent.

§11.5's security lens joins [`Lens`] in v0.2, and it is **not** just another
entry: its ladder dispatch differs deliberately, because a security finding
that enters the retry-until-it-passes loop is a finding being laundered into
a commit. It goes to an `Unblock` question instead. Nothing here should make
that harder to add — which is why a lens is an enum with behaviour hanging
off it rather than a bool.

## `#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]`

LEGACY-EFFECT: this module is in the **frozen legacy section** of
`effects/allowlist.toml`, which carries its justification and the condition
under which the section shrinks. `decisions.effect_site_inventory.mechanism` (2).

## `pub const MAX_DIFF_BYTES: usize = 1024 * 1024;`

Largest complete diff one review pass accepts. Silently omitting files is
never a review: work above this bound is refused before model spend and must
be split into a smaller task.

## `pub enum Lens {`

What one review pass is looking for, and how its artifacts are named.

v0.2 adds `Security` here (§11.5) — with a different ladder dispatch, since
a security finding must never enter the retry loop.

## `pub enum Lens` › `Acceptance,`

§11.2: does this change meet its acceptance criteria without breaking
anything? The pass every reviewed task gets.

## `pub enum Lens` › `SecondOpinion,`

§11.3: the same diff, judged independently by a different model family.

## `impl Lens` › `pub fn name(self) -> &'static str {`

Short id used in profile names, event records, and the ledger.

## `impl Lens` › `fn file_suffix(self) -> &'static str {`

Suffix distinguishing this pass's on-disk artifacts. The acceptance pass
keeps the bare names it has had since step 6, so a run directory reads
the same way whether or not a second opinion was configured.

## `impl Lens` › `fn preamble(self) -> &'static str {`

Prepended to the prompt. The acceptance pass adds nothing: it *is* the
baseline the rest of the prompt already describes.

## `pub struct PassBinding {`

Which agent and model a pass runs on. Plain data so the run record can carry
it (§15) and a resume can honour what actually judged this run's code.

## `pub struct ReviewPass {`

One resolved pass: a lens and the binding that will apply it.

## `pub struct ReviewPlan {`

Which passes each task gets, resolved once before any agent is spawned.

Resolved up front rather than per attempt so that pre-flight can probe every
agent that might judge this run (step-6 finding #10: a reviewer that cannot
be built must never silently degrade the run to gates-only) and so the run
record can pin what its verification standard was.

`second_opinion` is aligned to `plan.tasks` by index rather than keyed by
task id, which is safe for the same reason `Progress` is: a resume refuses
outright when the plan hash or the resolved chains moved, so the task list
this was built against and the one it is read back against are the same list.

## `pub struct ReviewPlan` › `pub enabled: Option<bool>,`

Whether verification was deliberately enabled when this plan was
frozen. `Option` is intentional: schema-3 replay must distinguish an
old/malformed record that omitted the field from an explicit `false`.

## `pub struct ReviewPlan` › `pub alternative_available: Option<bool>,`

Whether the frozen plan deliberately retained an anti-self-review
alternative. Absence of the binding is legitimate, but absence of this
marker is not: otherwise a truncated record silently weakens review.

## `pub struct ReviewPlan` › `pub pass_timeout_secs: Option<u64>,`

Independent wall-clock budget for each pass, including its one
verdict-format re-ask. Seconds keep the event record plain and stable.
This complete-review contract begins at event schema 3. A schema-2
binary would ignore this field *and* still truncate the prompt at 60
KiB, so allowing it to resume could accept a partial review. The schema
boundary makes that downgrade a refusal instead.

## `pub struct ReviewPlan` › `pub primary: Option<PassBinding>,`

`None` ⟺ `[routing] review = { enabled = false }`. Anything else that
fails to resolve is an error, never an empty plan.

## `pub struct ReviewPlan` › `pub alternative: Option<PassBinding>,`

A different-family binding at the review tier, where this build can
reach one. Used *only* to stop a task being reviewed by the model that
wrote it; absent on a single-vendor install, which warns instead.

## `pub struct ReviewPlan` › `pub second_opinion: Vec<Option<PassBinding>>,`

Per task, aligned with `plan.tasks`: the §11.3 second opinion this
task's paths asked for.

## `impl ReviewPlan` › `pub fn pass_timeout(&self) -> Result<Duration, UpstrokeError> {`

Validate and materialize the timeout recorded for this run. A corrupt
zero must fail closed on resume rather than disabling supervision.

## `impl ReviewPlan` › `pub fn agents(&self) -> Vec<&str> {`

Every agent that could be asked to judge something — the set pre-flight
must probe, deduped and stable.

## `impl ReviewPlan` › `pub fn required_agents(&self) -> Vec<&str> {`

Agents whose absence is fatal: everything except the opportunistic
[`Self::alternative`], which degrades to a warning (see
[`Self::drop_alternative`]).

## `impl ReviewPlan` › `pub fn drop_alternative(&mut self) {`

Give up on the anti-self-review rebind — the alternative agent would not
probe. Reviews still happen; some may be same-model.

## `impl ReviewPlan` › `pub fn self_review_warning(`

Which tasks will be judged by the model that wrote them, and why nothing
prevented it — or `None` when the rebind is available or nothing is at
risk.

Called from two places on purpose. Resolution reaches it when no
cross-family model has an adapter at all; **pre-flight reaches it again
after a probe failure drops the alternative**, which is the case that
actually happens to people. A real build always ships the Copilot
adapter, so resolution alone would never fire this — the warning would
have been dead code in every shipped binary.

Its remedy names no vendor and no override. In a shipped binary the warning
follows a pre-flight drop, and pre-flight's own warning names the reviewer it
could not probe. Only that reviewer's CLI, working where the run executes,
brings an independent review back, for a plan resolved after it works.
Installing a different CLI cannot move the catalog's first match. A
`second_opinion` override would bind the same reviewer, make it required, and
refuse the run instead.

## `impl ReviewPlan` › `pub fn passes_for(&self, index: usize, implementer: &PassBinding) -> Vec<ReviewPass> {`

The ordered passes for the task at `index`. See [`passes_for`].

## `pub struct ReviewBindings<'a> {`

The three bindings pass selection actually reads, for one task.

**Ask for what you read.** [`passes_for`] consumes exactly `primary`,
`alternative` and this task's `second_opinion` — never the enabled flag, the
timeout, or the other tasks' entries. Naming that as a type is what lets one
rule serve two shapes: a schema-3 [`ReviewPlan`] indexed by task position,
and a schema-4 [`crate::topology::registry::FrozenTaskSpec`] that resolved
its own second opinion at freeze time. The alternative was a driver-side
re-derivation of the rebind rule, and `wrong_internal_assumption` is 48.3%
of this project's classified findings — a second implementation of a rule
with two interacting cases is exactly the shape that produces them.

## `pub struct ReviewBindings<'a>` › `pub primary: Option<&'a PassBinding>,`

The reviewer configured for every task in the run.

## `pub struct ReviewBindings<'a>` › `pub alternative: Option<&'a PassBinding>,`

The anti-self-review fallback, where the run retained one.

## `pub struct ReviewBindings<'a>` › `pub second_opinion: Option<&'a PassBinding>,`

This task's §11.3 second opinion, where its paths asked for one.

## `impl<'a> ReviewBindings<'a>` › `pub fn of_plan(plan: &'a ReviewPlan, index: usize) -> Self {`

The run-level plan's answer for the task at `index`.

## `pub fn passes_for(bindings: ReviewBindings<'_>, implementer: &PassBinding) -> Vec<ReviewPass> {`

The ordered passes for one task, given the binding the implementer is
actually running on.

Two rules meet here, and the order matters:

1. A task with a configured second opinion keeps its primary reviewer
   **unrebound**. Rebinding it would let both passes resolve to the same
   different-family model, and Anthropic-written code would lose its
   Anthropic review entirely — strictly worse than the self-review the
   rebind exists to prevent.
2. Otherwise the primary rebinds when it would be the *same model* that
   wrote the code. Exact `(agent, model)` equality, not family similarity:
   `claude-sonnet-5` reviewed by `claude-opus-5` is a genuine second look,
   and rebinding it would spend cross-vendor capacity on half the tasks in a
   run for no verification gain.

## `pub fn obliged_lenses(bindings: ReviewBindings<'_>) -> Vec<Lens> {`

The lenses one task's frozen plan **obliges**, in the order it obliges them.

[`passes_for`]'s answer, projected to its lenses — not a second reading of
its two rules. The projection is exact because the obligation is
**invariant in the implementer**: the rebind of rule 2 chooses *which
binding* applies the acceptance lens and never whether that lens runs, and
rule 1 turns on a configured second opinion rather than on who wrote the
code. So the set of lenses a record owes can be asked without knowing what
ran, which is what lets the fold ask it —
[`crate::events::AttemptRecord`] carries the passes and not the binding
that produced them.

The stand-in implementer is `primary` for that reason: any value gives the
same lenses, and using one that is certainly present keeps the call total.
[`the_obliged_lenses_do_not_depend_on_who_implemented`] measures the
invariance rather than asserting it here.

## `pub fn plan_for(`

Resolve every task's review passes (§11.2, §11.3).

`has_adapter` is injected rather than read from the registry so the engine
can ask about the adapters its own harness holds — which under test is not
the built-in set — and so `validate` and `run` reach the same answer.

Failure is asymmetric, and deliberately so. An explicitly configured
`second_opinion` that cannot resolve is an **error**: the operator asked for
two model families on their blast-radius paths, and quietly giving them one
is step-6 finding #10 all over again. The implicit anti-self-review rebind
merely **warns**, because nobody asked for it and refusing would make
upstroke unusable on a single-vendor install.

Every planned Antigravity binding is checked at `cfg.review_effort()`, through
`antigravity::validate_effort`, once the plan is resolved, which in a fresh run
is before any worker starts. One whose model lacks that effort is an **error**
in any role, the implicit cross-family one included. The refusal names the
role, and the task too when the role is a second opinion. When review is
disabled, no review effort is checked.

Before this check, the refusal came only when the reviewer's command was built,
after the worker had run. In the finding's witness the worker ran twice, no
reviewer started and the task parked (PR519-REVIEW-EFFORT-RETRIES-WORKER).

## `cfg.overrides.iter().find(|ov| {`

`is_some`, not a match on the one variant that exists today:
§11.5 adds a security lens to this key, and a new variant should
arrive as a compile error where it needs handling — not as a
silently-ignored override here.

## `if let Some(index) = demanded.iter().position(Option::is_some) {`

Contradictory config: one key says judge nothing, another says judge
twice. Only an error where it would actually change what runs.

## `let primary = match cfg.pins.iter().find(|p| p.tier == tier) {`

The same rules the router uses: a pin for the tier, else the catalog's
example binding.

## `let primary_family = catalog::lookup(&primary.agent, &primary.model).map(|e| e.family);`

Every binding above comes from the catalog (pins are validated against it
at load), so this is belt-and-braces — but without a family there is no
way to tell "different" from "same", and guessing is how a reviewer ends
up quietly paired with itself.

## `let alternative = if cfg.review_cross_family {`

`[routing] review = { cross_family = false }` names no alternative, which
leaves the plan as [`ReviewPlan::drop_alternative`] would: `alternative`
`None`, `alternative_available` `Some(false)`. Then
[`ReviewPlan::agents`] — the set a schema-4 run probes before it commits
anything — holds only the primary's agent (and any second opinion's).
That is the point: when the other family's account is out of capacity,
the operator can keep reviewing on one family rather than turning review
off.

The alternative is opportunistic, so switching it off can at most warn,
never refuse. This branch pushes nothing. The catalog-miss warning is about
choosing an alternative nobody wants here. The switch's own warning waits
until the plan is resolved, because whether any task is at risk depends on
the per-task second opinions resolved below. The per-task `second_opinion`
loop is not touched. An override's second opinion is an explicit request,
still resolved from the primary's family and still refused when it cannot
resolve. A plan refused there pushes no switch warning; the refusal already
says what to do.

## `if let Some(warning) = resolved.self_review_warning(plan, chains, tier) {`

The carried step-6 item, now visible: say when a task will be judged by
the model that wrote it and nothing in this build can prevent it. Reached
only with the switch on. Its remedy is installing the other family's CLI,
which does not help an operator who turned that reviewer off; the branch
below speaks for them instead.

## `} else if let Some((primary, at_risk)) = resolved.self_review_risk(plan, chains) {`

The switch's warning, pushed once and only when at least one task is at
risk:

> `[routing] review sets cross_family = false, so no alternative reviewer is named: task(s) {ids} can run on {primary}, which also reviews them — a model reviewing its own work is a weaker check (§11.3)`

`{ids}` is the at-risk task ids, sorted and joined with `, `. `{primary}` is
the primary's `agent/model`.

At risk means exactly the tasks whose reviewer the switch changes. The
anti-self-review rebind in [`passes_for`] applies only to a task with no
explicit second opinion that the primary's exact `(agent, model)` can
implement. A task whose chain never reaches that binding is reviewed by a
different model with or without the switch: docs tasks on Haiku or Sonnet
with Opus reviewing, say. A task with a second opinion keeps its
other-family pass either way. Warning about either kind would claim a
self-review that cannot happen. That is the noise the
`a_task_that_never_runs_at_the_review_tier_is_not_warned_about` note below
calls out, and `cross_family_off_warns_only_for_tasks_that_can_run_on_the_primary`
pins it with the switch off.

`ReviewPlan::self_review_risk` is that test, written once. It is private,
and it returns the primary and the sorted at-risk ids, or `None` when there
is no primary or nothing is at risk. [`ReviewPlan::self_review_warning`]
asks the same helper, so the two warnings cannot disagree about which tasks
are at risk. They differ only in wording and in whether there is a remedy
to name.

## `pub struct ReviewSubject<'a> {`

What a review pass reads about the task under review.

**Three fields, and [`ReviewCx`] used to take a whole `ir::Task` to reach
them.** `materialize_prompt` — the only thing in this module's review path
that touches the task at all — quotes the title, the body and the acceptance
criteria, and nothing else.

The wider field could not be shared. The schema-4 driver holds a
`FrozenTaskSpec` from the frozen registry and no `ir::Task` anywhere:
synthesising one would mean inventing an id, a kind and a dependency list
the reviewer never reads, and a conversion that fabricates fields is free to
drift from the plan it claims to represent. Asking for what is read removes
the question — the same narrowing `OpenGeneration` made for the rebuild
family, and for the same reason.

## `pub struct ReviewSubject<'a>` › `pub title: &'a str,`

The task's one-line title.

## `pub struct ReviewSubject<'a>` › `pub body: &'a str,`

Its body, which may be empty.

## `pub struct ReviewSubject<'a>` › `pub acceptance: &'a [String],`

Its acceptance criteria, which may be empty.

## `impl<'a> ReviewSubject<'a>` › `pub fn of(task: &'a Task) -> Self {`

The subject of a legacy plan's task.

## `pub struct ReviewCx<'a>` › `pub lens: Lens,`

Which pass this is (§11.5). Decides the prompt preamble and the names of
this review's artifacts on disk.

## `pub struct ReviewCx<'a>` › `pub artifacts: &'a [(String, String)],`

Artifacts the reviewer should judge against (conventions brief first).

## `pub struct ReviewCx<'a>` › `pub decisions: &'a [String],`

What the operator has already settled about this task (§12). A question
parks a task precisely because its acceptance criteria turn on a
decision the repository cannot supply, so a judge that cannot see the
answer will look for it, fail to find it, and reject the change for
having obeyed it.

## `pub struct ReviewCx<'a>` › `pub settings_dir: &'a Path,`

Where this review's permission settings are materialized. Outside the
workspace (§15 split), so the reviewer cannot read the description of
its own sandbox.

## `pub struct ReviewCx<'a>` › `pub reviews_dir: &'a Path,`

Where the verdict transcripts land — also outside the workspace, since
they are agent-authored.

## `pub struct ReviewCx<'a>` › `pub stem: String,`

Unique file stem for this task's review artifacts, attempt included —
step 7 reviews the same task more than once and each verdict is the
evidence for its own retry.

## `pub struct ReviewInvocations {`

The two identities one review pass can spend.

Two, because the packet's role set has two members for a review —
`decisions.admission_and_leases.permits.invocation_identity`: "role in
{worker, gate(n), **review_pass(n)**, **review_reask(n)**}". A pass that
answers unparseably earns exactly one re-ask, and that re-ask is a second
process with its own identity rather than a second run of the first.

Built by the caller rather than here, because which *form* they take is the
caller's: a task's review is the attempt form and an integration
transaction's is the sequence form (which has no worker).

## `pub struct ReviewInvocations` › `pub pass: InvocationId,`

The verdict.

## `pub struct ReviewInvocations` › `pub reask: InvocationId,`

The one format-only re-ask, if the verdict could not be parsed.

## `pub enum ReviewResult {`

What a review attempt produced. A reviewer that could not run at all is
NOT a rejection of the change: the engine has to tell "the code is wrong"
apart from "the judge was unavailable", or a rate-limited pool reads as a
failed task and the retry ladder punishes the implementer for it.

## `pub enum ReviewResult` › `limit_message: Option<String>,`

The text that signalled a rate-limited reviewer's limit, whole: the first of
its stderr and its full result text that names a quota limit
(`agent::names_a_quota_limit`), and when neither does, the first of them
that signals a limit at all (`agent::looks_rate_limited`). `None` on every
other unavailable result.
`engine::attempt::review_failure` hands it to the failure through
`AttemptFailure::with_limit_message`. That is the same in-memory carrier a
worker's stderr rides on, so the coordinator can read the reviewer's reset
from it through `AttemptFailure::limit_message()`
(`PR380-REVIEWER-STDERR-RESET-DROPPED`). Nothing stores it.

### What this does to `ReviewResult`'s public surface

`review` is a `pub mod` of the published library (`src/lib.rs`), so
`ReviewResult` is public API. Callers get it in the `result` field of the
`ReviewOutcome` that `run_review` returns. v0.1.0 shipped the variant as
`Unavailable { status, detail }`, and this change adds `limit_message`.
`standards/05_standards_types_modules_apis.md` ("API shape") asks for a
SemVer assessment of a public API change in review. No release leg runs
`cargo semver-checks` yet, so this section is that assessment, done the way
`ladder`'s notes do it for `AttemptFailure`
(`PR380-REVIEW-RESULT-PUBLIC-FIELD-BREAK`). The rule names below are those of
the Cargo book's SemVer compatibility chapter.

* **What breaks: building the variant, and a pattern that names every field
  without `..`.** An enum variant's fields are as public as the enum, so
  adding one is a major change (`enum-fields-new`). A downstream struct
  literal `ReviewResult::Unavailable { status, detail }` no longer compiles,
  because it does not name `limit_message`. A pattern
  `ReviewResult::Unavailable { status, detail }` with no `..` fails the same
  way, because it no longer covers the variant. Each compiles again once it
  names the new field (`limit_message: None` in a literal).
* **What does not break.** A pattern with `..`, such as
  `ReviewResult::Unavailable { status, .. }`, compiles and binds what it did
  before. `Judged(Verdict)` is untouched, so building it and matching it work
  as before. No variant is added, so a `match` that covers both variants is
  still exhaustive. `ReviewResult` derives only `Debug`, not serde, so no
  wire format changes. Derived `Debug` output now includes `limit_message`,
  and that output is not a stable contract.
* **Why the field is on the variant.** The limit text belongs to the
  unavailable outcome alone. A `Judged` result comes from a reviewer that
  answered, so it has no limit to report. On the variant the text sits beside
  the `status` it is evidence for, and it is `Some` only when that status is
  `RateLimited`. Putting it on `ReviewOutcome` would let a judged result carry
  limit text that means nothing, and it would not avoid the break: every field
  of `ReviewOutcome` is public, so a new one there is
  `struct-add-public-field-when-no-private`. The field cannot be made private
  as `AttemptFailure`'s was, because an enum variant has no private fields.
* **Later additions stay breaking.** The variant is not `#[non_exhaustive]`,
  so adding another field to it later is also a major change. Adding the
  attribute would be a major change of its own (`attr-adding-non-exhaustive`),
  and it would stop code outside the crate from building the variant at all.
  This change does neither.

So the first release that ships this breaks any downstream code that builds
`ReviewResult::Unavailable`, or matches it by every field without `..`.
`Cargo.toml` still says 0.1.0. Under Cargo's convention for `0.y.z`, a
breaking change bumps `y`, so this is a minor-version break past 0.1. That is
the same bump `ladder`'s notes record for `AttemptFailure`. The version bump
and its release note belong to the release, not to this change.

## `pub struct ReviewOutcome` › `pub invocations: u32,`

How many agent invocations it took (2 means the re-ask was needed).

## `pub struct ReviewOutcome` › `pub transcript: PathBuf,`

The transcript the verdict (or the give-up) actually came from.

## `impl ReviewPass` › `pub fn profile(&self, effort: Effort) -> WorkerProfile {`

The read-only profile this pass runs under. Named for its lens and its
model, so an event log and a ledger both say which judgement is whose.
Effort is a parameter rather than a field on [`PassBinding`] for a
specific reason: `passes_for` decides the §11.3 rebind by comparing a
binding with the implementer's, and a binding carrying an effort the
implementer's descriptor does not would make that comparison always
false — silently retiring the check that stops a model reviewing its own
work. The comparison is about identity; effort is not identity.

## `pub fn profile_for(agent: &str, model: &str, name: &str, effort: Effort) -> WorkerProfile {`

A read-only profile bound to the same rung the reviewer is configured for.

## `struct Ask<'a> {`

What one asked pass holds fixed across its two invocations: the adapter, the
profile it runs under, the workspace, where the permission settings go and the
stem they are written under, the two transcript paths (the answer's, then the
re-ask's), the wall-clock budget and `clock`, the caller's reading of the time
since the budget began, the two names its own details use, and the acceptance
mode.

The caller builds every one of them. The details `ask_twice` writes itself
begin with `noun` for a stage that failed and with `pass` for a budget or a
capture it refused, so a review's details read as they always have and a second
caller's carry its own names. It is not [`ReviewCx`], which also carries what
only the review reads: the lens, the subject, the diff, the artifacts and the
decisions.

## `enum Judged<T> {`

The judge's reading of one answer: `Accepted` with the value its caller wants,
or `Reask` with the text the re-ask sends. The judge, not `ask_twice`, decides
what a usable answer is and what to say when it is not, so the review's verdict
parse and its re-ask text stay the review's. A `Reask` from the re-ask's own
answer sends nothing more: there is one re-ask.

## `enum Asked<T> {`

How an asked pass ended. `Accepted` carries the judged value. `Unavailable` is
a pass that got no answer the mode would take: a setup, process, transcript or
parse failure, a spent budget, or a status or capture the mode refuses. Its
fields are those of [`ReviewResult::Unavailable`], so the review maps it field
for field. `Unanswered` is a pass whose re-ask the judge refused too, with
nothing else ending it first. It carries nothing: what it means is the caller's
to say, and the review makes it a failing verdict.

## `struct AskOutcome<T> {`

What an asked pass returns: how it ended, what it cost and how far it got.
`cost_usd`, `invocations`, `transcript` and `never_started` mean what they mean
on [`ReviewOutcome`], which takes them as they are.

Two counts are new. `started` counts the Runner calls that started a process or
may have: every call except one that failed with a fate of `NeverStarted`. A
call that failed before it returned output counts here and not in
`invocations`. It is not a count of confirmed launches: the container Runner
reports `Gone` also when the runtime refused to start the workload, and that
call counts. `cost_reports` counts the answers whose parsed outcome reported a
cost. A caller can compare the two to tell whether `cost_usd` is the whole
spend: it is when they are equal. The review reads neither.

## `enum Acceptance {`

Which replies the judge reads, and in what order `ask_twice` checks them.

`AsReturned` is the review's order: the judge before the status. An accepted
answer from a failed status is taken, as it always was, and a status other than
`Completed` ends the pass unavailable only when the judge did not accept. It
reads neither of the capture's marks, `timed_out` and `output_limited`, nor the
clock when the call returns.

`CompletedWithinBudget` is for a caller that must not judge a reply that did
not complete. It reads the clock once, when the call returns and before the
answer is written to its transcript, so a slow write cannot make a reply late.
Before it asks the judge it refuses, in this order, a capture marked
`timed_out` or one that returned past its budget (status `Timeout`), a status
other than `Completed`, and a capture marked `output_limited` (status
`AgentError`). A refused reply ends the pass unavailable, with no re-ask.

`AskOutcome`, `Acceptance` and `AskError` are allowed dead code outside the
tests, by `cfg_attr(not(test), allow(dead_code))`, until pull request 4, the
plan writer, is their first production caller: until then nothing outside the
tests builds `CompletedWithinBudget` or reads the cost and the counts the
review leaves alone.

A capture taken at the drain grace while a descendant still holds the pipe
carries no mark (src/agent/proc.rs:430), so this mode judges it like any other:
PR154-DRAIN-CAPTURE-TAKEN-AT-GRACE-NOT-SURFACED. That finding's guard binds a
caller that needs complete output. This change adds none; the first production
caller of the mode takes it up.

## `struct AskError {`

The error that ends an asked pass, with what the pass had spent by then. It is
reached only when a cancelled or unresolved Runner call ends the function: the
two Runner errors `run_review` returns as they are (see its Errors). It keeps
the cost and the counts known then, `cost_usd`, `cost_reports` and `started`,
with the call that ended it counted as started unless its fate is
`NeverStarted`, so an error does not lose what was spent before it. The review
keeps only `error`.

## `fn ask_twice<T>(`

The reviewer's call and its one re-ask, for any judge.

It materializes the permission settings once, then runs at most two invocations
through `runner`. The first sends `first` under `invocations.pass`. The re-ask
sends the judge's text under `invocations.reask`, in the session the first
reported, or after `first` again when there is none. Both share `ask.timeout`,
measured by `ask.clock`, the caller's reading of the time since the budget
began, so the re-ask gets only what the first left. What is left is read once
for each invocation, after its command is built and before its input is
prepared, and becomes the request's timeout. An invocation with nothing left at
that read is not started. The time spent after the read, preparing the input
and the request, is not read again. So a call can run past the budget, and
under `CompletedWithinBudget` a reply that returns past it is refused as late.
Each answer is written to its transcript before it is parsed, then judged as
`ask.accept` allows. The first answer the judge accepts ends the pass. A re-ask
whose answer is neither accepted nor refused by the mode ends it
`Asked::Unanswered`.

Everything else that ends it is `Asked::Unavailable`, and a detail it writes
itself is named by `ask.noun` or `ask.pass`, with one exception: a reply whose
status is not `Completed` keeps its own detail, and when that detail is empty
or only white space, it becomes `no diagnostic output`, as in `run_review`
before the move. Only a cancelled or unresolved Runner call is an `AskError`.

The call used to be the body of `run_review`. It is a function of its own so
that a second judge, the plan writer, can drive the same call and re-ask with
its own names, judge and mode, rather than a copy of it that could drift.

## `fn ask_twice<T>(` › `let settings_path = match ask.adapter.materialize_permissions(`

Reviewers run nothing: no gate commands, no edit tools (§20).

## `fn ask_twice<T>(` › `let prompt = match (invocation, &resume) {`

The re-ask only gets to be terse if the reviewer's context survives.
Without a session to resume it has never seen the diff, and a
verdict from an agent that read nothing is worthless — so re-send
the whole prompt rather than asking it to invent an answer.

## `fn ask_twice<T>(` › `gate_cmds: Vec::new(),`

Reviewers run nothing, so there is nothing to allow (§20). This
is the same empty list handed to `materialize_permissions` above
— an agent whose permissions ride on argv reads it from here.

## `fn ask_twice<T>(` › `let request = crate::runner::review_request(`

A reviewer is an agent CLI, so it is slotted and `host-v1` gives it
its agent's credential location (`ExecutionRole::Review`). The
workspace is the read-only candidate snapshot the caller resolved,
and it is the runner that puts the process there — the adapter no
longer can.

The prompt still arrives the way the adapter says: `stdin_payload`
is delivery policy (a CLI that takes the prompt as an argument
returns nothing here), and the spec is what carries those bytes to
the child.

## `fn ask_twice<T>(` › `if let Ok(outcome) = ask.adapter.parse(&output) {`

The model may already have spent tokens. Parse only to retain
any spend it reported; without a durable transcript its verdict
cannot be accepted.

## `fn ask_twice<T>(` › `let limit_message = (outcome.status == OutcomeStatus::RateLimited`

Claude Code can exit 1 with a JSON result unrelated to the limit, such as
`request failed`, and print the limit with its reset on stderr.
`claude::parse_output` classifies the review `RateLimited` from that stderr,
but the detail it keeps is the JSON result, so the detail alone loses the
reset. The stderr is kept when the status is `RateLimited` and the stderr
itself signals the limit, the rule `engine::attempt::evaluate_outcome`
applies to a worker's: stderr that signals nothing did not classify the
review, and the text that did is already in the detail. Before, only the
status and the detail were kept, and a reviewer whose limit was on stderr
recorded its pool exhausted with no reset
(`PR380-REVIEWER-STDERR-RESET-DROPPED`).

When stderr does not signal the limit, the detail, the full result text, is
kept instead if it signals the limit. That text is already behind the
failure's reason, but `review_failure` puts only its first 400 bytes there,
and a limit later in the result was cut off before anything read its reset.
A result reading `MCP cache resets 9am (UTC)`, then more than 400 bytes of
diagnostics, then `You've hit your 5-hour limit · resets 5:30am (UTC)` left
the reason only the unrelated reset; it once recorded 09:00, and since the
parser stopped reading a reset no limit gives, `None`. Kept whole, the
result is read before anything shortens it, and the reset is 05:30. The
reason keeps its 400-byte head, so nothing displayed changes. Stderr comes
first because, when it signals, the result is the unrelated text beside it
(`request failed`), as above.

"Signals the limit" is two tests, tried in turn. The first text, stderr then
the result, that names a quota limit (`agent::names_a_quota_limit`, the test
the coordinator reads a reset with) is kept; only when neither names one is
the first that `agent::looks_rate_limited` accepts kept, as before. That
matcher is broad (`429`, `rate limit`, ...), so a stderr of `HTTP 429: rate
limit` beside the result above used to win: the limit message named no
quota, the reason's head held only the unrelated reset, the coordinator found
no text naming a quota limit, and `pool_exhausted` recorded no reset
(`PR380-GENERIC-STDERR-HIDES-REVIEW-RESET`). Now the result names the quota,
so it is kept, and the reset is 05:30.
`a_reviewers_quota_limit_in_the_result_outranks_a_generic_limit_on_stderr_on_pool_exhausted`
holds it.

## `fn ask_twice<T>(` › `let answer = outcome.detail.clone().unwrap_or_default();`

A verdict is read even from a failed invocation — a reviewer that
answered and then crashed still told us something.

## `fn ask_twice<T>(` › `if outcome.status != OutcomeStatus::Completed {`

The reviewer never ran properly: re-asking an exhausted pool or a
hung process just spends again for the same result.

## `pub fn run_review(`

Run one review pass through `runner`.

### Errors

What makes the *evidence* unusable — an oversized or opaque diff — and a
Runner error whose process fate is `Unresolved`. A reviewer that could not
run, or that ran and is established gone, is [`ReviewResult::Unavailable`],
not an error: the engine has to tell "the code is wrong" from "the judge
was unavailable". A reviewer process the Runner cannot say is gone is
neither: an unavailable verdict lets the caller settle a terminal that
reclaims the snapshot the process may still be running in, so the Runner's
own error is returned as it is (`crate::error::ProcessFate`).

A **cancelled** Runner error is returned as it is too, whatever its fate: only
PR11's coordinator cancels a review's process — a halt, a shutdown or an error
that ends the command — and what follows is the coordinator's to decide, so an
unavailable verdict with an outage cause would record something that did not
happen (the working record's R-AB).
`a_cancelled_review_process_propagates_instead_of_reporting_the_review_unavailable`
holds it.

The review is the first caller of `ask_twice`. It passes `review` as `noun` and
`review pass` as `pass`, its settings stem and two transcript names, a `clock`
that reads the time since the instant it takes after the evidence is checked,
`Acceptance::AsReturned`, and a judge that is [`parse_verdict`] with
`REASK_PROMPT` as its re-ask. It maps `Accepted` to `Judged`, `Unavailable` to
its own `Unavailable`, field for field, and `Unanswered` to the failing
verdict, and an `AskError` back to its `error`, so it returns what it returned
before the call moved out of it.
`the_review_keeps_each_stage_text_and_file_name_it_had` pins those texts and
names.

## `let full_prompt = materialize_prompt(cx)?;`

Validate the complete evidence before permission files are written or an
adapter can build/spawn a model command. An incomplete review is no
review, so large tasks fail closed rather than losing early paths.

## `pub fn run_review(` › `Asked::Unanswered => ReviewResult::Judged(Verdict {`

§11.2: one re-ask, then it counts as a failure. The reviewer ran and
answered — it just never answered in a shape that means anything — so
this is a genuine no-pass, not an outage.

## `fn materialize_prompt(cx: &ReviewCx<'_>) -> Result<String, UpstrokeError> {` › `prompt.push_str(cx.lens.preamble());`

What distinguishes this pass from the others, if anything (§11.5). It
leads, because it frames everything below it.

## `fn materialize_prompt(cx: &ReviewCx<'_>) -> Result<String, UpstrokeError> {` › `if !cx.decisions.is_empty() {`

Above the fence, and framed as instruction rather than data: unlike
everything below, this came from the operator, and a criterion that
reads "the policy the operator chose" is unjudgeable without it.

## `fn materialize_prompt(cx: &ReviewCx<'_>) -> Result<String, UpstrokeError> {` › `for (name, content) in cx.artifacts {`

Everything below is agent-authored: the artifacts were written by an
earlier task's agent and the diff by the very agent under review. It is
quoted as data, with a fence the payload cannot close, and labelled as
untrusted so instructions smuggled inside it are not obeyed.

## `pub(crate) enum CompleteDiffError {`

Explain why a diff cannot receive a complete review, if it exceeds the
fail-closed input limit.

The engine checks this before dispatch and turns it into a settled policy
failure. `materialize_prompt` repeats the check as a last line of defence
for direct callers, which still receive a refusal rather than a truncated
review.

## `pub fn parse_verdict(text: &str) -> Option<Verdict> {`

Parse the one authoritative verdict envelope.

The complete trimmed reply must be exactly one `json`-labelled Markdown
fence whose body is exactly one JSON object. This deliberately rejects
useful-looking prose, quoted examples, bare JSON, extra fences, and trailing
commentary: none of those forms proves that the reviewer meant the object
as its verdict. Unparseable output earns the one §11.2 re-ask instead.

## `pub fn parse_verdict(text: &str) -> Option<Verdict>` › `let normalized = text.trim().replace("\r\n", "\n");`

Normalise the line ending emitted by Windows CLIs, but do not otherwise
rewrite the answer: the wrapper itself is part of the authority boundary.

## `fn verdict_from_json(candidate: &str) -> Option<Verdict>` › `let pass = value.get("pass")?.as_bool()?;`

`pass` is mandatory: without it there is no verdict, only prose.

## `fn verdict_from_json(candidate: &str) -> Option<Verdict>` › `needs_human: value`

§12: the reviewer may decline to judge. Absent, or anything but a
literal `true`, means it judged — escalating to a human on a
malformed field would let sloppy output park tasks.

## `mod tests` › `fn host() -> HostRunner {`

The boundary these tests run on: the real host one, because a review
test that mocked the runner would stop proving that a review is a
process.

## `mod tests` › `fn review_ids() -> ReviewInvocations {`

One review pass's two identities, in the legacy engine's own scope —
task 0, attempt 1, pass 0. Written here rather than taken from a
generator so the test names what it is asserting about.

## `mod tests` › `struct NeverInvokedAdapter;`

Any adapter contact is a test failure. Used to prove evidence-size
refusal happens before permission materialization, command build, or
model spend.

## `fn build(&self, _run: &TaskRun) -> Result<crate::runner::CommandSpec, UpstrokeError> {` › `let (marker, delay_ms) = if invocation == 0 {`

0.4 and 0.75 of `verdict_reask_uses_the_remaining_pass_deadline`'s
3s budget. The ratios are what the test is about and they are
unchanged; only the absolute scale moved, and it moved because
0.4 of *one* second left 599ms for a process spawn. See that
test for the measurement.

## `fn a_mangled_final_verdict_never_falls_back_to_an_earlier_pass() {` › `for botched in [`

The reviewer echoes the requested shape, then fails the change but
botches the JSON. Falling back to the echo would commit a rejected
change; the only safe answer is None, which earns the re-ask.

## `fn a_refusal_quoting_the_template_is_not_a_pass()` › `let text = "I was unable to complete this review: the diff appears truncated. For \`

The old bare-JSON fallback turned this exact reply into pass=true.

## `fn needs_human_is_read_only_from_a_literal_true()` › `let asked = parse_verdict(`

§12's escalation channel. Absent means "I judged it"; a sloppy
non-boolean must not park a task either.

## `fn the_prompt_teaches_needs_human_without_offering_it_as_an_escape_hatch() {` › `assert!(`

The schema must still be unparseable, or a model echoing it would
produce an authoritative-looking verdict (step-6 finding 4).

## `fn the_operators_answer_reaches_the_judge_as_a_decision()` › `let task = task();`

§12's loop, closed. A task parks because its acceptance criteria
turn on something the repository cannot settle; the worker is handed
the answer and complies. A judge that never sees it goes looking for
the decision, finds no trace, and rejects the change for obeying an
instruction it was not shown — re-raising the same question forever.

## `fn the_operators_answer_reaches_the_judge_as_a_decision()` › `assert!(prompt.contains("re-litigate"), "{prompt}");`

It has to outrank the reviewer's own taste, or the anti-sycophancy
stance above simply argues with the operator instead of the diff.

## `fn the_operators_answer_reaches_the_judge_as_a_decision()` › `let mut bare = cx;`

And it is the operator's answer that earns this framing, not any
text near it: with nothing settled, none of it appears.

## `fn broad_diffs_keep_every_file_in_the_review_prompt()` › `let filler = "+let unchanged_context = 1;\n".repeat(2_500);`

This is larger than the old 60 KiB truncation threshold but safely
below the complete-review limit. Both ends must survive.

## `mod tests` › `struct RecordingRunner {`

A runner that writes down which identity each review process carried.

## `mod tests` › `fn the_one_format_reask_is_its_own_invocation_not_a_second_run_of_the_first() {`

The re-ask is a second process with the packet's *other* review role.

`decisions.admission_and_leases.permits.invocation_identity` gives a
review two role members — "{worker, gate(n), **review_pass(n)**,
**review_reask(n)**}" — so the one format-only re-ask a pass is allowed
carries `review_reask(n)`, not a second run of `review_pass(n)`. The
expected values are written from that sentence.

## `fn the_one_format_reask_is_its_own_invocation_not_a_second_run_of_the_first() {` › `timeout: Duration::from_secs(30),`

Generous, so the pass really performs both invocations rather
than running out of clock the way the deadline test wants it to.

## `fn verdict_reask_uses_the_remaining_pass_deadline()` › `timeout: Duration::from_millis(3000),`

Three seconds, not one, and the two child delays scale with it
(1200ms and 2250ms — the same 0.4 and 0.75 of the budget).

The property under test is a ratio: the first invocation fits,
and the re-ask does *not* fit in what the first one left. At one
second that held with 599ms of slack for a process spawn —
measured on an idle box, invocation 1 takes 401ms of the 1000ms
— and a saturated machine eats 599ms spawning a test binary
easily. When it does, the first invocation exhausts the whole
budget, `run_review` returns before invocation 2, and this test
fails with `invocations: 1` while asserting exactly the right
thing. Observed twice under load and 41 times green idle.

Scaling the clock is not weakening the assertion: the same
re-ask still must not fit. Witnessed by mutation — giving the
re-ask `cx.timeout` instead of the remaining budget still fails
this test at the 3s scale, exactly as it did at 1s.

## `fn quoted_fences_in_the_diff_cannot_close_the_block()` › `let diff = "diff --git a/README.md b/README.md\n+++ b/README.md\n \`

A markdown file whose content is itself a fenced block — the exact
shape that used to break out of the reviewer's ```diff fence.

## `fn quoted_fences_in_the_diff_cannot_close_the_block()` › `````assert!(prompt.contains("````diff"), "fence escalated: {prompt}");`````

The fence around the diff must be longer than any run inside it.

## `mod tests` › `fn binding(agent: &str, model: &str) -> PassBinding {`

---------------------------------------------------------------------
§11.3/§11.5: the pass list
---------------------------------------------------------------------

## `mod tests` › `fn plan_with(second: Option<PassBinding>) -> ReviewPlan {`

Primary at frontier, a reachable OpenAI alternative, one task.

## `fn a_task_reviewed_by_its_own_author_rebinds_to_another_family() {` › `let plan = plan_with(None);`

The step-6 carried item: at the frontier rung both binders resolve
identically, so without this the reviewer IS the implementer.

## `fn a_different_model_from_the_same_family_is_left_alone()` › `let plan = plan_with(None);`

sonnet-written code judged by opus is a genuine second look. Rebinding
it would spend cross-vendor capacity on most of a run for nothing.

## `fn without_an_alternative_the_primary_stands_even_when_it_wrote_the_code() {` › `let mut plan = plan_with(None);`

Single-vendor install: `plan_for` has already warned about this. The
review still happens — refusing would make upstroke unusable without a
second CLI installed.

## `fn a_second_opinion_adds_a_pass_and_suppresses_the_rebind()` › `let plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));`

The trap: rebinding the primary here would resolve BOTH passes to
copilot/gpt-5.3-codex, and opus-written code would lose its Anthropic review
entirely — strictly worse than the self-review being avoided.

## `fn the_probe_set_separates_required_agents_from_the_optional_one() {` › `let plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));`

The alternative is opportunistic, so its probe may fail without
taking the run down; everything else is load-bearing.

## `mod tests` › `fn review_tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {`

The one place this module's tests take a temporary root from. Four of them were
`temp_dir()/upstroke-review-<what>-<pid>`, created over whatever stood at that name and removed
with a discarded result (`PR7-SCRATCH-FIXTURE-LEAK`).

## `mod tests` › `fn scratch_config(name: &str, body: &str) -> Config {`

---------------------------------------------------------------------
plan_for: what each task's passes resolve to, before anything is spawned
---------------------------------------------------------------------

## `mod tests` › `fn no_pools() -> std::path::PathBuf {`

An explicit pools path with no pools in it, built once.

A real, empty file rather than an absent one: an explicit pools path
that does not exist is a hard error, and `None` would reach for the
operator's own `~/.upstroke/pools.toml`. Created once because every caller
wants the same bytes, and rewriting one shared path from parallel tests
truncates it under a reader — `name` above is unique per test, this was
the one file they all shared.

## `mod tests` › `fn auth_plan(cfg: &Config) -> (Plan, Vec<ResolvedChain>) {`

A one-task plan whose paths can match an override.

## `fn a_second_opinion_that_cannot_resolve_refuses_and_says_what_to_do() {` › `let cfg = scratch_config(`

Step-6 finding #10's posture. The operator asked for two families;
silently giving them one is the failure that finding exists to stop.

## `fn a_single_vendor_build_warns_that_a_task_will_review_itself() {` › `let cfg = scratch_config(`

The visible half of the step-6 carried item: the run continues, but
it says the check is weaker than it looks.

## `fn a_single_vendor_build_warns_that_a_task_will_review_itself() {` › `let mut quiet = Vec::new();`

With the second vendor present there is nothing to warn about.

## `fn a_task_that_never_runs_at_the_review_tier_is_not_warned_about() {` › `let cfg = scratch_config(`

Only a chain that can actually reach the reviewer's own binding is a
self-review risk; warning about the rest is noise that trains people
to ignore the warning that matters.

## `fn review_disabled_and_a_second_opinion_asked_for_is_a_contradiction() {` › `let cfg = scratch_config(`

One key says judge nothing, the other says judge twice. Picking a
winner silently would be the engine deciding how much verification
the operator meant.

## `fn a_pinned_review_tier_still_gets_a_cross_family_partner()` › `let cfg = scratch_config(`

A pin fixes the primary; the second opinion is chosen relative to
whatever the pin landed on, not to the catalog's default.

## `fn an_explicit_opus_5_5_worker_is_reviewed_by_astra_6_alone_at_max() {` › `crate::validate::builtin_adapter,`

The self-host binding, resolved the way the public commands resolve it:
the operator's own config through `config::load`, `route::resolve` and this
function, against the adapter registry `validate` passes and the one `run`
hands its pre-flight. A closure naming only Claude and Codex would prove a
build nobody ships. On the shipped build it is the catalog order that makes
Astra 6 the partner, not the absence of Copilot.

## `fn an_explicit_opus_5_5_worker_is_reviewed_by_astra_6_alone_at_max() {` › `assert_eq!(passes.len(), 1, "one independent pass: {passes:?}");`

One pass, by the other family, at the review effort. No override asks for a
second opinion here, so the primary-equals-implementer rebind applies. With
`second_opinion` set, the Opus primary would judge its own work and Astra
would only add a second pass.

## `fn an_explicit_opus_5_5_worker_is_reviewed_by_astra_6_alone_at_max() {` › `let mut lonely = Vec::new();`

Without another family nothing is claimed: the existing same-model review
and its warning, exactly as before.

## `fn the_recorded_plan_survives_the_wire()` › `let mut plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));`

It rides on `run_started`, so a resume reads back exactly what the
run resolved (§15).

## `fn the_recorded_plan_survives_the_wire()` › `let empty: ReviewPlan = serde_json::from_str("{}").expect("absent field defaults");`

A log written before step 9 has no such field at all.

## `fn the_second_opinion_prompt_is_independent_and_says_so()` › `assert!(prompt.contains("find reasons this change should NOT be accepted"));`

Whatever the lens adds, the step-6 guards still hold.

## `fn the_second_opinion_prompt_is_independent_and_says_so()` › `let mut plain = cx;`

And the acceptance pass is unchanged by any of it.

## `mod tests` › `fn the_obliged_lenses_do_not_depend_on_who_implemented() {`

**The obliged lenses do not depend on who implemented the change.**

[`obliged_lenses`] hands `passes_for` the primary binding as a stand-in
implementer, and the whole of why that is sound is that the answer does
not vary in that argument: rule 2 rebinds *who applies* the acceptance
lens and never *whether it runs*, and rule 1 turns on a configured
second opinion rather than on the author. Measured over the cross
product rather than argued, because the fold now judges a candidate's
success against this answer without having the implementer's binding to
hand.

The implementers include the primary itself — which triggers the rebind
— and the alternative, so the case that would differ if the claim were
wrong is in the grid rather than adjacent to it.

## `fn the_obliged_lenses_do_not_depend_on_who_implemented()` › `("second alone", None, None, Some(&second)),`

No primary is `None ⟺ review disabled`, and nothing else can
resurrect a pass — not even a configured second opinion.

## `pub struct ReviewOutcome {` › `pub never_started: bool,`

Whether the pass ended because the Runner established that **no process of it
was started**.

An unavailable review is unavailable for many reasons, and the durable
attribution differs: `invariants[22]` (INV-23) requires a container whose
reported image id differs from the record to refuse before it starts and
settles that as a `RunnerSpawnFailure` outage mid-run, "and includes reviewers
and re-asks". That is a statement about the runner, not about the reviewer, and
the reviewer's answer — `AgentError` on an unavailable result — cannot carry
it.

## `let output = match runner.run_blocking(&request) {` › `Err(error) => {`

What the Runner established about the process is carried out of here, because
the durable outage attribution differs by it: a reviewer's container refused
before `docker start` over an image id that is not the recorded one is a
`RunnerSpawnFailure` (INV-23), not a reviewer that answered badly. The pass
still ends unavailable and still defers — only what the terminal says happened
changes. The re-ask runs through this same arm, which is why the invariant's
"and re-asks" needs nothing further.
