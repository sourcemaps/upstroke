# `src/engine/options.rs`

Extended notes for [`src/engine/options.rs`](../../../src/engine/options.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## `#![forbid(`

**Fenced against an allow above it, and behaviour-preserving.** From #306
until 2026-09-20 `src/engine/mod.rs` carried
`#![allow(clippy::disallowed_methods)]` for the two conductor entry points its
facade called, and a lint level inherits down the module tree: this file wrote
no attribute, so it inherited that allow, and the placement scan -- which
records what a file writes -- recorded nothing.
The third review of #306 (`PR306-FACADE-ALLOW-ESCAPES-TO-SIBLINGS`) proved
the consequence in `assembly.rs`, a sibling under the same parent: a `pub(super) fn` calling `std::fs::write`,
referenced from a production body under `engine::topology`, passed clippy and
the whole suite. This attribute restores the level the file had before the
facade's allow existed -- the three governed lints were already errors under
`-D warnings` -- and changes nothing else: no statement here reaches a denied
primitive, so the deny reddens nothing today and only matters against an
inherited allow. It is the form `src/engine/topology.rs` wrote first, needs no
row in `effects/allowlist.toml` (the scan records `allow` and `expect`, never
`deny`), and
`effects::tests::every_child_the_engine_facade_declares_re_denies_or_records_what_it_inherits`
refuses its absence.

**The facade's allow is gone, and the fence stays.** On 2026-09-20 the
facade's entry points moved into `coordinator` and `resume`, the facade stopped
calling anything denied, and its allow was removed with its row
(`PR306-FACADE-INLINE-ESCAPE`); it denies the same three lints itself now. So
nothing above this file allows anything today. The guard holds this attribute
regardless, for every module the facade declares: a module that leans on its
parent's level is exempt the day that level changes, which is exactly what #306
did to this one.

## `pub const DEFAULT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30 * 60);`

§14: per-attempt wall clock, default 30 minutes.

## `pub const DEFAULT_MAX_DEFERS: u32 = 3;`

How many rate limits (or reviewer outages) one task rides out before the
pool counts as down and a human is asked instead.

Step 10 gave the capacity engine reset times — [`crate::capacity`] carries
them on an estimate, and `pool_exhausted` records one whenever a signal
includes it — so the obvious question is why this bound still exists. Two
reasons, both current: neither CLI reports a machine-readable reset time, and
the one read out of prose (`agent::reset_at_from_limit_message`, for Claude
Code's `· resets 5:30am (UTC)` and its dated form) covers one vendor's
wording, so the field is often `None`; and §13 ships the capacity engine
read-only in v0.1, so nothing routes on a reset even when there is one.
Waiting for a reset instead of counting deferrals is capacity-*driven*
behaviour, and it arrives with the rest of it in v0.2. Until then this is
what keeps an exhausted pool from deferring forever.

## `pub struct RunOptions` › `pub repo_root: PathBuf,`

Repo the run executes in (agents run at its root — §14).

## `pub struct RunOptions` › `pub interaction: Option<InteractionMode>,`

CLI override for `[interaction] mode`; `None` takes the config's.

## `pub struct RunOptions` › `pub defer_backoff: Duration,`

First wait after a rate-limited attempt, doubling per consecutive
round of nothing-but-deferred-work.

## `pub struct RunOptions` › `pub private_root: Option<PathBuf>,`

Where the agent-authored half of the run directory goes (§15 split).
`None` takes `~/.upstroke`; tests point it at a scratch directory so they
never touch the real one.

## `pub struct RunOptions` › `pub wait_on_block: Option<Duration>,`

Override `[interaction] wait_on_block_secs` — how long a detached
interactive run waits at a hard block. `None` takes the config's.

## `pub struct RunOptions` › `pub budget_usd: Option<f64>,`

`--budget <usd>`, overriding `[budgets] run_usd` (§17).

## `pub struct RunOptions` › `pub(super) after_candidate_capture: Option<AfterCandidateCapture>,`

Deterministic test seam for changing the mutable index immediately
after the engine has frozen its candidate object identities.

## `pub struct RunOptions` › `pub(super) log_hooks: Option<fn() -> Box<dyn crate::events::log::EventHooks>>,`

The observer the live run's **legacy** append funnel is driven through.

`None` is production and means [`crate::events::log::NoEventHooks`],
which is what `EventLog::append` uses anyway. It is here so a fixture can
make a **live `Run`**'s append fail (`PR5-CONF-010`, `PR5-CONF-011`);
nothing else in the tree can, and both surviving mutations were on the
path that failure takes.

## `impl RunOptions` › `pub fn new(plan_path: PathBuf, repo_root: PathBuf) -> Self {`

Everything but the paths at its documented default.

## `pub struct RunOptions` › `pub(crate) legacy_writer: bool,`

The test configuration's way to the schema-1..3 writer. Since PR12
`upstroke run` creates a schema-4 run ([`RunOptions::writes_topology`]); the
legacy suite still drives the sequential coordinator, so its fixtures set
this (`engine::tests::options`, and the legacy cell of
`runner::container::resolve::tests::legacy_container_selection_refused_before_effects`).
`#[cfg(test)]`, like the two hooks above it: no production caller can name it,
so a released binary has exactly one fresh writer.

## `pub struct RunOptions` › `pub(super) coordinator_environment: Option<fn(&str) -> Option<std::ffi::OsString>>,`

The test configuration's stand-in for the coordinator's environment, as the
fresh run's profile check reads it ([`RunOptions::profile_environment`]).
`None` is production's reader. A fixture sets a function, as `RunPreflight`'s
own tests do with `reading_environment`, so an end-to-end run can find
`CLAUDE_CODE_OAUTH_TOKEN` set, or unset, without anyone changing the process
environment, which every test in the binary shares. `#[cfg(test)]`, like the
hooks above it: no production caller can name it.

## `impl RunOptions` › `pub(super) fn profile_environment(&self) -> fn(&str) -> Option<std::ffi::OsString> {`

The reader `entry`'s `prepare_fresh` hands
`preflight::refuse_unusable_profiles`, before the lease:
`preflight::coordinator_environment`, unless the test configuration set
[`RunOptions`]'s `coordinator_environment`. Only a fresh run reads through it.
A resume's `RunPreflight` holds its own reader, the same function by default,
which its tests replace with `reading_environment`; nothing in `RunOptions`
reaches a resume. The test half is
a `#[cfg(test)]` statement in the body, as in [`RunOptions::writes_topology`],
so the topology module that calls it carries no `#[cfg(test)]` of its own.

## `impl RunOptions` › `pub(super) fn writes_topology(&self) -> bool {`

Whether `run_harness` creates this run with the schema-4 topology. True
exactly when [`crate::topology::schema::fresh_writer_schema`] answers
[`crate::topology::schema::TOPOLOGY_SCHEMA`] for the production selector —
the one activation switch, read rather than restated — unless the test
configuration asked for the legacy writer.

## `pub struct Harness<'a> {`

Injectable collaborators. `None` means "use the real one", chosen from
config where the config has a say.

## `pub struct Harness<'a>` › `pub answers: Option<&'a dyn AnswerSource>,`

`None` derives the channel from `[interaction] mode` (§12).

## `pub struct Harness<'a>` › `pub sleeper: Option<&'a dyn Sleeper>,`

`None` really sleeps.

## `pub struct ResumeOptions {`

What to continue, and what may be overridden while continuing it.

## `pub struct ResumeOptions` › `pub run_id: String,`

Run id, or any unambiguous prefix of one.

## `pub struct ResumeOptions` › `pub config_path: Option<PathBuf>,`

`None` takes the config the run recorded.

## `pub struct ResumeOptions` › `pub budget_usd: Option<f64>,`

`--budget <usd>` (§17), overriding `[budgets] run_usd` for this resume.

Budgets are **re-derived from today's config and flags**, unlike the
three things a resume takes from the run's own record: the plan (frozen,
and refused on a hash mismatch), the resolved chains (refused, because a
recorded rung is an index into one), and the gates and reviewers (taken
and used, because they are what "this code was verified" means). Those
protect a run's *identity*. A budget is not identity — it is an
operator's ceiling on their own spending, and re-reading it is precisely
what makes a budget stop recoverable in one command instead of a dead
run and a new branch.

## `pub struct ResumeOptions` › `pub(crate) amendment: Option<crate::topology::events::PlanAmended>,`

The `plan_amended` record a resume offers its run's fold after its
recovery and before its first step. `None`, which `new` sets, offers
nothing.

Crate-private, so a caller outside the crate hands a resume a record only
through the amend module's `Offer::apply_to`, which
`upstroke resume --amend` calls. The record's id is its caller's: the resume
offers the record as it was handed and never changes it.

For SemVer: a crate-private field ends struct-literal construction of
`ResumeOptions` outside the crate, and a pattern there that names
every field no longer compiles until it ends in `..`; `new` stays its
constructor.

## `pub struct ResumeOptions` › `pub(crate) composed_from: Option<crate::topology::events::RunStarted4>,`

The `run_started` record of the log the amendment was composed from.
`Offer::apply_to` sets it with the record; `None`, which `new` sets,
says nothing of where a record came from. `TopologyRun::offer_amendment`
refuses a record whose `composed_from` is not the `run_started` of the
log the resume holds: `run_id` and `repo_root` are public and can change
after `apply_to`, and a record's edits name tasks by their keys in one
log.

## `pub struct ResumeOptions` › `pub(crate) composed_over: Option<Vec<crate::topology::registry::TaskEntry>>,`

The registry entries the amendment was composed over: the entry of each task
the offer edits, as the offer read it from the log, one per task in the order
the offer first mentions it. `Offer::apply_to` sets it with the record and
`composed_from`; `None`, which `new` sets, says nothing of what a record was
composed over, and the record is offered without this check.
`TopologyRun::offer_amendment` refuses a record, after `composed_from`'s
check and before the append, when the log's entry at one of these keys is not
equal to the entry read: a record's edits name tasks by their keys and
replace a task's text whole, so it is not appended over an entry the offer
did not read. A key the log has not registered is left to the fold.

## `impl std::fmt::Debug for ResumeOptions` › `fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {`

Prints every field as a derived `Debug` would, except `composed_over`,
which it prints as the keys of the entries the offer read. Those entries
hold each edited task's title, body, acceptance and path hints as the run
held them, the text the edit replaces, and options are a value a caller
logs.
