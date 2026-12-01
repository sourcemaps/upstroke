# `src/engine/resume.rs`

Extended notes for [`src/engine/resume.rs`](../../../src/engine/resume.rs).

Sequential preflight refuses the specific Codex roster-upgrade mismatch before
this module appends any review identity or schema upgrade. Schema-2 logs with
and without recorded reviews and schema-3 recorded reviews retain their durable
bytes on that refusal. A compatible CLI retry preserves the independent
reviewer, including through the subsequent replay of a schema-2 upgrade. Other
pre-existing optional-alternative probe failures retain their prior fallback;
schema-4 replay continues through its own required probe set.

## `#![allow(clippy::disallowed_methods)]`

LEGACY-EFFECT: this module is in the **frozen legacy section** of
`effects/allowlist.toml`, which carries its justification and the condition
under which the section shrinks. `decisions.effect_site_inventory.mechanism` (2).

**Adopted on 2026-10-11 with decision O8 (decision B), as an agent decision by `pr11_decide_d` under the owner's delegation of 2026-10-11 (babysit's `0194a1e4…`).** Follow-up D (#331, a draft) amends this module's freeze; the amendment is its row's text in `effects/allowlist.toml`, marked there as adopted, and the record `48f2af7a:reviews/2026-10-02-pr11-follow-up-d-record.md` (§1 to §4, and its Implementation section) is why. Nothing it adds is in force until the pull request merges. In this module it is the kept-pin lookup and its warning, R-D1's guarded discard of the attempt in flight (part G4) and its three warnings, and the moved-branch refusal's `git update-ref`, below.

## `pub fn resume(opts: &ResumeOptions) -> Result<RunReport, UpstrokeError> {`

The v0.1 conductor's public resume entry points -- `resume`, `resume_with` and
`resume_harness` -- and the two seams below them, defined here and re-exported
by [`the facade`](mod.md) under the paths they always had. They moved here from
`src/engine/mod.rs` on 2026-09-20 with the run entry points and for the same
reason, which [`coordinator`](coordinator.md) states: `resume_contained` calls
`resume_harness_inner_on`, denied by path, and the module that holds that call
is this one, whose allow is recorded and whose functions are classified, rather
than the facade, whose allow covered whatever else was written in it
(`PR306-FACADE-INLINE-ESCAPE`). All five are `effectful` rows of
`effects/wrappers.toml` and denied by path in `clippy.toml`.

## `if let Some(root) = super::topology::entry::route_resume(opts)? {`

PR12's dispatch: the run's committed first line decides the engine
(`selection`: "schemas 1-3 always run the legacy engine; schema 4 always runs
TopologyRun"). [`crate::engine::topology::entry::route_resume`] reads it,
read-only and without starting a process, and answers `None` for a legacy
log or one whose header does not parse, so every sequential resume, and
every refusal it raises, runs the lines below exactly as before — with one
containment establishment, as every public entry point has. A resume handed an
amendment (`ResumeOptions`'s `amendment`) is the exception: for either of those
logs `route_resume` refuses it, before any lock, and the lines below do not run
for it. A log it cannot read at all it refuses itself, with the read's own
error, and an id `rundir::resolve_run_id` refuses — a retained schema-4 husk's
among them — it refuses with the resolver's own refusal, which the lines below
would raise unchanged after their prelude: `None` would send such a run down
the lines below, whose include is published under the selected or default root
before they resolve the id or read the log
(PR12-INV5-RESUME-READ-ERROR-LEGACY-PUBLICATION,
PR12-REG8-RESUME-READ-ERROR-LEGACY-PUBLICATION,
PR12-REG9-HUSK-REFUSAL-LEGACY-PUBLICATION; the router's notes). A topology log
is resumed by the topology order: containment, the read-only half
(`prepare_resume`, which may read a recorded container image's environment, a
`docker` child), the proof (`ResumePrepared::verify`: both locks, the command's
first effects, then `owner.json` and `committed.json` against the committed
first line, then the recorded mounts, then the workspace manager held to the
execution root that line records, PR12-INV6-RESUME-COMMON-DIR-REBIND — recovery
step (a)), the run exclusion, the include under the root that proof verified
(never today's default, never a fabricated private half, and never a root the
public locator merely names), then `ResumeVerified::run`. Both publications are
made with both locks held.

The include is the resume's first private write, so it follows the proof
(INV-15, O18: the owner and commit records are verified before any private
write). Until PR12-CI-01 (P1, and the regression lens's
PR12-RESUME-INCLUDE-BEFORE-RECORD-VERIFICATION, the same defect) it was
published before `ResumePrepared::run` took the locks, so a run whose private
half was present but whose owner or commit record was missing, malformed or
another's — or whose public locator had been retargeted to another root of the
same shape — created `<root>/git`, staged a file there and renamed the include
into place before the recovery order refused it.
`ResumePrepared` no longer answers a private root at all: the only root this
body can publish under is `ResumeVerified::private_root`, the one the records
proved.

## `pub fn resume_harness(`

§15: replay, verify the run branch still matches the record, re-probe, and
continue — parked questions intact.

Every refusal below exists because continuing would produce a *wrong*
result rather than merely an awkward one, and each says which of the four
things moved — the run, the plan, the config, or the branch — because that
is what decides what the operator does next.

Note what is *not* a refusal: gates that resolve differently today. Those
are taken from the record and run, so there is nothing to refuse — the
difference is a warning about an edit that does not apply here. A refusal is
for the cases where continuing would be wrong, and continuing under the
gates this run has been using all along is exactly right.

**Every resume writes the include again before its first role.** `resume_harness`
builds the same `ManagedRepository` [`run_harness`](coordinator.md) does, through
`Workspace::recorded_objects_scope`, so an include that went missing or was
altered between the run and its resume is whole again before a resumed worker,
gate or reviewer starts; the runner refuses any role while it is not. On the
schema-4 branch that is after the proof and before the first role, which is the
step-(c) shell probe: the runner is built over the `ManagedRepository` only once
the include has been written.

**Every resume makes the run exclusion.** The sequential resume calls
`Workspace::ensure_run_exclusions` after `ensure_execution_prerequisites`, under
its locks. The schema-4 branch calls it after the proof
(`ResumePrepared::verify`, which holds both locks and has verified the run's
owner and commit records), just before the include (L4, regression review 3,
finding 4). The topology tree cannot call it itself (`clippy.toml` denies it to
every topology module). Until L4 a schema-4 resume never made it. So a run
whose `.upstroke/.gitignore` had gone missing, or one created before the fresh
entry made it (L2), exposed its log, report and locks to an ordinary `git add
-A` after the resume as before it. The call is the exclusion alone: it refuses
nothing, and a resume adds no dirty-tree refusal.

L4 placed it before the proof, so before any lock: a resume the proof then
refused — a conductor holding the worktree lease, a surviving reaper's cleanup
hold, records that do not prove the run — had already created or rewritten
`.upstroke/.gitignore` (PR12-R9-PUBLIC-PUBLICATION-BEFORE-WORKTREE-LOCK,
PR12-REG7-PRELOCK-WRITES, PR12-N4-PRELOCK-PUBLICATION, one defect). Since
repair10 the proof comes first, and the include still follows the exclusion,
so neither publication precedes the locks or the owner and commit proof. The
guard is
`engine::tests::a_schema_4_resume_that_loses_the_worktree_lease_restores_no_exclusion_and_writes_no_include`.

The refusal off the run branch names `git --no-replace-objects -c
core.useReplaceRefs=false status`: both controls, because on Git 2.41 a
configured `core.useReplaceRefs = true` outranks the first alone and that
command then reports the checkout clean.

## `pub(super) fn resume_harness_on(`

The same resume, on an explicit [`Runner`]. See
[`run_harness_on`](coordinator.md), including why this is `pub(super)` and no
wider.

### Errors

Whatever the resume refuses or fails on.

## `pub(super) fn resume_contained(`

The same resume, over the containment step it must perform first. See
[`run_contained`](coordinator.md): a resume drives a run, so it is a write
command, and the three public resume entry points reach the coordinator only
through here.

## `pub(super) fn resume_harness_inner_on(`

The same resume, on an explicit boundary. See
[`super::coordinator::run_harness_on`], and
[`super::coordinator::run_harness_inner_on`] for why `_contained` is a
parameter: a resume is a write command too, and the ambient job it needs is
the one no facade used to establish.

## `let mut header_warnings = Vec::new();`

Read-only, and before either lock. §14's refusals must reach the operator
without a worktree lease and without a `run.lock` file behind them, and
the config is one of them — so the three things deciding *how* to read
today's config have to be read first: the schema this run was recorded
at, which chooses between refusing an impossible ceiling and warning
about one; whether the log records its gates, which decides whether
today's `[[gates]]` is compared with them or settles them; and where the
run's config lives.

Only that. The authoritative whole-log read is below, under the locks,
and everything the resume actually acts on comes from there. This read
decides what to refuse before taking anything.

## `let mut run_opts = RunOptions::new(`

The run knows its own plan and config; the CLI may override the config
but never the plan, which is frozen (§5).

## `let limits = config::EngineLimits::for_resume(`

This run's ceilings were fixed when it started. Today's `[engine]` keys
are read for the same reason today's gates are — the file is what is
here — but a value this engine cannot honour is a statement about some
future run, not an instruction to this one, so it warns rather than
stranding a run whose only fault is that someone edited a file it reads.

## `let workspace = Workspace::open(&opts.repo_root)?;`

The first effect of the command.

## `let _lock = RunLock::acquire(&public)?;`

Claimed before anything is acted on, so two resumes cannot race each
other into the same branch. The lock sits beside the ops surface, which
is the only half of the run directory known this early: where the private
half went is recorded in `run_started`, which the authoritative read
below is about to establish.

## `if started.plan_path != header.plan_path || started.config_path != header.config_path {`

`run_started` is the first line of an append-only log, so the read under
the lease must agree with the one before it about where this run's plan
and config live. If it does not, something rewrote history while we were
waiting for the lease, and the pre-lock refusals were answered about
files this run never named.

## `let analysis = validated.confirm_under_lease(`

Adopted only now, and only against the schema the authoritative read
settled on: a resume that raced an appended schema upgrade must not run
on a reading derived from the header it saw first.

## `let recorded_gates = events::recorded_gates(&events).cloned();`

Usually `run_started`'s, but a log too old to carry them there may have
had them established by an earlier resume instead — which is what stops
the re-derivation repeating, and drifting, on every resume after that.

## `let Preflight {`

Re-probes agents and re-reads config, exactly as a fresh run does —
except for the two things that are facts about *this run* rather than
about today's machine: who reviews it and what verifies it. Both come
from the record (see `preflight_with_recorded`), so a resume continues
the run it is resuming rather than starting a differently-judged one on
the same branch.

## `let names_now: Vec<String> = gates.iter().map(|gate| gate.name.clone()).collect();`

A log from before the gate record, resumed for the first time — the
only case with nothing to rebuild from, since this resume writes down
what it settles on and the next one is ordinary.

It still recorded gate *names*, which is not enough to rebuild the
gates but is enough to say something better than "anything may have
changed": if the names have moved, that is proof rather than
suspicion, and if they have not, the only undetectable edit left is a
command behind an unchanged name.

## `}`

Both empty: the run recorded no gates and none resolve today, so
there is nothing a command could have hidden behind. Saying "may have
been verified differently" here would be a false alarm on every
gateless run, and a warning that cries wolf on the harmless case is
one nobody reads on the harmful one.

## `if analysis.plan.source.hash != started.plan_hash {`

The plan is frozen. A different hash means the file moved under the run,
so every task index in the log — which is what `Progress` is keyed by —
may now mean a different task.

## `Some(events::RunOutcome::Parked | events::RunOutcome::BudgetExceeded) | None => {}`

Ended parked, at a budget, or never ended at all — all three are
exactly what resume is for. A budget stop in particular is *designed*
to be resumable: `--budget` re-derives the ceiling (see
`ResumeOptions::budget_usd`), so raising it and continuing is one
command rather than a new run and a lost branch.

## `let defect_questions: BTreeSet<QuestionId> = replayed`

`question_answered`, its design-defect record, and a declined task's
failure predate atomic parking and are three durable appends. Preserve
every crash prefix so a closed question can never strand its task in
AwaitingInput with no legal way to answer it again.

The declined-answer repair reads each affected task's state and progress
with checked access, never by indexing, although every index comes from
`index_of` (`standards/07`, `PR380-RESUME-PANICKING-INDEX`). A task with
no state row counts as not awaiting that answer: it is left out of the
question's affected tasks at replay, and skipped when the decline is
settled. A task whose state row exists but whose progress row does not is
an engine defect. The resume refuses it with `UpstrokeError::Refused`,
naming the answer, the task, its position and how many rows the state
holds. That is the variant [`coordinator`](coordinator.md) uses for a
position its state does not hold (`unscheduled_position`).

## `let paths = match &opts.private_root {`

Resolve the recorded private root before touching the worktree so a
killed engine's durable snapshot registrations are reclaimed first.

## `let recorded_head = last_committed_sha(&replayed.events).unwrap_or(started.base_sha.clone());`

§15's check, before anything is discarded: if HEAD moved, refusing has
to leave the operator's tree exactly as they left it.

Its refusal names the command that moves the branch back without touching the
checkout, `git update-ref refs/heads/<branch> <recorded>` (R-D1's text hardening): the
checkout may hold an interrupted attempt's output, and `git reset --hard`, the common way
to do what the refusal says, would empty it (A2h). Part K keeps that output pinned anyway.

## `let mut adopted = None;`

A schema-3 successful settlement durably names the exact commit object
that passed review. Recovery may publish that object from its pin, or
finish recording it when HEAD already advanced. Subject/parent matching
is intentionally insufficient: another commit can share both while
containing arbitrary bytes.

## `for interrupted in replayed.state.interrupted_attempts() {`

A pin with no successful settlement is from a crash between preparing
the object and appending AttemptFinished. It has no authority to move
HEAD and is removed with an expected-old-value CAS before retrying.

## `let mut kept = Vec::new();`

Follow-up D's lookup (adopted with O8 on 2026-10-11 as an agent decision by `pr11_decide_d`
under the owner's delegation of 2026-10-11 (babysit's `0194a1e4…`), and in force only from
#331's merge). For every attempt the replayed
log records — each task's attempts from the first to the last one started, which
`AttemptStarted` sets and the coordinator numbers contiguously — the resume asks
`prepared_pin_target` whether the coordinator kept that attempt's candidate at its
prepared pin followed by `KEPT_PIN_SUFFIX`. Every name the coordinator can write is
among them, because it writes a kept pin only for the attempt it is running, whose
`AttemptStarted` is already in the log. It reads the replayed state and changes no
event.

It looks at every recorded attempt, not only those still in flight: the resume's
own `AttemptInterrupted` clears an attempt's in-flight state, so a resume that
settled the attempt and then failed before its report would otherwise lose the pin
for every later resume (FUD-D1-PINWARN;
`a_kept_pin_is_named_after_a_resume_that_failed`). It costs three Git processes per
recorded attempt per resume.

A resume that refuses earlier — at the reclaim above, while a registration stays
torn — never reaches this lookup and names nothing, and one whose later step fails
returns that error without its warnings, as every legacy warning does (R-D5). The
next resume that reports names every pin again.

## `let discarded = workspace.uncommitted_summary().map_err(|error| {`

Crash residue: a dead agent's half-written edits. §14 rolls a failed
attempt back to the last commit, and an attempt that never reported is
no different — the session that would have explained these edits is
gone, so nothing can verify them.

R-D1's part G4 (adopted with O8 on 2026-10-11 as an agent decision by `pr11_decide_d` under the
owner's delegation of 2026-10-11 (babysit's `0194a1e4…`), and in force only from #331's
merge): when the checkout holds uncommitted paths and
the replayed log records exactly one attempt in flight, the resume removes them only through
`Workspace::discard_into_kept_pin`, with that attempt's kept pin (the prepared pin followed
by `KEPT_PIN_SUFFIX`, message `[upstroke] kept: <task> attempt <n>`) and the run's public
directory with the stem `kept-<task index>-<attempt>`, where the pin's copies are. It writes
the pin when there is none, puts a missing pin back from a copy, checks an existing one,
writes and syncs a fresh copy, and reverts exactly the captured changes; when that refuses,
the resume refuses, naming the cause, the pin and the directory, and discards nothing else.
More than one attempt in flight refuses (the legacy coordinator runs one at a time); none
discards as before. The task's index comes from `replayed.state.index_of`, with no
`.expect()`. It runs after the orphan prepared pin's removal, so N2d's orphan is gone first,
and before the lookup. The discard warning and `RunResumed.discarded` list the paths found
less those G4 left in place.

When the listing itself fails and the log records exactly one attempt in flight, the resume
refuses before discarding anything (F1 of the owner's full review of #331,
`FUD-FULL-FILTERPIN`, repaired under the owner's instruction "we fix F1 and record the rest").
The refusal names the attempt and the listing's error, and says that whatever the attempt left
stays in the checkout, that `git clean` or `git reset --hard` would lose any of it no kept pin
holds, what to fix first, and that the resume then discards none of it before the attempt's kept
pin and a copy of that pin it writes hold it, which is part G4 once the listing passes. The
listing fails when a path carries a clean or smudge filter attribute: `uncommitted_summary`
refuses before `git status` could run the filter's configured code, and N1's pin, refused for the
same reason, left the output in the checkout only. With no attempt in flight, or more than one,
the listing's error returns as before. `in_flight` is read before the listing so that its refusal
can name the attempt.

## `if !kept.is_empty() {`

One warning names every kept pin found — of an attempt a worktree-registry refusal, an error
or an interruption stopped before settlement (parts N and G4 keep those too) — with the commands that take its output
back as the repository records it: `git restore --source=<pin> --staged --worktree
-- .` from the checkout's root while `HEAD` is still the pin's parent, and
`git cherry-pick --no-commit <pin>` on a later `HEAD`, each carrying
`--no-replace-objects -c core.useReplaceRefs=false`, the replacement controls every
legacy Git child carries (FUD-D1-REPLACE). Both restore deletions. The restore
reproduces the pin's index exactly; the working files come back through the
checkout's own end-of-line and filter conversions, so their bytes are worth
comparing (FUD-D4-RESTOREBYTES). A configured merge driver can make the cherry-pick
succeed having applied none of the kept change, so the warning asks for a look at
what it staged before the pin is removed (FUD-D4-CHERRYPICKMERGE). No resume
removes a kept pin; `git update-ref -d <pin>` does, and the next resume's lookup
then finds no ref and stops naming it. A pin whose parent is neither `HEAD` nor one of its
ancestors was captured while another client had moved the branch (part K writes it
whatever `HEAD` is); the restore still takes back exactly the tree it holds, and the
warning says so (A1t).

## `if let Some((task, number, pin_ref, held)) = &guarded {`

The guarded discard's warnings, after the lookup's: when it put a missing pin back, one
names the copy the pin came back from (`KeptDiscard::restored_from`); one names the fresh
copy it wrote, with the `git fetch <copy> <pin>:<pin>` from the checkout's root that puts
the pin back should it ever be removed; and one lists what stayed in the checkout — files no
capture could take, files an ignore rule covered, files written after the capture, new files
the pin never held — which nothing removed and the task's next attempt sees. A resume whose
later step fails returns that error without these warnings, as every legacy warning (R-D5);
`RunResumed.discarded` still records what was discarded.

## `let sleeper = harness.sleeper.unwrap_or(&RealSleeper);`

Where the agent-authored half lives is a fact about the run, not about
today's defaults. A resume under a different HOME — a service account, a
container, the no-home fallback — would otherwise scatter the rest of
this run's transcripts into a second private root while `status` went on
pointing at the first. An explicit override still wins, for a private
root that has genuinely moved.

## `let prior_signals = capacity::observe(&replayed.events).exhausted;`

§13's ground-truth signals, folded from this run's own log before its
state is moved into the scheduler — what the earlier process learned
about the pools, which a resumed run's snapshot must not forget.

## `budgets,`

Re-derived from today's config and flags, deliberately (see
`ResumeOptions::budget_usd`): raising the ceiling and resuming is the
one-command recovery a budget stop is supposed to have.

## `exhausted_pools: prior_signals.clone(),`

Seeded from the log so a resume neither re-announces an outage the
previous process recorded nor swallows a fresh one. The resets come
with the pools, from the same fold: the latest `pool_exhausted`'s reset
for each, or none where only a rate-limited settlement marked it. A
deferral after the resume that names the same reset stays silent, and
one naming a different reset writes the signal it would have written
had the previous process lived.

## `if let Some((task, message)) = adopted {`

The `task_committed` the dead process never got to must be the first
append after its successful settlement. Schema 3 treats that adjacency
as part of the exact prepared-commit binding, so unrelated legacy answer
repairs cannot interpose and poison the log.

## `if effective_schema < events::SCHEMA_VERSION {`

A legacy run cannot have its opening event rewritten without violating
append-only history. This no-op event is the current downgrade boundary:
schema-1 binaries do not know its tag, while schema-2 binaries reject a
transition to schema 3 before applying their old partial-review contract.

## `for record in &run.state.questions {`

A crash between `question_answered` and the payload rewrite leaves a
file that still reads as open. Where the earlier answer left no
published answer file (a terminal answer, for example), `upstroke
answer` would accept a second answer against it — one no engine can
ever ingest, because the question is already closed in the log;
otherwise the published file makes it refuse the second answer as
already answered. The log is what is authoritative;
make the payloads agree with it again.

## `let interrupted = run.state.interrupted_attempts();`

Write the `attempt_finished` the dead process never got to.

Recorded rather than settled in memory, because a settlement only a
reader performs is lost the moment someone else replays the log: the
ledger line vanishes and, worse, the rung's refunded allowance vanishes
with it, so a later resume would think the attempt had been spent.

## `run.emit(EventBody::RunResumed {`

Applying this is what drops every session and wakes deferred work — the
§14 pairing, enforced by the same fold a replay uses rather than by this
function remembering to do it.

## `gates: recorded_gates.is_none().then(|| gates.clone()),`

Only when this resume is the one that had to settle the question.
Where the log already answers it, re-stating the answer would put
the same fact in two places that a later change could pull apart.

## `run.emit_capacity_snapshot(&prior_signals)?;`

§14 takes a capacity snapshot at pre-flight, and §15 makes a resume
re-establish everything a fresh run establishes. A resume that skipped it
would leave the log claiming the pools looked, hours later, exactly as
they did when the run began.

## `fn render_names(names: &[String]) -> String {`

A gate name list, for a message.

## `fn last_committed_sha(events: &[events::Event]) -> Option<String> {`

The sha the run's record ends at — what HEAD must still be.

## `fn unrecorded_commit(`

The task an interrupted run committed without living long enough to record.

The shape is narrow, which is what makes it safe to act on: the log must
*end* at an attempt that passed, for a task that never reached `Done`. No
other event can follow, because the process that would have written one is
the process that died. Returns the task and the message the engine would
have used, so the caller can confirm the commit really is the one it is
about to adopt rather than trusting the log's shape alone.
