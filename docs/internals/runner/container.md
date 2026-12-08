# `src/runner/container.rs`

Extended notes for [`src/runner/container.rs`](../../../src/runner/container.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

The **Container funnel** — `FunnelGroup::Container.module()` is this file.

`decisions.effect_site_inventory.identity`: "every effectful funnel API
takes its group's site by value, and the funnel itself calls `hook(Before,
site)` -> primitive -> `hook(After, site)`, so hooks exist for every site by
construction". `ContainerSite` in the frozen `topology::effects` inventory
— `src/topology/effects/sites.rs` since that module was split into
per-concern children — has **eight** variants and all eight are taken by
value by an API here.

#### Why this is a file and not `container/mod.rs`

`FunnelGroup::Container.module()` returns the literal
`"src/runner/container.rs"` and
`effects::tests::every_site_the_inventory_declares_has_a_funnel_that_names_it_or_is_recorded_absent`
reads exactly that path. `container/mod.rs` would make the inventory's
`module` column false of this tree — `PR5-CONF-018` is the standing entry
for what that costs. Rust 2018 path style makes this file plus
`src/runner/container/*.rs` the ordinary layout, so both hold at once.

#### What "impossible to bypass" can and cannot mean here

Rust module privacy cannot isolate siblings under a shared ancestor: an item
private to `runner::container` is visible to `runner::container::census` and
to every other module a lane adds beside it, so no token, sealed trait or
private constructor makes a bypass a **compile** error from inside this
subtree. The project's own mechanism for exactly this is
`decisions.effect_site_inventory.mechanism` (1)-(2), and it is a **build**
error rather than a compile one:

* every effectful method of [`runtime::ContainerRuntime`] and of [`GitView`]
  is on `clippy.toml`'s disallowed list — "docker invocation helpers" is the
  packet's own phrase for them — so a module that calls one fails
  `cargo clippy -- -D warnings` unless it is in `effects/allowlist.toml`,
  which is a reviewed artifact at every gate;

  **This sentence was false between PR6 and repair round F1, and the shape
  of its falsehood is worth keeping.** The allow below is an *inner*
  attribute, and a Rust lint level is scoped by the **module tree** rather
  than by the file — so `runner::container::{census, env, exec, fake,
  intent, runtime, tests, view}` all inherited it, and a
  `ContainerRuntime::start` planted in one of them passed the exact clippy
  gate. Measured, twice: by lane A with a planted probe and by the lane-F
  review (`PR6A-CONTAINER-ALLOW-IS-INHERITED-BY-EVERY-LANE-MODULE` /
  `PR6-LANEF-004`). Each of those files now **re-denies** the three governed
  lints, and the three that need one for their *test region* carry an allow
  of their own with an `effects/allowlist.toml` entry to be read against.
  [`tests::every_child_module_of_the_container_funnel_states_its_own_lint_level`]
  refuses a new file here that states neither, which is what stops the hole
  reopening for the next lane rather than for this one;
* [`tests::every_container_effect_in_the_tree_goes_through_the_funnel`] is
  the source census beside it, in the idiom of
  `runner::contract::tests::every_production_process_start_is_classified`: it names
  every file that may issue a container effect and fails when a new one
  appears.

`PR5D-PROCESS-FUNNEL-TAKES-NO-SITE` records what happens when a group has no
funnel that names its sites, and `PR5D-FUNNEL-RETURNS-A-COMMAND` what
happens when one hands a writable handle back. Neither is repeated here: the
site travels with every call, and no API returns a runtime handle, a
`Command`, or a `File`.

#### The orderings

`slice_contract.side_effect_vs_event_ordering` is the whole of this module's
contract: "no events; intent synced before docker create; container created
from the recorded id and verified before start; view mounted before start;
stop/rm, view removal, intent removal after completion". Each clause is an
independently droppable predicate, so [`launch`] and [`release`] perform
them in one place and [`runtime::ContainerTrace`] records the sequence,
which is what the tests assert on.

## `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]`

Allowlist placement: the **funnel section** of `effects/allowlist.toml`, which
carries this module's review clause -- effects only inside site-taking APIs,
no writable handle returned. `decisions.effect_site_inventory.mechanism` (2).

## `pub mod census;`

-- module declarations -------------------------------------------------
APPEND ONLY. Lane A adds `exec`, `view` and `env`; lane C adds `census`;
lane B adds `resolve`.
Keep every `#[cfg(test)]` declaration at the BOTTOM of this file:
`effects::production_region` cuts a source at its FIRST `#[cfg(test)]`, so a
test-only `mod` here would remove every funnel below it from the census that
proves this group has a funnel at all (`PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN`).

## `pub trait ContainerHooks {`

---------------------------------------------------------------------------
Hooks
---------------------------------------------------------------------------

## `pub trait ContainerHooks {`

What the funnel consults at each phase of each site.

The sibling of [`crate::rundir::RunDirHooks`] and
[`crate::workspace_manager::EffectHooks`]. The site travels with the call
because this funnel serves eight sites, which is the shape
`effect_site_inventory.identity` describes in as many words.

## `pub trait ContainerHooks` › `fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection;`

The funnel reached `phase` of `site`. The answer says what to do there.

## `pub trait ContainerHooks` › `fn trace(&self) -> ContainerTrace {`

Where this observer wants the funnel's ordered record kept.

A *handle*, taken before the funnel body runs, because `funnel` holds
`&mut dyn ContainerHooks` across the body — the same reason
`EffectHooks::durability_ledger` is a handle. The default records
nothing, which is what production passes.

## `pub struct NoHooks;`

What production passes: nothing is armed and nothing is recorded.

## `pub struct HarnessHooks {`

Wires this funnel onto PR3's [`HookHarness`], the way
[`crate::rundir::HarnessHooks`], [`crate::workspace_manager::HarnessEffects`],
[`crate::events::log::HarnessEventHooks`] and [`crate::runner::HarnessHooks`]
wire the other four families onto it.

The Container group was the one family without such an adapter. Its only
observer was `fake::RecordingHooks`, which records into a
[`ContainerTrace`] — an ordered log of *runtime operations*, which is a
different thing from the *site coverage* `HookHarness` accumulates.
`check_bijection` reads `HookHarness` alone, so a coverage pass that drove
the container funnel through `RecordingHooks` would produce an evidence
table with eight sites missing and nothing to say they were missing.

## `impl HarnessHooks` › `pub fn new(harness: Arc<Mutex<HookHarness>>) -> Self {`

Observe through `harness`.

## `impl HarnessHooks` › `pub fn harness(&self) -> &Arc<Mutex<HookHarness>> {`

The harness this observer records into.

## `impl HarnessHooks` › `pub fn recording_trace(mut self, trace: ContainerTrace) -> Self {`

Also keep the funnel's ordered record of runtime operations.

The two are complementary and neither replaces the other: the harness
answers "was this site's phase executed", the trace answers "in what
order did the daemon see these calls".

## `fn apply(injection: Injection, site: EffectSiteId, phase: HookPhase) -> Result<(), UpstrokeError> {`

Turn a hook's answer into what the funnel must do at that point.

## `fn funnel<T>(`

One effect, between its two hook phases, with its site recorded in the
trace on both sides.

An `Err` from the `After` phase is returned *after* the primitive ran, which
is the whole point of the error-return mode.

## `fn funnel_reporting_attempt<T>(`

The same funnel, saying on failure whether the primitive was reached. An
`Err` from the `Before` phase is returned *before* the primitive ran, and
for one site that difference is process evidence: a `docker start` that was
never issued left a created container holding no process, while one whose
answer was lost may have started it. `funnel` is this with the flag
dropped, so there is one funnel body and not two.

## `enum Operation {`

---------------------------------------------------------------------------
The site each API takes, and the guard that keeps the parameter honest
---------------------------------------------------------------------------

## `enum Operation {`

What a site names.

Every funnel API below takes `site: ContainerSite` **by value**, which is
what `identity` requires. A free parameter can be passed a wrong value, so
each API checks it against this map: passing `ContainerSite::Start` to
[`write_intent`] refuses, before any effect, rather than writing a record
under a label that lies about what happened.

## `const fn operation_of(site: ContainerSite) -> Operation {`

The site-to-operation map, exhaustive over the frozen eight.

## `fn expect_site(site: ContainerSite, wanted: Operation) -> Result<(), UpstrokeError> {`

Refuse a site that does not name this operation.

## `pub struct GitViewRequest {`

---------------------------------------------------------------------------
The Git view (R19)
---------------------------------------------------------------------------

## `pub struct GitViewRequest {`

What a Git view needs to exist.

DESIGN.md:612: "the container overlays a disposable role-scoped Git view —
exact detached HEAD/index, no engine refs, read-only objects — so
Git-dependent tools work without exposing or mutating the coordinator's
refs."

## `pub struct GitViewRequest` › `pub path: PathBuf,`

Where the view directory is materialised, on the host.

## `pub struct GitViewRequest` › `pub workspace: PathBuf,`

The worktree the role is executing in.

## `pub struct GitViewRequest` › `pub head: Option<String>,`

The commit the view is pinned to, when the projection needs one.

## `pub trait GitView: Send + Sync {`

The R19 disposable Git view.

Its two methods are the primitives of `Container.MountGitView` and
`Container.UnmountGitView` and are on `clippy.toml`'s disallowed list, so
only this module calls them — [`mount_git_view`] and [`unmount_git_view`]
are the funnels, and they are what a caller uses.

**Lane A implements the projection.** [`DisposableDirView`] below is the
directory half — the R19 artifact whose lifecycle the resource row accounts
for ("mounted": "pruned on complete or cancel; orphan views reclaimed during
dead-owner or dead-incarnation container reclaim") — and it is what the
substrate's own tests and the reclaim path need. What it does **not** do is
the detached HEAD/index projection or the read-only object mount; those are
`src/runner/container/view.rs`.

## `pub trait GitView: Send + Sync` › `fn materialize(&self, request: &GitViewRequest) -> Result<PathBuf, UpstrokeError>;`

Bring the view into existence, returning where it is.

### Errors

[`UpstrokeError::Io`] when the view cannot be materialised.

## `pub trait GitView: Send + Sync` › `fn discard(&self, path: &Path) -> Result<(), UpstrokeError>;`

Remove it. **Idempotent**: an orphan view is reclaimed by whichever
process gets there first, and reclaim converges.

### Errors

[`UpstrokeError::Io`] when the view exists and cannot be removed.

## `pub struct DisposableDirView {`

The directory half of the view: create it, remove it.

Not a stub — this is R19's whole physical artifact, and the row's lifecycle
is about the directory. Lane A's projection fills it.

## `impl DisposableDirView` › `pub fn new(trace: ContainerTrace) -> Self {`

A view whose actions are recorded in `trace`.

## `fn discard(&self, path: &Path) -> Result<(), UpstrokeError>` › `racing_removal(path, || fs::remove_dir_all(path))?;`

R19's half of "every step idempotent and tolerant of already-gone so
two concurrent reclaimers converge". The errno is not the question —
see [`RACING_ACCESS_ATTEMPTS`], and the Windows guest measurement that
put it there.

## `pub const RACING_ACCESS_ATTEMPTS: usize = 64;`

How many times a path that another reclaimer may be removing is asked about
before a failure is believed.

**The whole reason this exists is a platform difference, measured on the
Windows guest and invisible on Linux.** "every step idempotent and tolerant
of already-gone so two concurrent reclaimers converge" is usually written as
`if error.kind() == NotFound`, and on Windows the losing reclaimer does not
get `NotFound`: a file or directory another process is deleting is
**delete-pending**, and opening it answers `ERROR_ACCESS_DENIED` — `kind() ==
PermissionDenied` — until the winner's handle closes. An errno test
therefore cannot tell "somebody else is removing it" from "I may not touch
it", and tolerating `PermissionDenied` outright would silently treat a
genuinely protected path as reclaimed.

So the question asked is the **outcome**, not the errno: retry, and believe
the failure only once the path has stopped changing under it.

**How long the loser has to wait is a scheduling quantity, not a filesystem
one**, and that is what the pause schedule below answers. Measured on the
Windows guest (Server 2025 build 26100, NTFS, Rust 1.97.1) against std's own
`remove_dir_all` sequence: the name becomes delete-pending the moment the
winner's `SetFileInformationByHandle(FileDispositionInfoEx, POSIX)` returns,
and it is unlinked only when the winner **closes** that handle. Between those
two calls every `CreateFileW` of the name — the first thing every
`remove_dir_all` attempt does — answers `ERROR_ACCESS_DENIED`, and the window
is exactly as long as the winner takes to reach its close. A winner running
on another processor that is preempted there, or whose vCPU the hypervisor
has taken, holds the name delete-pending for a quantum or more.
`std::thread::yield_now` is `SwitchToThread`: it cedes **this** processor
to a ready thread, which does nothing for a winner that is not runnable
here, so sixty-four yields span about a quarter of a millisecond and the
loser refuses with the winner's handle still open. That is
`PR154-WINDOWS-CENSUS-VIEW-REMOVAL-ACCESS-DENIED`: the failing operation
was the loser's `CreateFileW`, the error was `STATUS_DELETE_PENDING`
rendered as os error 5, and the sixty-four attempts were exhausted in less
time than a scheduler tick.

The ordinary handoff is still microseconds — across 256 native two-remover
pairs, 512 callers, 234 losers saw `ERROR_ACCESS_DENIED`: 209 once and then `NotFound`,
21 twice and then `NotFound`, 4 once and then their own success — so the
first [`RACING_YIELD_ATTEMPTS`] failures keep the yield, and the failures
after them sleep [`RACING_SLEEP`] apiece. A sleep gives up the processor for
a scheduler tick, which is the unit the winner's stall is measured in. The
pause sits strictly **between** attempts: after the last failure there is
nothing left to observe, so nothing sleeps, and a winner that closes after
the final attempt is met by the next census rather than by a stale answer.

Bounded rather than timed, for the reason [`TERMINATION_OBSERVATIONS`] is: a
wait with no bound turns "this path cannot be removed" into "this write
command never returns". A path that is still refusing after every attempt
is reported as the error it last gave, never as absent: the census then
keeps the intent that names the view, and the next write command's census
reclaims both once the name has gone.
`runner::container::tests::windows_a_view_held_delete_pending_past_the_budget_refuses_and_keeps_the_intent`
holds the name delete-pending through the whole budget and asserts exactly
that;
`runner::container::tests::windows_a_view_whose_remover_stalls_delete_pending_converges_once_the_stall_ends`
stalls a winner between the two calls for longer than the yields reach and
asserts the loser converges once the stall ends. On the yield-only loop the
second fails with the CI failure's own text after sixty-four failed attempts
in a few milliseconds, and the first refuses before its budget could have
been spent. Both order the winner's close against an observed attempt through
[`note_racing_attempt`], not against a clock.

## `pub const RACING_YIELD_ATTEMPTS: usize = 16;`

How many failed attempts of [`RACING_ACCESS_ATTEMPTS`] only yield before
the loop starts sleeping.

Sixteen covers every interleaving the two-remover measurement produced —
the longest run of non-`NotFound` answers on an unloaded guest was two, and
under sixteen competing threads pinned to two processors it was nine — so
the ordinary handoff still costs microseconds and nothing sleeps unless the
winner has genuinely stopped making progress.

## `pub const RACING_SLEEP: Duration = Duration::from_millis(10);`

How long each attempt after [`RACING_YIELD_ATTEMPTS`] sleeps.

Ten milliseconds is about one scheduler tick, so the loser reacts within a
tick or two of the winner's close, and the forty-seven that fit between the
sixty-four attempts bound a permanently refusing path's cost at half a second
to three quarters of one before the refusal. That is paid once, on an error path that blocks
admission, and it is what buys tolerance of a winner stalled for a Windows
Server quantum.

## `enum RacingPause {`

What follows a failed attempt: a yield, a sleep of [`RACING_SLEEP`], or
nothing because the attempt was the last. A value rather than two branches so
the schedule can be asked about without being performed, and reported through
[`note_racing_attempt`] as what was decided.

## `fn racing_pause_after(failed: usize) -> RacingPause {`

The schedule, pure: `Done` at and past [`RACING_ACCESS_ATTEMPTS`], `Yield`
through [`RACING_YIELD_ATTEMPTS`], `Sleep` between. Separate from the
performer so
`tests::the_racing_pause_is_sixteen_yields_then_forty_seven_sleeps_and_nothing_after_the_last`
can pin the whole sequence on every platform, including that no pause follows
the last failure — pass 1 found a sleep there, dead time in which a winner's
close went unobserved.

## `fn racing_pause(failed: usize) {`

The pause after the `failed`th failed attempt of [`racing_removal`] and
[`read_racing`]: decide with [`racing_pause_after`], report through
[`note_racing_attempt`], then perform through [`racing_yield`] or
[`racing_sleep`]. Report before perform, so a test's observer runs after the
attempt has returned and before its pause — the point at which a controlled
winner closes.

## `fn racing_yield() {`

`std::thread::yield_now`, behind a name so the `#[cfg(test)]` twin can record
that the performer asked for a yield before it yields. With [`racing_sleep`],
the second half of the seam: the decision says what should follow a failure,
these say what did.

## `fn racing_sleep(duration: Duration) {`

`std::thread::sleep`, behind a name for the same reason as [`racing_yield`].

Not `workspace_manager::remove_tree_once_handles_close`'s schedule, which
waits for a *dying process* to close its handles and sleeps twenty-five
milliseconds forty times over. This is still a handoff between two live
reclaimers; the sleep exists only because the winner's remaining step can
be descheduled, and the budget is an order of magnitude smaller.

## `fn note_racing_attempt(_failed: usize, _pause: RacingPause) {}`

The `#[cfg(not(test))]` half of a seam that exists for one reason: nothing
outside the loop can see an *attempt*, and the native Windows tests have to
order a winner's close against one rather than against a clock (§10: a sleep
may supplement a concurrency test but cannot be its only oracle). The
`#[cfg(test)]` twin forwards to `tests::note_racing_attempt`, which runs an
observer the test installed on the calling thread after the failed attempt
has already returned. The shape is `workspace_manager::note_removal_attempt`'s.

## `pub fn write_intent(`

---------------------------------------------------------------------------
The eight site-taking APIs
---------------------------------------------------------------------------

## `pub fn write_intent(`

`Container.WriteIntent` (R26) — the synced global intent record.

"every container invocation writes a **synced** intent in the global
namespace `<R>/containers/<container-name>.intent`". Written the way every
other durable record in this engine is written: staged, fsynced, renamed,
and the directory fsynced — `run_creation`'s own four steps — each recorded
in the trace beside the primitive that performs it, so a deleted step is a
missing trace entry rather than an invisible loss of durability.

Returns an [`IntentWritten`] — the **capability** the create and start
funnels require, not a handle and not merely a path.

The value is minted by [`IntentWritten::certify`], which reads the published
record back and parses it, so it is evidence about the filesystem rather
than about this function having been called. That read is also the one
observation this slice makes of "intent **synced** before docker create": a
rename that did not land is a refusal here rather than a container the
census cannot account for.

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation,
[`UpstrokeError::Io`] on any filesystem failure, [`UpstrokeError::Git`] when the
record will not serialize.

## `pub(in crate::runner::container) fn create_container(`

`Container.Create` (R26) — create the container **from an image id**.

**Nameable only inside the container module tree** (`FUA-I1-MACRO`), as is `start_container`.
Their one production caller is `exec.rs`'s `ContainerRunner::launch`, the covered one; the free
`launch` that also calls them is test-only (`mod uncovered`), and every other caller is a test of
this tree. A `pub` funnel let any module of the crate start a container no reaper covers, guarded
only by the domination census's reading of source text, which a macro argument evaded. With this
visibility the compiler refuses a naming from anywhere else however it is spelled — an alias, a
re-export, a function value, a macro's expansion — and the census
(`every_container_start_in_production_is_reached_only_through_a_covered_launch`) is the guard
inside the tree. Private (`fn`) would say the same to the compiler, but the effects census
classifies by the visibility a fn declares, and these two are funnels reached from another file.

**Inside the tree too, since implementation review round 2 (`FUA-I2-MACRO-WS`), it takes a
proof.** `delegate ! (plan.start_container, …)` — whitespace before the `!` — hid a call of
this tree's own funnel from the census, which reads text. Each funnel now takes by value the
proof only `exec`'s `Reaping::cover` mints (`exec::CoveredCreate` here, `exec::CoveredStart`
for the start), and passes it on to the runtime, whose `create` and `start` take it too; so a
call with no cover does not compile in any module, however it is spelled, and the census is a
backstop (`exec.md`, `mod cover`). **The create is made from the proof's spec**, the one the
cover validated against the reaper's scope; there is no `spec` parameter left to pass a
different container through.

INV-23: "every container of every epoch is created from the recorded image
id". [`CreateSpec`] carries no reference at all, so creating from one is not
expressible. The returned [`CreatedContainer::reported_image_id`] is the
runtime's own answer; [`launch`] verifies it against the record **before
start**.

It takes an [`IntentWritten`], which is the "intent synced **before** docker
create" clause made structural: the argument cannot be produced without the
record being on disk. The proof must be **this** container's — a proof for
another name is refused before any effect, so a caller cannot write one
intent and create a different container under it.

#### Every named volume is re-inspected here, **before** the create

`PR6-ACCT-001` / `PR6-CORRECTNESS-014`. R20 is `operator_owned` and
`persistent_output` — "**never created** or pruned by a run" — in all five
`at_run_end` outcomes, and `docker create` does not honour that: measured
against `docker` 29.7.2, `--mount type=volume,source=<absent>,target=/creds`
**succeeds and creates an empty named volume**, which the container then
starts from. A run would have created an operator-owned resource, and the
vendor CLI inside it would find no token where its credentials should be and
re-authenticate into a volume nothing provisioned.

Resolution inspects the volumes once, long before this
([`resolve::rebuild_by_inspection`]'s `inspect_volumes`); a volume can be
removed between that inspection and this call, and only a check *here* sees
it. The check is [`ContainerRuntime::volume_present`] — a read-only
inspection, so it is not a site and performs no effect — and it runs before
[`funnel`] is entered at all, so a refusal happens before
`Container.Create`'s `Before` phase rather than between the phases.

**Fail-closed in both directions**: a volume that is absent refuses, and a
runtime that will not answer *whether* it is present refuses too. "The
runtime did not say" is not "the volume is there". A question whose process
could not be established gone refuses with that fate kept
([`expect_mounted_volumes_present`]).

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation, when
`intent` does not name the covered spec's name, when a named volume the spec mounts is
absent or cannot be inspected, or when the runtime refuses.
`UpstrokeError::Runner` with `ProcessFate::Unresolved` when the volume
inspection or the runtime's create reports a process it could not establish
gone (`RuntimeError::Unresolved`): the inspection keeps its contextual refusal
as the source, and the create's answer goes through `refused`.

## `fn expect_mounted_volumes_present(`

Refuse a create whose named volumes are not already there.

See [`create_container`] for why this is here and not only at resolution.

**A question that could not establish its process gone keeps that fate**
(PR12-R8-VOLUME-INSPECTION-FATE and PR12-REG6-VOLUME-INSPECTION-FATE, two
reports of one defect). `volume_present` answers `RuntimeError::Unresolved`
when the bounded `docker volume inspect` behind it ended its supervision
without establishing its process gone, and `DockerCli` holds that fact under
the *volume's* name (`unanswered`, `hold_unresolved`), which no settlement of
the container reads. The typed error is therefore the only thing that carries
it to the launch: the refusal stays the contextual R20 one, as the source of
an `UpstrokeError::Runner` with `ProcessFate::Unresolved`, the conversion
`refused` makes of any other runtime answer. Until repair9 every error here
became a plain `Refused`, so the launch's cancel settled `NeverStarted`, the
cover counted the invocation settled, `InvocationLedger::end` released its
registration and slot pair, and verification could settle a
`RunnerSpawnFailure` outage over a process that may still be running.
`Unreachable` and `Failed` stay the plain refusal: a question its supervisor
never started, or whose process it saw gone, leaves nothing running. The
absent-volume refusal is unchanged, and nothing here creates or prunes a
volume.

## `pub struct StartFailure {`

How a start failed, and whether `docker start` was attempted before it
did. The cover review of `8a5f59e8` injected an error at `Container.Start`'s
`Before` phase, verified `RuntimeOp::Start` absent from the runtime's calls,
and watched the launch record `ContainerReached::Started` all the same, so
with the cancel unable to reach the runtime the fate was `Unresolved` where
`NeverStarted` was the truth and the integration left its transaction open
instead of consuming the outage deferral (`PR8-R4-START-NOT-ATTEMPTED`).
The flag comes from [`funnel_reporting_attempt`], which is the only thing
that knows on which side of the primitive the failure happened.

## `pub(in crate::runner::container) fn start_container(`

`Container.Start` (R26). Its failure says whether the start was attempted
([`StartFailure`]), because the launch's fate turns on exactly that. Nameable only inside the
container module tree, for `create_container`'s reason.

**The container to start is named by the proof and by nothing else.**
`expected_failures_refusals[6]` is "container start without an intent is
impossible by construction"; with a `&ContainerName` parameter that
sentence was true only of the sequences somebody had happened to write, and
a `start_existing(name)` added later compiled. With [`IntentWritten`] there
is no argument to pass that is not evidence.

Since implementation review round 2 it also takes the cover's start proof (`FUA-I2-MACRO-WS`),
which names the container its cover validated; an intent for any other name is refused before
the runtime is asked (`attempted: false`), with the intent clause's own message, and the
runtime starts `covered.name()`.

### Errors

[`StartFailure`] carrying [`UpstrokeError::Refused`] when `site` does not
name this operation or the runtime refuses, with `attempted` false when
`docker start` was never issued.


## `fn expect_intent_for(intent: &IntentWritten, name: &str, verb: &str) -> Result<(), UpstrokeError> {`

Refuse a proof that owns some other container.

The proof carries the name it was certified for, so this is the check that
stops "an intent was written" from standing in for "**this** container's
intent was written". Fail-closed: a mismatch refuses before the effect
rather than proceeding on evidence about something else.

## `pub fn mount_git_view(`

`Container.MountGitView` (**R19**, not R26 — the view is its own row).

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation, or
whatever the projection returns.

## `pub fn stop_container(`

`Container.Stop` (R26) — completion's `docker stop` and reclaim's `docker
kill`, which the frozen inventory accounts to one site.

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation or the
runtime refuses.

## `pub fn remove_container(`

`Container.Remove` (R26) — `docker rm`, idempotent.

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation or the
runtime refuses.

## `pub fn unmount_git_view(`

`Container.UnmountGitView` (R19), idempotent.

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation, or
whatever the projection returns.

## `pub fn remove_intent(`

`Container.RemoveIntent` (R26), idempotent.

### Errors

[`UpstrokeError::Refused`] when `site` does not name this operation,
[`UpstrokeError::Io`] when the record exists and cannot be removed.

## `let staged = staged_path(&path);`

The staged half too: a crash between the stage and the rename leaves
`<name>.intent.tmp`, and a reclaim that removed only the published
name would leave writer-owned residue in a directory the census
enumerates.

## `pub struct LaunchPlan {`

---------------------------------------------------------------------------
The sequences the contract states
---------------------------------------------------------------------------

## `pub struct LaunchPlan {`

Everything one container invocation needs.

## `pub struct LaunchPlan` › `pub private_root: PathBuf,`

`<R>` — the run's **recorded** private root.

## `pub struct LaunchPlan` › `pub invocation: InvocationId,`

Which invocation this container is, as the tuple rather than as the
rendered string the intent carries.

INV-23 gives an image-id mismatch **two** outcomes and the phase is what
chooses between them, so the phase has to be readable at the point the
mismatch is observed: see [`exec::ImageIdMismatch`].

## `pub struct LaunchPlan` › `pub spec: CreateSpec,`

The create arguments. `spec.image_id` is the record's image id, and it
is what the reported id is verified against.

## `pub struct Launched {`

A container that is running, and what it took to get there.

## `pub struct Launched` › `pub reported_image_id: String,`

The id the runtime reported, already verified equal to the record.

## `mod uncovered {`

The free `launch` and the two helpers only it uses (`cancel_created`, `render_residue`), compiled
in tests alone since PR11 follow-up A's implementation review (`FUA-I1-MACRO`). The free `launch`
starts a container with no reaper covering it, and no production path called it: every production
container start is `ContainerRunner::launch`'s, which `contain` calls only after its cover armed
the runner's reaper. While it was `pub` in production, any module could reach it — the review's
`uncovered_delegate!(launch: hooks, …)` in `exec.rs` did, through a macro the domination census
could not read — and nothing but that census stood in the way. Out of the production build, no
spelling of it compiles there at all; the census keeps reading test builds, where it exists.
`#[cfg(test)] pub use uncovered::launch;` keeps the path `crate::runner::container::launch` that
the tests name — the frozen `engine/topology/recover/tests.rs` among them — so none of them
changed. The module sits before `mod fake;`, so the file's first test-only cut is a module, as
`effects::production_region` requires; its `funnel` row in `effects/wrappers.toml` went with it.

## `mod uncovered` › `pub fn launch(`

The ordering `side_effect_vs_event_ordering` states, in one place. Test-only (`mod uncovered`
above): production's launch is `ContainerRunner::launch`, which keeps this order and adds the
cover. It mints its funnels' proofs with the test-only `without_a_reaper`
(`FUA-I2-MACRO-WS`), so its signature, and every test that calls it, the frozen
`recover/tests.rs` among them, is unchanged.

## `pub(crate) use exec::cover::{CoveredCreate, CoveredStart};`

Test-only: the cover's proofs named crate-wide, so the runtime doubles outside this tree
(`engine::topology::{create, prelock, startup}::tests`) can implement `ContainerRuntime`'s
`create` and `start`, and tests can call `without_a_reaper`. A production build has neither
the re-export nor the constructor.

> intent synced before docker create; container created from the recorded id
> and verified before start; view mounted before start

Four sites, and the verification between `Create` and everything after it.
**This is also what makes "container start without an intent is impossible
by construction"** (`expected_failures_refusals[6]`) true of the shape a
caller uses: the only sequence that reaches `Container.Start` begins by
writing the intent.

#### Why `MountGitView` precedes `Create` and not merely `Start`

The clause says "view mounted before start", which two orders satisfy. Only
one of them runs: **the view is a bind-mount *source* of the `docker create`
call**, and a bind source must exist when the container is created.
Measured against `docker` 29.7.2 with `WriteIntent -> Create ->
MountGitView -> Start` —

```text
the container runtime refused `create`: Error response from daemon: invalid
mount config for type "bind": bind source path does not exist: …/views/upstroke-…
```

— so that order cannot produce a working container for any `Implement`,
`Gate` or `Review` invocation at all. `PR6A-LAUNCH-MOUNTS-THE-VIEW-AFTER-CREATE`
is the finding; it was invisible to the fake, whose `create` does not care
whether a source path exists, and to a real-runtime test whose `LaunchPlan`
carried no mounts. `real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently`
now carries the view as a real mount, which is what makes it able to see it.

`WriteIntent -> MountGitView -> Create(+verify) -> Start` holds every clause
the contract states — intent synced before create, created and verified
before start, view mounted before start — and is the only order a container
runtime accepts.

#### The cancel path, at every point it can fail

On a reported image id that differs from the record the invocation is
**refused before start** and everything it created is released — R26's
"released on complete …, **cancel**, or shutdown" and R19's "pruned on
complete or **cancel**" — so both ledgers balance and no census finds
residue of a refusal. The view is now mounted before the create, so the
cancel has an R19 residue to prune as well as an R26 one.

**The cancel is failure-atomic in both directions** (`PR6-LANEF-006`): every
step is attempted even after an earlier one fails, and the error returned is
always the **image-integrity refusal**. Returning a cleanup failure instead
would leave the operator holding "docker stop said no" while the fact that
the runtime executed a substituted image went unsaid, and stopping at the
first failure would leave a container *and* an intent where attempting both
leaves neither — `docker rm --force` removes a running container, so
`Remove` after a failed `Stop` is not a wasted call. What could not be
released is named in the refusal rather than swallowed.

### Errors

[`UpstrokeError::Refused`] when the reported image id differs from the record,
or whatever a step returns.

## `mod uncovered` › `fn cancel_created(`

Release everything a refused launch created, **attempting every step even
after one fails**, and answer what could not be released.

The four sites of [`release`], in the same order, with the `?` taken off.
`PR6-LANEF-006`: with `?` in place a failing `Container.Stop` returned the
stop error and left the container, the view and the intent behind — three
residues and a masked integrity refusal, from one failure.

The answer is a list of descriptions rather than a `Result`, because the
caller must return the refusal it already has: this function's failure is
never the thing to report *instead of* an integrity violation.

It passes [`CauseFate::Settled`]: its one caller is the uncovered launch's
image-id refusal, which started no process.

## `pub enum ContainerToRelease {`

What the caller already knows about the container a cancel or a release is
handed. `Absent`: no `docker create` was attempted, so the stop and the
removal are skipped. `MayBeRunning`: a container may exist and may be
running its process, so the stop and the removal are what establish its
fate. `ObservedExited`: the caller's supervisor observed the container
terminated, so nothing runs in it whatever the stop and the removal then
say — an observed exit is process-fate evidence in its own right, and the
review of `79ddbffb` found it thrown away the moment a later step failed
(`PR8-R3-CONTAINER-EVIDENCE`).

## `pub enum CauseFate {`

What the failed step a cancel follows established about the processes it
started, as [`cancel_reached`] is told it. `Settled`: it started none, or
established every one it started gone — what a refusal leaves, and a runtime
answer other than `RuntimeError::Unresolved`. `Unresolved`: it reported one it
could not establish gone (`UpstrokeError::Runner` with
`ProcessFate::Unresolved`, which `refused` and
[`expect_mounted_volumes_present`] make of `RuntimeError::Unresolved`). An
enum rather than a `bool` because the call site has to say which (standards
§5).

## `pub struct CancelResidue {`

What a cancel or a release could not do, and two facts beside the messages:
whether the runtime established that no process of the container survives,
and whether a process the invocation started is known unresolved.
The messages are for the operator; the fact is for `ContainerRunner::run`
and `cancelled`, which classify the process by it — a container the runtime
never confirmed stopped or removed may still be running its process, and
that is the one thing an outage terminal must not be settled over.

`container_gone` is **process-fate evidence, kept distinct from whether
every cleanup step completed** (the review of `79ddbffb`, whose three
container findings were that one conflation). It is true when no container
was reached, when the caller observed the container exited, when a stop
succeeded, or when a forced removal succeeded (`docker rm --force` kills
before it removes); a failed stop followed by a successful removal is gone,
and so is a failed removal after a stop that established the exit. It is
false only when a container may exist and the runtime confirmed neither.
The view and the intent surviving is no part of it: they are residue for
the census.

**A stop or a removal the daemon answered with another reclaimer's removal
already in progress confirms neither** ([`Settled::RemovalInProgress`]).
The daemon sets that flag in `containerRm` *before* `cleanupContainer`
kills, and resets it if the kill fails, so the loser's answer says only
that somebody else holds the flag. The third repair round read the
normalized `Ok(())` of that answer as a completed removal, and the cover
review of `8a5f59e8` measured the result through the production runner:
fate `Gone`, survivor `Running`, view and intent pruned
(`PR8-R4-REMOVAL-IN-PROGRESS`). The runtime now says which of the two it
established, and only `ProcessGone` counts.

`process_unresolved` is **the typed cleanup fact, kept apart from both**
(PR12-R8-PRESTART-CLEANUP-FATE). It is true when the removal answered
`RuntimeError::Unresolved` — a process the runtime started for the container,
a question or an attached client, could not be established gone — and when the
step the cancel follows did ([`CauseFate::Unresolved`]). `cancelled` reads it
whatever the launch reached: a container that was only created holds no
process of its own, and that says nothing about a cleanup question the runtime
started for it, so `Created` with this fact is `Unresolved`, never
`NeverStarted`. Until repair9 the cancel kept the view and the intent for that
fact and then reported `NeverStarted` anyway, which the cover, the ledger and
verification read as settled. An ordinary cleanup failure — a stop or a
removal that failed without that type, a removal another reclaimer holds, a
view that could not be pruned — never sets it: that is residue for the census,
not evidence about a process.

## `pub fn cancel_reached(`

The one exhaustive cleanup in this tree: stop, remove, unmount, remove the
intent — **attempting every step even after one fails**, and never removing
the R26 record while it is the only thing that can find the R19 residue.
Answers a [`CancelResidue`]. A stop or a removal counts as evidence only
when the runtime answered [`Settled::ProcessGone`]; a
[`Settled::RemovalInProgress`] answer is named in the residue as
establishing nothing, and a failure is named as a failure.

A removal the runtime answers with `RuntimeError::Unresolved`, which `refused`
turns into `UpstrokeError::Runner` with `ProcessFate::Unresolved`, means a
process it started for the container, its attached client, could not be
established gone (root's DELIVERY-OWNERSHIP follow-through). Then nothing
counts as established: `container_gone` is false even for a container the
supervisor observed exited, so the invocation's fate is `Unresolved` and
never `Gone`, and the view and the intent are kept for the next census.

**`cause` is the fate of the step the cancel follows** ([`CauseFate`]). An
`Unresolved` cause is a process this invocation started that the container's
own stop and removal establish nothing about: the credential-volume
inspection's process is held under the volume's name, which no settlement of
the container reads (`DockerCli::hold_unresolved`). So the stop and the
removal still run — a container the step may have created is still removed —
and then the view and the intent are kept for the census exactly as after an
unresolved removal, the residue says why, `process_unresolved` is set, and
`container_gone` stays whatever the stop and the removal established.
Releasing them would authorize the destructive half of the cleanup over a
process nobody established gone; relabelling the fate alone left exactly that
(PR12-REG6-VOLUME-INSPECTION-FATE).

Eight parameters — the funnel's three handles, the container's root and name,
what the launch reached (the container and its view), and the cause — so the
count stands under `#[expect(clippy::too_many_arguments)]` naming them, rather
than behind a request type whose only constructors would be these three
callers.

#### Why the view and the intent outlive an unconfirmed container (`PR8-R3-CONTAINER-RETAIN`)

When the stop and the removal both fail and the caller did not observe
the exit, the container may still be running with the R19 view
bind-mounted: pruning the view then deletes the Git metadata out from
under a live gate, and removing the intent deletes the only record that
names either. The review of `79ddbffb` measured exactly that — survivor
`Running`, error `Unresolved`, `view=false, intent=false` — after the
previous round had learned to retain the outer worktree snapshot, which
protects nothing the container has mounted. So the view and the intent
are retained **together** whenever `container_gone` is false, the residue
says so and names the row it protects, and the next census reclaims the
container, the view and the intent through the intent ([`reclaim`]: kill,
observe terminated, remove, unmount, remove intent). Removing them would
be the fail-open direction.

`ContainerRunner::cancel` and `ContainerRunner::release` delegate here, and
so does [`cancel_created`]. One definition, deliberately: the view-path
derivation was two copies of one `join` until `PR6E-005` measured them
apart, and a cleanup rule split across two files is the same shape.

#### Why `RemoveIntent` is conditional (`PR6-ACCT-005`)

**The intent is the R19 view's only recovery anchor.** The startup census
discovers candidates from `<R>/containers` and from `docker ps` by label
(`census::run_startup_census` steps 1 and 3), and derives a view path only
*after* it has such a candidate — it never enumerates `<R>/views`. So a
cleanup that fails to prune the view and then removes the intent anyway has
deleted the only evidence that names the residue: the container is gone, the
record is gone, and the directory is permanently undiscoverable. R19's
`NoRunFinished` cell is "pruned at the next write-command start **after the
owning container is observed terminated**" and ST-16's closing clause is
"ledgers R19/R26 balance"; neither can hold for a view nothing can find.

The rule is therefore: **the anchor outlives what it anchors.** If the view
removal was attempted and failed, the intent stays, the failure is named in
the residue, and the next census finds an intent-only candidate, derives the
same view path and retries. The retained record is itself reported as
residue, so "the ledgers do not balance" is still said out loud rather than
traded for a tidy directory.

This is the fail-**closed** direction. Removing the record is the fail-open
one, and it reads as the tidier cleanup right up until an operator has to
find the directory by hand.

## `mod uncovered` › `fn render_residue(residue: &[String]) -> String {`

What a cancel could not release, appended to the refusal that caused it.

Empty when the cancel balanced, which is the ordinary case and leaves the
refusal's own wording untouched.

## `pub fn release(`

The completion half: "stop/rm, view removal, intent removal after
completion".

**Exhaustive, like the cancel** (`PR6-ACCT-004`). This chained its four
sites with `?` until repair round R3b, so a `Container.Stop` that failed on
a completed invocation skipped the *still viable* forced remove, the view
prune and the intent removal — three residues from one failure, on the
ordinary completion path rather than on a refusal. `docker rm --force`
removes a running container, so `Remove` after a failed `Stop` is not a
wasted call, and R26 is "released **on complete** (stop/rm, view removed,
intent removed), cancel, or shutdown".

What could not be released is named in the error rather than swallowed, and
[`cancel_reached`]'s anchor rule applies here too: a view that could not be
pruned keeps its intent, because the intent is the only thing a later census
can find it through.

### Errors

[`UpstrokeError::Refused`] naming every step that failed.

## `pub struct ReleaseFailure {`

[`release`]'s error with `container_gone` beside it: the runner's `run`
reads it to say whether the failed release left a process that may still
be running or only a view or an intent for the census.

## `pub fn release_classified(`

[`release`] keeping that fact, and told what the caller observed
([`ContainerToRelease`]) so a container seen to exit is not held to be
running because its stop then failed; `release` is the same call, assuming
`MayBeRunning`, for a caller that has nothing to classify.

It passes [`CauseFate::Settled`]: a release follows a supervision, not a failed
step, and `ContainerRunner::run` reads that supervision's own fate beside the
release's. Every question a started invocation asks — its observations, its
collection, the release's own stop and removal — is about its container, so
`DockerCli` holds any it leaves unresolved under the container's name and the
release's removal reports it (`settle_removed_client`), keeping the view and
the intent by that path. Only the pre-create volume inspection asks about
another name, and it fails a launch, never a release.

## `pub const TERMINATION_OBSERVATIONS: usize = 8;`

How many times reclaim asks whether a container has terminated.

`determinism` forbids sleeps, so this is a bounded number of round trips and
not a timed wait: `docker kill` returns after the signal has been delivered,
and each observation is a fresh inspection. A container still running after
all of them "cannot be observed terminated", which
`crash_reconstruction` says "blocks admission".

## `pub fn reclaim(`

One container reclaimed, in the packet's own order. The evidence that the
process is gone is [`observe_terminated`] between the kill and the
removal; what the kill and the removal answered is what lets a racing
reclaimer continue, and is not read as evidence here.


> reclaim = docker kill -> wait until observed exited/removed -> docker rm
> -> remove Git view -> remove intent, every step idempotent and tolerant of
> already-gone so two concurrent reclaimers converge

The Git view path is the caller's, because a census reads it from the
intent's run directory rather than from a live [`Launched`].

### Errors

[`UpstrokeError::Refused`] when the container cannot be observed terminated
within [`TERMINATION_OBSERVATIONS`] observations, or whatever a step
returns.

## `pub fn observe_terminated(`

"wait until observed exited/removed" — a read-only observation, and so not
a site. Each observation is asked under the runtime's own bound
(`QuestionBound::Runtime`, K2): a reclaim belongs to no invocation, so no
deadline or cancellation of one applies, and a daemon that stops answering
ends each question at that bound rather than holding the census.

### Errors

[`UpstrokeError::Refused`] when the container is still running after
[`TERMINATION_OBSERVATIONS`] observations, or when the runtime refuses.

## `pub enum OrphanWindow {`

---------------------------------------------------------------------------
The orphan window
---------------------------------------------------------------------------

## `pub enum OrphanWindow {`

Who closes the window between a coordinator's death and its containers being
reclaimed.

`decisions.admission_and_leases.permits.os_matrix`, in full:

> Linux and macOS (cfg(unix)): the cleanup reaper survives coordinator
> death, settles the dead coordinator's process groups while holding R28,
> and additionally kills the dead coordinator's labeled containers, closing
> the **orphan window**; Windows: **no reaper**; the ambient
> coordinator-joined Job Object ends every ordinary host descendant incl.
> suspended stubs at any spawn sub-step, private per-invocation jobs scope
> timeouts, and containers are reclaimed at the **next write-command start**
> (orphan window until then; documented; **a portable watchdog is
> deferred**).

A value rather than a comment, so a Windows machine with no container
runtime at all — as the guest, CI's Windows home until 2026-11-20, was —
still asserts something about containers, and so lane C's
census can report the window it is closing rather than infer it.

## `pub enum OrphanWindow` › `ClosedByTheUnixReaper,`

`cfg(unix)`: the cleanup reaper outlives the coordinator and kills its
labeled containers. For a container invocation that reaper is the container
runner's own (`exec::Reaping`, PR11 follow-up A): armed at the runner's first
launch, before that launch's first effect, and kept until every container the
runner started is established gone or the process exits, so a coordinator
killed while its containers run leaves a reaper that kills and removes them
before any census. One limit is inherited: the reaper's `docker` calls wait
for an uncollectable CLI with no deadline after `SIGKILL`
(`PR328-REAPER-DOCKER-WAIT-HAS-NO-DEADLINE-AFTER-SIGKILL`), and for that case
the window reopens until the next write command's census.

## `pub enum OrphanWindow` › `UntilNextWriteCommandStart,`

Windows: nothing runs between the death and the next `upstroke` write
command, so the containers survive until its startup census.

## `impl OrphanWindow` › `pub const ALL: &'static [Self] = &[`

Both answers. Written out so the platform is an axis and not a constant.

## `impl OrphanWindow` › `pub const fn closed_by_a_reaper(self) -> bool {`

Whether a reaper closes it.

## `pub const fn orphan_window() -> OrphanWindow {`

This platform's orphan window.

## `pub struct FoundIntent {`

---------------------------------------------------------------------------
Read-only observations of the global namespace
---------------------------------------------------------------------------

## `pub struct FoundIntent {`

One intent record found in `<R>/containers`.

## `pub fn read_intent(path: &Path) -> Result<ContainerIntent, UpstrokeError> {`

Read one record back.

### Errors

[`UpstrokeError::Io`] when the file cannot be read, [`UpstrokeError::Refused`]
when it is not a `ContainerIntent`.

## `fn read_racing(path: &Path) -> Result<Option<ContainerIntent>, UpstrokeError> {`

Read one record back, answering `None` when it went away under the read.

The read half of [`RACING_ACCESS_ATTEMPTS`]: on Windows a file another
process is deleting answers `PermissionDenied` until that delete completes,
so "is it gone?" is a question about the outcome and not about the first
errno. The delete completes when the deleting handle closes, which is the
scheduling event [`racing_pause`] waits out, so the two loops share its
schedule. A record that is present and unreadable is still an error, after the
bound — silently skipping one would let a census admit over a container whose
ownership evidence it could not read.

### Errors

[`UpstrokeError::Refused`] when the file is not a `ContainerIntent`,
[`UpstrokeError::Io`] when it is still there and still unreadable after
[`RACING_ACCESS_ATTEMPTS`] attempts.

## `fn read_racing(path: &Path) -> Result<Option<ContainerIntent>, UpstrokeError> {` › `Err(other) => return Err(other),`

Not an IO answer at all: the bytes were read and are not a
record. Retrying cannot change that.

## `pub fn list_intents(private_root: &Path) -> Result<Vec<FoundIntent>, UpstrokeError> {`

Every intent record under `<R>/containers`, sorted by name.

"discovery at every write-command start **scans the whole namespace
`<R>/containers`** of the command's authorized private root **and** docker
ps by `upstroke.private_root`" — this is the first half; the second is
[`runtime::ContainerRuntime::containers_with_label`]. A missing directory is
an empty namespace, not an error: a run that has never launched a container
has none.

The staged `<name>.intent.tmp` half is skipped: it is writer-owned residue
that no reader may adopt, exactly as `Answer.StageWrite`'s `.partial` is.

### Errors

[`UpstrokeError::Io`] when the directory cannot be read, or whatever
[`read_intent`] returns.

## `pub fn list_intents(private_root: &Path) -> Result<Vec<FoundIntent>, UpstrokeError> {` › `let Some(record) = read_racing(&path)? else {`

A record that vanished between the directory read and this one is a
record another reclaimer removed, and that is not an error: "every
step idempotent and tolerant of already-gone so **two concurrent
reclaimers converge**".

Measured by lane C, not reasoned. With a bare `?` here,
`census::tests::concurrent_reclaimers_converge` refused with
`Io { NotFound }` on Linux in 2 of 20 runs, and with
`Io { PermissionDenied }` on the Windows guest — a whole write
command failing because another write command was tidying at the same
moment. A **malformed** record is still an error: "the record could
not be parsed" and "the record is gone" are different answers, and
only one of them licenses proceeding.

## `pub struct StagedIntent {`

One `<name>.intent.tmp` in `<R>/containers` whose published half is absent.

`PR6-ACCT-007`. [`write_synced`] durably creates the staged file before it
renames, so a crash — or a failing write, fsync or rename — leaves one
behind **before any container exists**: [`create_container`] takes an
[`IntentWritten`], which [`IntentWritten::certify`] mints by reading the
*published* record back, so nothing can have been created under a name whose
rename never landed.

[`list_intents`] skips it, exactly as `Answer.StageWrite`'s `.partial` is
skipped — a reader may not adopt writer-owned residue. That is right for
*discovery* and leaves the file with no reclaim path at all: no intent
candidate, no labeled container, so nothing ever calls [`remove_intent`] for
it. `census::run_startup_census` now enumerates them separately and gives
each one a disposition, so the staged half is **R26 residue with an
accounting class** rather than a file the tree has no row for.

## `pub struct StagedIntent` › `pub record: Option<ContainerIntent>,`

The record, when the staged bytes are a complete one.

`Some` is a write that finished and a rename that did not: the record is
as authoritative as a published one, and the census classifies it under
the ordinary owner-liveness rule because it carries the owner's run
directory. `None` is genuinely torn — the ownership evidence is the
**name**, which carries the run id and the incarnation but not the run
directory, so arm (ii)'s lock probe has nothing to ask about.

## `pub fn list_staged_intents(private_root: &Path) -> Result<Vec<StagedIntent>, UpstrokeError> {`

Every staged intent under `<R>/containers` whose published half is absent,
sorted by name.

A name that also has a published `<name>.intent` is **not** here: that name
is an ordinary candidate, and [`remove_intent`] removes both halves when it
is reclaimed.

### Errors

[`UpstrokeError::Io`] when the directory or a file cannot be read,
[`UpstrokeError::Refused`] when a staged file's stem is not a well-formed
container name — the same refusal [`list_intents`] gives a malformed
published one, for the same reason: an unreadable name in this namespace is
evidence the census could not classify, not evidence it may ignore.

## `pub fn list_staged_intents(private_root: &Path) -> Result<Vec<StagedIntent>, UpstrokeError> {` › `let record = match fs::read(&path) {`

Tolerant of already-gone, like every other read in this namespace: a
staged file that vanished under the scan is a writer that finished
its rename, or another reclaimer, and neither is an error.

## `pub fn remove_staged_intent(`

Remove one staged intent file.

Not a site of its own: the frozen [`ContainerSite`] has eight variants and
`RemoveIntent` is the one that accounts for the R26 record, both halves of
it — [`remove_intent`] already removes the staged file beside the published
one. This is that same site, reached for a name whose published half never
existed.

### Errors

As [`remove_intent`].

## `fn refused(error: RuntimeError) -> UpstrokeError {`

---------------------------------------------------------------------------
Primitives
---------------------------------------------------------------------------

## `fn refused(error: RuntimeError) -> UpstrokeError {`

A runtime failure, as the engine's error type. An `Unresolved` one keeps its
meaning: it becomes `UpstrokeError::Runner` with `ProcessFate::Unresolved`,
which `cancel_reached` reads, so a removal that left a process unresolved
cannot be counted as a removal.

## `fn staged_path(path: &Path) -> PathBuf {`

`<name>.intent` -> `<name>.intent.tmp`.

## `fn write_synced(path: &Path, bytes: &[u8], trace: &ContainerTrace) -> Result<(), UpstrokeError> {`

Write `bytes` durably: stage, fsync, rename, fsync the directory.

`run_creation`'s own four steps, each recorded in `trace` beside the
primitive that performs it. The file and directory barriers are
[`util::fsync_file`] and [`util::fsync_dir`] — the one call each that
`effects::tests::every_file_durability_barrier_in_a_funnel_module_goes_through_one_call`
censuses — rather than a `sync_all` of this module's own.

## `fn remove_if_present(path: &Path, trace: &ContainerTrace) -> Result<(), UpstrokeError> {`

Remove a file that may not be there, or may be going away under another
reclaimer.

## `fn racing_removal(`

Perform `remove` until the path is gone, however it went.

Answers whether **this** caller was the one that removed it, so a trace
records the removal once rather than once per reclaimer.

See [`RACING_ACCESS_ATTEMPTS`] for why this is not `if kind() == NotFound`.

### Errors

[`UpstrokeError::Io`] when the path is still there, and still refusing, after
[`RACING_ACCESS_ATTEMPTS`] attempts.

## `pub const DOCKER_PROGRAM: &str = "docker";`

---------------------------------------------------------------------------
The real runtime: the `docker` CLI
---------------------------------------------------------------------------

## `pub const DOCKER_PROGRAM: &str = "docker";`

The program name. `non_goals[3]` is "remote runners", so this is the local
CLI and nothing configures a socket.

## `pub struct DockerCli {`

The `docker` CLI.

Every process it starts is a **coordinator-side control-plane** call, and
deliberately does **not** go through the Runner: DESIGN.md:612 is "Workers,
repository-controlled gates, and reviewers all cross the boundary;
authoritative Git and the event log never do", and asking the container
runtime what it holds is the same kind of thing as authoritative Git — it is
how the boundary is *built*, so it cannot execute inside it.
`runner::contract::tests::every_production_process_start_is_classified` carries the
row that says so.

`deliveries` holds, by container name, each attached client a start
began and nothing has settled yet (`start_attached`, `settle_delivery`,
`settle_removed_client`). Shared by every clone, so the client a start
began is the one its collection or removal settles, whichever clone does it.

`unresolved_questions` holds, by container name, every process a bounded
question about that container (`read_outcome`, `unanswered`) started and could
not establish gone (`hold_unresolved`, root's PR12-J6-OBSERVATION-FATE-DROPPED).
Shared by every clone in the same way, never cleared, and read by every
settlement of that container (`settle_client_of`).

`question_bound` is how long one question that no invocation bounds may take
(`own_bound`): `None`, which `new` and `Default` give, is [`QUESTION_BOUND`].
Only a test sets another (`with_question_bound`), so a witness of a stalled
cleanup question ends in seconds rather than in a minute. It is a `Duration`
behind an `Option` so that the derived `Default`, which production builds the
CLI with, stays the production bound.

## `const QUESTION_BOUND: Duration = Duration::from_secs(60);`

The runtime's own bound for one `docker` question that no invocation bounds:
the collection's `container inspect` and `docker logs`, the release's and a
reclaim's `stop`, `kill`, `rm` and the observations that settle them, a
census's listing, the probe, the image and volume inspections and `docker
create` (K2, regular review 4, finding 2). Sixty seconds is a bound on a
daemon that has stopped answering, not a timing of one that answers: `docker
stop` alone may take its ten-second grace before it kills, and a healthy
daemon answers the rest in milliseconds. A question that reaches the bound is
handled by the funnel's kill and reap path. If the funnel returns a
`ProcessOutput` with `timed_out` set, the question fails as unfinished unless
`exec_streams` sees `output_limited` set for `docker logs`. It returns the
captured streams with that flag even if collection set it after `timed_out`.

## `impl DockerCli` › `pub fn new(trace: ContainerTrace) -> Self {`

A CLI whose operations are recorded in `trace`, with no stdin delivery in
flight.

## `impl DockerCli` › `pub fn available() -> bool {`

Whether `docker` is on this machine and its daemon answers.

Two questions and not one, because `docker` exits **non-zero** with a
daemon-unreachable message when the binary is present and the daemon is
not — the same shape as `codex login status`, whose exit code and output
disagree.

## `impl DockerCli` › `fn exec(&self, op: RuntimeOp, target: &str, args: &[&str]) -> Result<String, RuntimeError> {`

Run one `docker` subcommand and capture its stdout, bounded by the runtime's
own bound (`own_bound`, [`QUESTION_BOUND`]) and read as every bounded question
is read (`read_outcome`, through `answer_within`).

`target` is what the call log names — the container, image or volume the
operation is about, rather than the subcommand, so the trace of a real
run and the trace of a fake one are the same shape.

**Every question is bounded** (K2, regular review 4, finding 2; prior
PR7-STD-CONTAINER-EXEC-UNBOUNDED). Until K2 this and `exec_streams` waited on
an unbounded `Command::output()`, so a `docker` that stopped answering held
the supervision, the collection and the cleanup that asked it for as long as
it stalled: an invocation with a 100 ms timeout took 1.063 s against a stub
whose observation slept one second (the reviewer's witness). Every question
now runs under the process funnel (`question`), which ends it at its bound,
kills and reaps what it started and keeps the fate it established. One
consequence on Unix: the funnel refuses a launch once a termination signal is
pending, so a release asked during a shutdown fails rather than waits, and
the container is the container reaper's and the next census's to reclaim,
as for any release that could not finish.

## `impl DockerCli` › `fn exec_streams(`

The same bounded call, keeping **both** streams, for `docker logs`, and saying
whether its capture was cut at the funnel's output limit. A limited answer
is not a failure: the collection keeps what was read and reports it limited
(`ContainerExecution::output_limited`), as the runner's own bound did before
K2, so a gate whose output overran the limit still fails as one. Otherwise an
answer that ended before it answered fails (`unfinished`), a nonzero exit is
classified (`classify_docker_failure`), and a question its supervisor did not
answer keeps that supervisor's fate (`unanswered`). The funnel ends a question
at its output limit only when it sees a capture cut before the question exits,
the funnel's collection of the streams sets the flag, and a limited answer is
returned whatever its exit.

`PR6A-DOCKERCLI-MERGES-STDERR-INTO-STDOUT`: [`Self::exec`] returns only
stdout and drops the child's stderr on success, so every container
invocation's stderr was lost. A gate's failure output is its stderr and
becomes retry feedback (DESIGN.md:576); both shipped adapters read
stderr; `host::run_shell_probe`'s refusal quotes `output.stderr` and
would have quoted nothing. Measured on docker 29.7.2, `docker logs`
**separates** the two streams — `docker logs <c> 2>/dev/null` gives the
container's stdout and `2>&1 >/dev/null` gives its stderr — so there was
never anything to merge and the previous comment's premise was wrong as
well as its consequence.

## `impl DockerCli` › `fn own_bound(&self) -> Duration {`

The bound of a question no invocation bounds: [`QUESTION_BOUND`] unless a test
shortened it (`question_bound`).

## `impl DockerCli` › `fn question(`

The one `docker` question the runtime asks, under the process funnel
(`agent::proc::run_with_timeout_classified`) with `timeout` and `stop` as the
caller chooses them: the invocation's remaining time and its cancellation for
`exec_within`, the runtime's own bound and no stop for `exec` and
`exec_streams`. The funnel ends the question at either, kills and reaps what
it started, and bounds what it captures. Every container operation but the
attached client reaches the daemon through here, which is one of the two
`run_with_timeout` mentions `every_production_process_start_is_classified`
counts in this file; the other is `attach_client`.

No lease is passed here: the helper's Unix reaper takes the asking thread's
cleanup scope, which a container invocation enters for its whole duration with
the lease paths its call carried (`ContainerRunner::invoke`), so whatever this
question is about -- a container, a credential volume, an image -- its helper
holds that invocation's leases and no other's
(`PR12-INV9-CONTAINER-HELPER-CLEANUP-LEASE`).

## `impl DockerCli` › `fn inspect(`

`docker inspect` a thing, tolerating "no such object" as absence.

## `impl DockerCli` › `fn listing_within(`

[`Self::listing`] bounded by the invocation (`exec_within`): the attached
start's wait for its container to leave `created`, and the supervision's
observations (`observe` under `QuestionBound::Invocation`, K2).

## `impl DockerCli` › `fn exec_within(`

A `docker` question bounded by the invocation's deadline and its cancellation:
the start's (the attached start's state observations and its diagnostic after
a client ended, and the detached `docker start`; root's
PR12-ATTACHED-START-UNBOUNDED-DOCKER-OBSERVATION finding, J6), and since K2 the
supervision's observations of the started container. It runs under the process
funnel (`question`) with the time left as its timeout and the cancellation as
its stop. A question whose deadline has passed, or whose invocation was
cancelled, is not asked. `exec_within` hands its question to the method that
records its stop (`answer_recording_stop`), so the failure of one that its
cancellation ended names that end.

## `impl DockerCli` › `fn answer_within(`

What one question `exec` asks under the runtime's own bound answered, read
with its supervisor's fate kept (PR12-J6-OBSERVATION-FATE-DROPPED). Its stop
answers false, and its outcomes are `read_outcome`'s:
- a question its supervisor did not answer is read by `unanswered`;
- a question its bound ended, which the funnel killed and reaped, or an answer
  longer than the runner reads: `Failed`; a nonzero exit is classified by
  `classify_docker_failure`: `Unreachable` when its stderr means the daemon
  was never reached (`is_unreachable_diagnostic`), and `Failed` otherwise.

`answer_within` reads its outcome as that of a question whose stop never fired
(`QuestionStop::NeverFired`): `exec` asks with a stop that answers false.

## `impl DockerCli` › `fn answer_recording_stop(`

One question asked with `cancellation` as its stop, and read knowing whether
that stop fired. The question it is given is handed a stop predicate that
answers `cancellation.is_cancelled()` unchanged and records
`QuestionStop::Fired` whenever it answers true, and the outcome is then read by
`read_outcome` with that record. So an unfinished question names its
invocation's cancellation only when the predicate was asked and answered true,
and the process funnel property under `unfinished` is what makes such an
answer the question's end. The record is local to the call, so it is this one
question's. `exec_within` gives it a question run under the process funnel
(`question`), and
`tests::an_unanswered_docker_question_names_its_cancellation_only_when_its_stop_fired`
gives it stand-ins that ask the stop or do not, with no `docker` at all.

## `impl DockerCli` › `fn read_outcome(`

The reading `answer_within` and `answer_recording_stop` share, told by its
caller whether the question's stop fired, which it passes on to `unfinished`
alone. In order: a question its supervisor did not answer is read by
`unanswered`; an output its bound ended, or one with no exit code, fails
through `unfinished`; one the limit flagged fails as an answer longer than the
runner reads; exit 0 answers its stdout; and any other exit is classified
(`classify_docker_failure`). So an output with no exit code fails through
`unfinished` even when it is limited, and only one that exited is an answer
longer than the runner reads.

## `impl DockerCli` › `fn unanswered(`

A question whose supervisor returned no answer, by the fate the supervisor
established:
- it never started the question: `RuntimeError::Unreachable`;
- it established the process gone and still failed: `Failed`;
- it could not establish the process gone: `Unresolved`. The fact is held under
  the container the question was about (`hold_unresolved`) before the error is
  returned. A caller that drops the error, as the diagnostic after a client
  ended does, or one that reads a deadline or a cancellation at the same
  moment, cannot lose it. A question about something other than a container,
  an image or a volume, holds its fact under that name, which no settlement
  reads; its error is unresolved all the same.

## `impl DockerCli` › `fn hold_unresolved(&self, name: &str, fact: &str) {`

Hold one unresolved question under container `name`. Nothing removes it: a
later clean removal establishes the container gone, not this process, and no
process scan looks for it.

## `impl DockerCli` › `fn image(`

An image inspection from `docker image inspect`'s Go-template output.

## `impl DockerCli` › `fn start_attached(`

Start a container whose command has input, and deliver that input exactly
once, then EOF (PR12's D-C, carried by the coordinator, authorized in
root's prompt follow-through, and reworked by root's START-DEADLINE and
DELIVERY-OWNERSHIP findings).

The host runner writes a worker's prompt to the child's stdin
(`CommandSpec::stdin`). A container created without stdin read none:
measured with a stub on real Docker, a containerized process read 0 bytes
(the coordinator's `debug-3`). What a real CLI does with an empty stdin was
not executed. A call that holds its input open until the output carries a
line (`RunnerCall::holding_input_until`) is refused before any container
question, as `NeverStarted` (`ContainerRunner::invoke`,
`docs/internals/runner/container/exec.md`).

The path, given that `create` passed `--interactive`:
- the client, `docker start --attach --interactive <name>`, runs under the
  process funnel (`agent::proc::run_with_timeout_classified`) on a thread of
  its own (`attach_client`). The funnel is the owner: it spawns the client in
  a process group of its own, so a terminal's interrupt never reaches it and
  is never forwarded to the container; it writes the payload and closes the
  pipe, which is the EOF, with its own broken-pipe rule; it bounds the
  client's output, which nothing reads, since the run's output is `docker
  logs`'; and it stops, terminates and reaps the client when asked to stop
  or at its backstop, the invocation's deadline plus two `CLIENT_GRACE`s;
- the call waits for the container to leave `created` (`await_started`),
  bounded by the invocation's deadline and its cancellation, which the start
  proof carries. It never waits for the workload or for the write;
- if the container never leaves `created` — the client ended, the deadline
  passed, the invocation was cancelled, the state could not be read or the
  container is gone — the client is settled (`settle_client_of`) and the
  start fails, saying how the client ended. A client that cannot be
  established gone fails the start as `RuntimeError::Unresolved`, and its
  record stays for the removal the failed launch's cancel then performs.
  So does a question of the wait or of the diagnostic whose process could not
  be established gone: `await_started` reports such an observation as itself,
  even at the deadline or on a cancellation, and the settlement reads the
  fact `unanswered` held;
- once the container has started, the client is kept, owned, by name, until
  its collection or its removal settles it.

So a start never waits for the workload or for an unbounded write; the
runner's supervision, timeout and cancellation proceed as before; and no
client is ever detached while something reports success.

**The diagnostic after an early client exit is bounded by the invocation**
(J13, regular review 3, finding 2; DESIGN §26). When the client ended while
the container was still `created`, the start asks `docker container inspect
--format {{.State.Error}}` for the daemon's reason and appends it to the
failure. The question runs under the invocation's own deadline and
cancellation (`exec_within`), the bounds the wait before it had, so a
diagnostic that stalls ends where the invocation does and adds nothing to the
reason. It is best-effort by design: its answer only enriches a failure that
is already decided, so its error is dropped (`.ok()`), and what that could
hide is kept instead: a question whose process could not be established gone
is held under the container (`unanswered`, `hold_unresolved`) and makes
the settlement unresolved. Until J13 the question took a fresh `CLIENT_GRACE`
from the moment it was asked: a 200 ms invocation took 1.64 s against a stub
diagnostic that slept 1.5 s (the reviewer's stub witness).

The prompt reaches the client's stdin and nothing else: not argv, not the
environment, not a mount, not a log. The trace records the operation and the
container's name only.

`RuntimeOp::Start` is the operation `start` hands it, so the domination
census sees that name in `start` alone.

## `impl DockerCli` › `fn own_client(&self, name: &str, client: AttachedClient) {`

Keep `name`'s client, owned, until something settles it.

## `impl DockerCli` › `fn client_record(&self, name: &str) -> Option<ClientRecord> {`

Take `name`'s record to settle it. Whoever takes it settles it or keeps it
again.

## `impl DockerCli` › `fn keep_client_record(&self, name: &str, record: ClientRecord) {`

Keep a record: an owned client, or an unresolved fact.

## `impl DockerCli` › `fn settle_client_of(&self, name: &str) -> ClientSettlement {`

The one settlement of `name`'s processes, for the start's failure, the
collection and the removal alike (root's DELIVERY-OWNERSHIP follow-through).
A container with a held unresolved question (`hold_unresolved`) settles
`Unresolved` whatever its client did, naming the client's settlement and the
held facts both (PR12-J6-OBSERVATION-FATE-DROPPED). The client's own
settlement (`settle_attached_client_of`):
- no record: `Absent`;
- an unresolved fact: `Unresolved`, and the fact stays, so repeated
  settlement keeps reporting it;
- an owned client: `settle_client` gives it `CLIENT_GRACE`, asks it to stop
  and gives it another. One that still has not ended stays owned, live, and
  is `Unresolved`. One that ended is classified by its typed end: a
  supervision that ended with `ProcessFate::Unresolved` becomes an
  unresolved fact, kept in place of the finished thread's handle, which is
  dropped; any other end, an exit, a verified stop, or a failure whose
  process was established gone, is `Ended`.

A finished supervising thread alone never counts as a settled client: only
its typed result does.

## `impl DockerCli` › `fn settle_delivery(&self, name: &str, exit_code: Option<i32>) -> Result<(), RuntimeError> {`

How a container's input went, settled when its output is collected.

Nothing to settle without a record. An owned client whose container still
runs was collected because it timed out: it stays owned, and the removal that
follows settles it. Otherwise the client is settled: an `Ended` client is
judged by `delivery_verdict`, and an `Unresolved` one fails the collection as
`RuntimeError::Unresolved`, its fact kept for the removal, which reports it
again.

## `impl DockerCli` › `fn settle_removed_client(&self, name: &str) -> Result<(), RuntimeError> {`

The removal's settlement of `name`'s client, whatever path reached it: the
timeout's, the cancellation's, the failed launch's or the completed
invocation's. `Absent` and `Ended` settle the removal: the client's process
is established gone, and its delivery is judged only where a result is
reported, at collection. `Unresolved`, a live client or a kept fact, fails
the removal as `RuntimeError::Unresolved`, so the release cannot count it, and
the invocation's fate is `Unresolved`.

## `const ATTACHED_START_POLL: Duration = Duration::from_millis(25);`

How often a waiting start looks at the container's state, and a settlement
at its client.

## `const CLIENT_GRACE: Duration = Duration::from_secs(5);`

How long a client is given to end on its own, and then again after it is
asked to stop.

## `enum ClientRecord {`

What the runtime keeps for a container's client: the owned client while its
end is unknown, or, once its supervision ended without establishing its
process gone, only that fact. A fact is never resolved by this runtime: it
has no process left to observe.

## `enum ClientSettlement {`

What one settlement established: no client, a client's end, or an
unresolved client.

## `struct AttachedClient {`

One attached start's client: the funnel's stop flag, and the thread that
runs the funnel, whose result is the client's terminal state. Kept until
that result is taken (`into_end`).

It has no `Drop` of its own: `src/runner/container.rs` is a classified
module, a `drop` would be one more externally reachable name for
`effects/wrappers.toml`, and the funnel already bounds the client without
one. A client whose runtime is dropped before anything settles it is
stopped by its funnel at its backstop, the invocation's deadline plus two
`CLIENT_GRACE`s, and reaped there; nothing reports success meanwhile.

## `impl AttachedClient` › `fn has_ended(&self) -> bool {`

Whether the client's supervision has finished: the thread that runs the funnel
has returned, or its result was already taken, so the result is there for
`into_end` to read. That says nothing about the client's process. The funnel
can return a `ProcessFailure` whose fate is `Unresolved`, and the thread can
have panicked; in either case the client may still be running. `into_end`
reads the typed fate that says which, and `settle_attached_client_of` keeps an
unresolved one (PR12-REG6-ATTACHED-END-NOTES).

## `impl AttachedClient` › `fn ask_to_stop(&self) {`

Ask the funnel to stop the client: it terminates the client's process group
and reaps it on its next poll.

## `impl AttachedClient` › `fn into_end(mut self) -> ClientEnd {`

The client's terminal state, from the funnel's own result: exited with a
code, stopped (asked to, or at its backstop), or failed, which carries the
funnel's error and, typed, the process fate it established. A wait, a write
or an attach that failed is a failure here, never an exit with no code. A
supervising thread that panicked, or an end already taken, is a failure
whose fate is `Unresolved`: nothing established the process gone.

## `enum ClientEnd {`

How an attached client ended.

## `enum NotStarted {`

Why an attached start's container never left `created`.

## `fn attach_client(`

Start the client under the process funnel, on a thread of its own. The
funnel is called with `ProcessSite::Spawn` and `ProcessSite::Terminate` and
no hooks, like the host runner's, and with the cleanup reaper it arms for
every supervised child. If the thread cannot start, no client was spawned,
so none can reach EOF with an empty input.

`leases` are the cleanup lease paths the starting invocation carried
(`CoveredStart::leases`), moved to that thread by value: a new thread is inside
no cleanup scope -- not the one the invocation entered on its own thread -- so
without them the attached client's reaper would hold no `cleanup.lock` and
could outlive a killed coordinator while the next writer passed admission
(`PR12-INV9-CONTAINER-HELPER-CLEANUP-LEASE`).

## `fn await_started(`

Wait for the container to leave `created`, polling its listed state: started
when it is anything else, gone when it is not listed. Not started when the
client ended while it was still `created`, when the invocation was
cancelled, or when the deadline passed. A state that cannot be read ends
the wait too. Each is checked on every poll, so the wait is bounded by the
deadline plus one poll and one listing. A failed reading is the cancellation
or the deadline when either has fired, except an unresolved one, which is
always reported as itself (`NotStarted::Unobserved`).

## `fn settle_client(`

Settle a client: wait up to `grace` for it to end, then ask it to stop and
wait up to `grace` again. True once it has ended; false when it still has
not, which is an unresolved client and never a success.

## `fn delivery_verdict(`

Judge a settled client against its container's exit:
- a client that exited with the container's own code ended with it. The
  input was delivered, or the program stopped reading early; either way the
  program's own exit and output are its result, as the host funnel's broken
  pipe is (`agent::proc::input`);
- a client that exited with another code: the attach broke while the
  container ran, and the input may not have been delivered. An error;
- a client that had to be stopped did not end with the container: an error;
- a client whose funnel failed — a wait, a write other than to a broken
  pipe, or the attach — is an error that carries the failure.

A client that died with the container's own code would read as the first
case; that residue is accepted and named here.

## `fn combined_removal(`

One removal's answer from its two outcomes, the container's and its attached
client's (root's combined-removal follow-through). A settled client leaves
the container's answer as it was, success or ordinary failure. An unresolved
client is never masked: after a successful removal it is the answer, and
after a failed one it is still `RuntimeError::Unresolved`, carrying both
diagnostics. So `cancel_reached` sees an unresolved process even when the
container's own removal failed after a stop or an observed exit, and keeps
the view and the intent.

## `fn docker_command(args: &[&str]) -> Command {`

The one builder of a `docker` child. Every container operation's
`Command` comes from here: the bounded questions the process funnel runs
(`question`) and the attached client it runs (`attach_client`), the things
`every_production_process_start_is_classified` counts.

## `fn exit_status_of(name: &str, status: &str) -> Result<i32, RuntimeError> {`

The exit status `docker container inspect --format {{.State.ExitCode}}`
reported, as a number, or a `Failed` collection that quotes what it reported.
Until K2 the collection read it with `.parse().ok()`, so an answer that was not
a number became a missing exit code, which the runner reports as a process a
signal ended: an ambiguous answer read as a fact (standards §9), and a
discarded error that §7 binds in a body K2 changed. A free function, as
[`classify_docker_failure`] is, so the reading is testable without a daemon
(`tests::an_exit_status_the_runtime_reports_is_read_as_a_number_or_refused`).

## `fn spelled(args: &[&str]) -> String {`

A question as its diagnostics name it: `` `docker <args>` ``.

## `enum QuestionStop {`

Whether a question's stop fired: `Fired` when the stop predicate it was handed
answered true, which in the process funnel ends the question, and `NeverFired`
when it never did. `answer_recording_stop` records it. `answer_within` and
`exec_streams` pass `NeverFired`: `exec`, which reads through `answer_within`,
and `exec_streams` ask with a stop that answers false. `end_and_time` reads it
for `unfinished`, to say whether the end a question met was its invocation's
cancellation.

## `fn unfinished(`

The failure of a question that ended before it answered: its bound passed, its
invocation was cancelled, its output passed the limit, or a signal ended it.
The funnel established the question's process gone before it returned the
output, and killed it first when its bound, its cancellation or the output
limit ended it, so it is `Failed`, not unresolved.

The message keeps its old words first and then names the end the question met
and how long it ran (`end_and_time`):

```text
`docker <args>` ended before it answered: the bound it was asked under passed, its invocation was cancelled, or a signal ended it; the end it met was <end>, after <N> ms
```

The end is the first of four readings that holds, in this order:

1. `its bound`, when the funnel's timeout ended the question (`timed_out`);
2. `its invocation's cancellation`, when the question's stop fired
   (`QuestionStop::Fired`, which `answer_recording_stop` records);
3. `the output limit or a signal`, when the output is limited
   (`output_limited`);
4. `a signal`, when none of those holds: its process exited with no exit code.

The bound and the cancellation come first because the funnel acts on each
inside its wait loop and leaves the loop there, so each is an end the funnel
itself met, while the limit flag can also be set after the loop, when the
output is collected: a question its bound ended can come back limited, and it
still met its bound. The first two never both hold of one output, since the
funnel checks its bound before it asks the stop and leaves the loop on either.

The cancellation reading rests on a property of the process funnel: it
consults a question's stop predicate only in its wait loop, where a true answer
ends the question, so a recorded true answer is the funnel's stop end. Nothing
enforces that property; it is how the wait loop is written. A funnel that asked
the predicate anywhere else, or went on after a true answer, would make this
reading name a cancellation that did not end the question.

The limit names a pair because the output cannot tell the two apart. The drain
keeps reading past the limit and flags it, each pass of the wait loop looks for
an exit before it checks the limit, and collection sets the output's limit flag
from the drains' own, so a question that a signal ended after writing more than
16 MiB to either stream reads exactly as one the funnel killed at the limit: no
exit code, not timed out, no stop fired, and the flag set.

N is the output's `duration` in whole milliseconds, rounded down. The funnel
measures it from just before the spawn to the end of its wait loop, so it
includes the kill of a question the funnel ended and leaves out the drain that
follows the loop.

The old words stay first, with the end and the time after them rather than in
their place, because rulings, findings and the operator's fingerprint checks
match them by substring.

In the process funnel, all at master `6513c22d`: `src/agent/proc.rs` lines 229
and 414 (what N spans), 353 and 398 (where the stop is consulted), 439
(collection sets the limit flag), and `src/agent/proc/drain.rs` lines 218 to
224 (the drain reads past the limit).

## `fn end_and_time(output: &ProcessOutput, stop: QuestionStop) -> String {`

The clause `unfinished` appends to its old words, in the form
`; the end it met was <end>, after <N> ms`. The end is the first of
`unfinished`'s four readings that holds, and N is the output's `duration` in
whole milliseconds, rounded down; their order, and what N spans, are under
`unfinished`.

## `fn exit_text(exit: Option<i32>) -> String {`

An exit status for a diagnostic.

## `fn docker_create_arguments(spec: &CreateSpec) -> Result<Vec<String>, String> {`

The `docker create` argument vector for `spec`, a pure function so the
argv is assertable with no daemon
(`tests::the_docker_create_arguments_carry_a_user_and_an_open_stdin_only_when_the_spec_does`).
`--user <uid>:<gid>` when the spec names a user, and `--interactive` when
its command has input, both options before the image id. It refuses, with
`mount_argument`'s reason, a spec holding a mount the `--mount` option
cannot carry exactly; `DockerCli::create` turns that into
`RuntimeError::Failed { operation: Create }` before `docker` runs. The plan
already refused such a mount before any effect, so this is the backstop,
not the first check.

## `struct ImageInspectionRaw {`

What `docker image inspect` reported, before it becomes an
[`runtime::ImageInspection`].

## `fn into_inspection(self) -> runtime::ImageInspection` › `digest: self`

"the manifest digest **when reported**". An image built locally
and never pushed has no repo digest, and `None` is the record
INV-23 asks for in that case.

## `fn split_list(raw: &str) -> Vec<String> {`

A comma-separated Go-template list, with the empty case as an empty vector.

## `const PS_FIELD_SEPARATOR: char = '\u{1f}';`

The field separator of [`PS_FORMAT`]'s output.

`U+001F` INFORMATION SEPARATOR ONE, the byte its name is for. It is not a
character any of this engine's own label values carry — a path label is
percent-encoded ASCII, a run id and an incarnation are ULIDs, an invocation
is `[0-9A-Za-z._]` — but a **foreign** container carrying this private
root's label may carry anything at all, so [`parse_ps_output`] treats a line
with the wrong field count as unreadable evidence and refuses rather than
trusting a mis-split.

## `const PS_FORMAT: &str = "{{.Names}}\u{1f}{{.Label \"upstroke.private_root\"}}\`

`docker ps --format` for the census: **one placeholder per label**.

`{{.Labels}}` renders every label of a container as an **unescaped
comma-joined `key=value` string**, and a label value may itself contain
commas and `=`. Measured on this box, `docker` 29.7.2, a container labelled
`upstroke.run=RUN1` and `upstroke.run_dir=/a,b=c`:

```text
--format '{{.Names}}|{{.Labels}}'      -> r2probe|upstroke.run=RUN1,upstroke.run_dir=/a,b=c
--format '{{.Label "upstroke.run_dir"}}' -> /a,b=c
```

The first is ambiguous *in the daemon's own output* — `upstroke.run_dir=/a`
and a label `b=c` is an equally good reading of those bytes, and it is the
reading the shipped `split(',')` took. For `upstroke.run_dir` that truncation
sends arm (ii)'s probe to a shorter, different directory, finds no
`run.lock`, and reclaims a **live** owner's container (`PR6-RECOV-002`). So
this asks the daemon for each field on its own, which is the one rendering
that cannot be ambiguous, rather than parsing a format that permits its own
delimiter inside a field.

All five labels, not the three the census reads today: the discovered
container's map is the same shape it always was, so a later reader is not
silently handed a map that lost the two nobody happened to need.

## `const PS_LABELS: &[&str] = &[`

The labels [`PS_FORMAT`] asks for, in the order it asks for them.

Written out beside the format string and checked against it by
`tests::the_ps_format_asks_for_exactly_the_labels_the_parser_names`, so a
placeholder added to one and not the other is a failing test rather than a
field read under the wrong name.

## `fn parse_ps_output(text: &str) -> Result<Vec<DiscoveredContainer>, RuntimeError> {`

`docker ps`'s answer, one container per line.

**A line whose field count is not `1 + PS_LABELS.len()` is refused**, and
that is the fail-closed half of [`PS_FIELD_SEPARATOR`]: a label value
carrying the separator splits into too many fields and one carrying a
newline splits its container across two lines with too few, and either way
the values no longer line up with the names. Guessing which field is which
at that point is how a census probes the wrong lock.

An **empty** rendered value is recorded as an absent label rather than as a
present empty one, because `{{.Label "x"}}` renders both as the empty string
and this side cannot tell them apart. Both are refused downstream —
`census::from_labels_alone` refuses a missing ownership label and
`intent::owner_run_dir` refuses an empty run directory — so the collapse
costs a diagnostic's precision and never an admission.

### Errors

[`RuntimeError::Failed`] naming the line, when a line does not carry exactly
the fields [`PS_FORMAT`] asks for. `Failed` and not `Unreachable`: the
daemon answered.

## `const UNREACHABLE_DIAGNOSTICS: &[&str] = &[`

The diagnostics that mean **the daemon was never reached**, lower-cased.

`crash_reconstruction` hangs a whole branch on this distinction: "the
container runtime is required only when an intent exists or a labeled
container is discoverable … with **no intent and no reachable runtime it
proceeds**". A machine with `docker` installed and the daemon not reachable
by *this* process is the ordinary configuration, not a fault, and every
diagnostic below is one this engine must proceed past when it holds no
container evidence. Getting it wrong the other way — classifying "cannot
reach" as "reached and refused" — makes `upstroke run` refuse to start at all
on a machine that has no container work to do (`PR6-RECOV-005`).

**Measured, not recalled.** Every entry was produced on this project's build
box against `docker` 29.7.2 and is transcribed from that run's stderr.
Each command appears beside its diagnostic. The test
`runner::container::tests::real_docker_prints_the_transcribed_unreachable_diagnostics`
checks that the CLI's diagnostics for an absent socket and, on Unix, a
socket in an unreadable directory are classified as unreachable.

| # | command | stderr |
|---|---|---|
| 1 | `sudo -u nobody docker ps` | `permission denied while trying to connect to the docker API at unix:///var/run/docker.sock` |
| 2 | `DOCKER_HOST=unix:///nonexistent/docker.sock docker ps` | `failed to connect to the docker API at unix:///nonexistent/docker.sock; check if the path is correct and if the daemon is running: dial unix …: connect: no such file or directory` |
| 3 | `DOCKER_HOST=tcp://127.0.0.1:1 docker ps` | `Cannot connect to the Docker daemon at tcp://127.0.0.1:1. Is the docker daemon running?` |

Rows 1 **and** 2 were both classified `Failed` by the three-string test this
replaced: row 1 is the socket-permission case the review reproduced, and row
2 — `docker` 29's wording for an absent socket — is the shape a machine with
the daemon stopped produces, so the misclassification was not the rare case
it looked like. Row 2 does contain the words "if the daemon is running", but
the shipped predicate looked for the older `Is the docker daemon running`,
case-sensitively, and matched neither.

**Windows** keeps `error during connect` and the named-pipe wording it
wraps (`open //./pipe/docker_engine: The system cannot find the file
specified`), which is why that entry stays even though no row above produced
it on Linux.

Nothing here may overlap [`stop_already_settled`]'s `is not running`, which
is a **reached** daemon reporting a container's state; entries are whole
connection phrases for that reason, and
`tests::the_two_docker_diagnostic_tables_never_claim_one_message` holds the
two tables apart.

## `pub fn is_unreachable_diagnostic(detail: &str) -> bool {`

Whether a `docker` failure means the daemon was never reached.

Case-insensitive: `docker` 29 lower-cased "docker API" where earlier
versions wrote "Docker daemon", and a classification that turns on the case
of a vendor's prose is a classification that breaks on the next release.

See [`UNREACHABLE_DIAGNOSTICS`] for the measured table and for why this is a
named function with its own tests rather than a `matches!` at the call site:
every fake in this slice injects [`RuntimeError::Unreachable`] *directly*,
so nothing but a test of this function tests the thing that decides it.

A message the daemon spoke is proof the daemon was reached, whatever the rest
of it quotes, so [`speaks_for_the_daemon`] refuses before the table is
consulted. Without that the table is a phrase search over text the environment
shapes, in the direction that matters: an answered failure read as unreachable
makes `census::proceeds_without` true, and a write command then proceeds with
no container evidence over a runtime that answered and would not list a dead
owner's containers. The daemon's phrases are its own; the label values and
mount paths it quotes back are engine-supplied.

## `pub fn classify_docker_failure(operation: RuntimeOp, detail: String) -> RuntimeError {`

One failed `docker` invocation, as the seam's error.

A free function taking the raw stderr rather than a branch inside
[`DockerCli::exec_streams`], for the reason [`settle_stop`] is one: the
classification is reachable — and testable — **without a daemon**, and the
census tests can hand a fake runtime the error a verbatim diagnostic really
produces instead of asserting on an `Unreachable` they minted themselves.

## `fn is_absent(target: &str, detail: &str) -> bool {`

Whether a `docker` failure means "the object `target` is not there".

The phrases are unchanged and they are no longer read from the whole of
stderr: [`daemon_answer_about`] is what decides which text they may be looked
for in. `DockerCli::inspect` is the only caller that still turns this into an
answer on its own, and on every path it reaches — an image, a volume, and the
container reads inside `collect` and `create`'s read-back — an absent object
is a refusal or an error and never a settled process.

## `pub const REMOVAL_IN_PROGRESS: &str = "is already in progress";`

The verbatim shape the daemon answers the **loser** of two overlapping
removals with.

Measured on `docker` 29.7.2 by starting a container that writes 800 MiB and
issuing eight concurrent `docker rm --force --volumes`; one succeeded and
printed the name, and every other one printed exactly:

```text
Error response from daemon: removal of container <name> is already in progress
```

This is **not** absence, and it is not "already stopped" either — it is the
third state a racing reclaimer sees, and `T-CONTAINER.resume_action`'s
"(idempotent; **concurrent reclaimers converge**)" is false without it: the
losing reclaimer would return an error before `rm`, the view prune and the
intent removal, and the write command driving it would refuse rather than
converge. `PR6-CONV-002` is the entry; every fake race converged because
`FakeRuntime::remove` could not produce this answer at all — it can now,
through `set_docker_stderr`, and routes it through this very normalizer.

It is also **not evidence that the process is gone**. `containerRm` sets
the flag before `cleanupContainer` kills, so the loser learns only that the
winner holds it; it normalizes to [`Settled::RemovalInProgress`], which
lets a reclaimer continue and lets nothing conclude a fate
(`PR8-R4-REMOVAL-IN-PROGRESS`).

## `fn removal_answer(target: &str, detail: &str) -> Option<Settled> {`

What a `docker rm` failure established: an absent container is a gone
process, another reclaimer's removal in progress is nothing, and any other
failure is a failure.

## `fn settle_remove(`

`docker rm`'s raw answer, as the seam's: success is a gone process, because
`docker rm --force` kills and waits before it answers.

A free function for the reason [`settle_stop`] is one: the branch that
matters is one a real daemon produces **only** in a race, so a gated test is
the wrong and only place it could otherwise be observed. The transcribed
diagnostic is checked against the live daemon by
`tests::real_docker_prints_the_transcribed_removal_in_progress_diagnostic`,
so the table's oracle is `docker` and not this file.

## `fn image_by_id(&self, id: &str) -> Result<Option<runtime::ImageInspection>, RuntimeError> {` › `if found.id != id {`

`docker image inspect` resolves a *prefix* of an id and a tag alike,
so an answer whose id is not the value asked for is not an answer to
this question. The rebuild path's refusal is "the recorded image id
is absent from the runtime", and a different id present is exactly
that.

## `fn image_environment(&self, id: &str) -> Result<Option<Vec<(String, String)>>, RuntimeError> {`

`docker image inspect <id> --format '{{.Id}}<US>{{json .Config.Env}}'`
through `inspect`, so a daemon that says the object does not exist is
`Ok(None)` exactly as for `image_by_id`. The reported id rides along for
the reason `image_by_id` compares it: `docker image inspect` resolves a
prefix of an id and a tag alike, and an answer about another image is no
answer about the recorded one. `image_environment_of` reads the answer.

## `fn image_environment_of(`

The answer of `image_environment`, read strictly. The first line must hold
the reported id and the JSON environment separated by U+001F. A reported id
other than the one asked for is `Ok(None)`. `null` is an image that declares
no environment: `Some(vec![])`. Anything else that is not a JSON list of
strings, and any entry without `=`, is `RuntimeError::Failed` naming what
could not be read — the runner never guesses an environment it was not
given.

## `fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {` › `let (stdout, stderr, output_limited) =`

Both streams, separately. `docker logs` writes the container's stdout
to its own stdout and the container's stderr to its own stderr
(measured, docker 29.7.2) — see [`Self::exec_streams`]. Whether the funnel's
capture of `docker logs` was cut at its output limit is carried as
`ContainerExecution::output_limited` (K2): the funnel keeps at most its limit
of each stream, so the runner's own truncation (`exec::bounded`) could no
longer see that a stream was cut, and a gate's verdict depends on it.

## `fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {` › `self.settle_delivery(name, exit_code)?;`

A container that was given input reports how the input went before its
output is returned (`settle_delivery`). The streams are the ones `docker
logs` gave, still separate and still bounded by the runner as before: the
attached client's own output went nowhere.

## `fn start(&self, covered: exec::CoveredStart<'_>) -> Result<(), RuntimeError> {`

A plain `docker start` when the command has no input, as before. With
input, the attached start delivers it (`start_attached`).

`RuntimeOp::Start` is named here once, and handed to the helper: the
domination census in `exec::tests` pins every `RuntimeOp::Start` in
production to this method, and this keeps that true while the attached
path lives in a function of its own.

## `fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {` › `combined_removal(removed, self.settle_removed_client(name))`

After the container is removed, its attached client, if one is still owned,
is settled, and the two outcomes are combined (`combined_removal`). A
removal that could not settle the client is not a success.

## `fn docker_create_arguments(spec: &CreateSpec) -> Result<Vec<String>, String> {` › `args.push("--read-only".to_owned());`

`expected_failures_refusals[5]`. Measured against `docker`
29.7.2: without it `sh -c 'printf owned >/outside-role-mount'`
exits **0** and the byte lands in the container's writable layer,
so a gate's write outside every declared mount succeeds and only
the weaker "the host is unharmed" holds. With it the same command
answers `Read-only file system` and exits non-zero.

## `fn docker_create_arguments(spec: &CreateSpec) -> Result<Vec<String>, String> {` › `args.push(spec.image_id.clone());`

The **image id**, never a reference (INV-23).

`spec` is `covered.spec()`: the runtime creates the container the cover validated
(`FUA-I2-MACRO-WS`). `DockerCli` is where a start is implemented rather than called, so the
proof governs every call of this method, and the domination census pins every
`RuntimeOp::Create` to it and every `RuntimeOp::Start` to `start`.

## `fn create(&self, covered: exec::CoveredCreate<'_>) -> Result<CreatedContainer, RuntimeError> {` › `let reported = self`

The id the runtime says it used, read back from the created
container. Never `spec.image_id`: the whole point of the check the
caller then performs is that these two can differ.

## `fn remove(&self, name: &str) -> Result<Settled, RuntimeError>` › `let removed = settle_remove(`

`--volumes` (`PR6A-ANONYMOUS-VOLUMES-LEAK`). An image declaring
`VOLUME` gets an **anonymous** volume per container, and `docker rm`
without it leaves one behind per invocation: measured, **29** leaked
from one run of this suite. Those volumes are not R20 — R20 is the
operator's *named*, per-agent credential volume, "operator_owned" and
`persistent_output` in all five `at_run_end` outcomes. An anonymous
volume is created by `docker create` as part of the container and
nothing else can ever refer to it, so it belongs to **R26** ("container
+ labels + global intent"), and `Container.Remove` is where R26
balances. `--volumes` removes only anonymous volumes attached to this
container and **never a named one**, which is what makes reclaiming it
here a discharge of R26 rather than a violation of R20.

## `fn stop_answer(target: &str, detail: &str) -> Option<Settled> {`

What a `docker stop` / `docker kill` failure established: a container the
daemon says is not running or does not exist is a gone process; another
reclaimer's removal in progress is nothing.

The adjacent source comment retains the daemon's concurrent-reclaimer
protocol under standards §10 and §13. A stopped or removing container lets a
losing stop request continue cleanup, while other failures retain the intent
for retry. A removal in progress does not prove absence.

"every step idempotent and tolerant of already-gone so **two concurrent
reclaimers converge**" has two shapes on a real daemon, and only one of them
is "gone". Measured on `docker` 29.7.2, verbatim:

```text
docker kill <exited> -> Error response from daemon: cannot kill container: <n>: container <id> is not running
docker kill <absent> -> Error response from daemon: cannot kill container: <n>: No such container: <n>
docker stop <absent> -> Error response from daemon: No such container: <n>
docker stop <exited> -> succeeds, and prints the name
```

The **first** row is the load-bearing one and it is what a *racing*
reclaimer sees: A kills the container, B reaches `docker kill` after the
state has become `Exited`, and without this tolerance B returns an error
before observe / rm / view / intent cleanup — the opposite of the sentence.
`PR6-LANEF-003` records that deleting the tolerance passed the tests at that
historical head because the fixtures serialized the reclaimers. That is not
a claim about the current suite, which directly checks the stop-settlement
predicate, including the daemon's removal-in-progress response.

## `fn stop_answer(target: &str, detail: &str) -> Option<Settled>` › `removal_answer(target, detail)`

`removal_answer` and not `is_absent`: a `docker kill` issued against a
container another reclaimer is already removing answers with
`REMOVAL_IN_PROGRESS` too. The reclaimer continues past it, and it says
nothing about the process: the winner set the flag before it killed.

## `fn settle_stop(`

`docker stop` / `docker kill`'s raw answer, as the seam's: success is a
gone process, because both return after the daemon has seen the exit.

A free function taking the raw outcome rather than a `match` inside
[`DockerCli::stop`], so the tolerance is reachable **without a daemon**: the
branch that matters is one a real runtime only produces in a race, and a
gated test is the wrong and only place it could otherwise be observed. Since
the cover review of `9ee9784e` it is a thin naming of [`settle`] over
[`stop_answer`]: what it means to settle, and what a settlement has to be
established against, is one function shared with `settle_remove`.

## `const DAEMON_ANSWER: &str = "error response from daemon:";`

The Docker CLI opens a line with this, and with nothing to its left, when it
is relaying what the daemon said. A command that failed before it reached the
daemon — an endpoint it cannot resolve, TLS material that is not there, a flag
it does not know — never produces such a line.

Measured on `docker` 29.7.2 (`r6-evidence/docker-transcription.md` in the
artifacts): every typed subcommand this file issues relays the daemon's answer
with this marker, and the typed `image inspect` uses it too — only the generic
`docker inspect`, which this file never runs, wraps a 404 as
`Error: No such object:` instead. A local failure prints
`Failed to initialize: unable to resolve docker endpoint: …` and no such line.

## `fn daemon_answer_about(target: &str, detail: &str) -> Option<String> {`

The daemon's own words about `target` inside a diagnostic, lowercased, or
`None` when the CLI failed locally or answered about something else.

Absence and termination used to be read out of the whole of stderr, and stderr
is text the environment shapes. With TLS material missing under a directory
named `no such container`, the CLI fails **before contacting the daemon** and
quotes that path back; every phrase table in this file matched the quoted path,
so a local failure settled `Gone` and `ProcessGone` beside a container that was
still running. The sequence: a gate starts under valid TLS material, the
material disappears, every later Docker command fails locally, and the false
settlement prunes the mounted R19 view, removes the R26 intent, makes the Runner
answer `Gone`, and lets the verification settle and reclaim its snapshot while
the gate's container survives.
`tests::real_docker_fails_locally_without_ever_saying_a_container_is_gone`
reproduces the local failure against the live CLI.

Two things have to hold before a phrase means anything at all. The message has
to be one the daemon spoke, which the CLI marks by opening the line with
[`DAEMON_ANSWER`] and putting the daemon's message after it: a quoted path
lands mid-line, never at a line's start. And it has to be about the container
we asked about, which is what naming the target establishes. Each half refuses
a shape the other admits, and `tests::a_diagnostic_that_is_not_the_daemon_answering_about_this_container_settles_nothing`
carries one case for each — a local failure quoting the phrase, a local failure
quoting the phrase *and* the container's name, and the daemon answering about
another container.

Neither is proof on its own, and the pair is not proof either, because text is
evidence about a message and never about a process. What a surviving answer
earns is the right to **propose** a settlement, which [`settle`] then
establishes against the runtime before returning it.

An empty target answers `None` rather than matching every line: `contains("")`
is true of anything, and a normalizer whose gate is vacuous for one argument is
a normalizer with an ungated path.

## `fn speaks_for_the_daemon(detail: &str) -> bool {`

Whether the CLI relayed anything the daemon said, whoever it was about. Used
by [`is_unreachable_diagnostic`] in the direction the census depends on.

## `fn establishes(proposed: Settled, observed: Liveness) -> bool {`

Whether an observation establishes a settlement a diagnostic proposed.

`ProcessGone` is a claim about the process, so the runtime has to agree the
container is not running. `RemovalInProgress` claims nothing about the process
— the reclaimer continues and the residue names it — so there is nothing for an
observation to establish, and [`settle`] returns it without making one.

## `fn settle(`

The settlement a stop's or a removal's outcome establishes.

A success is the daemon's own answer: `docker stop`, `docker kill` and
`docker rm --force` return after the daemon has seen the exit, so nothing is
observed for one. A failure is read by `propose` for what its text claims, and
a claim about the process is then put to `observe`, which answers from the
runtime rather than from the failed command's stderr; a proposal the
observation contradicts is returned as the failure it was, leaving the intent
retained for a later reclaimer.

The observation is a parameter and not a call, so `FakeRuntime` settles through
this same function against its own state, and the tests that are about a
diagnostic rather than about an observation say which observation they mean.
`tests::never_observed` is the observer for the outcomes that must settle, or
refuse to, without asking the runtime anything.

## `fn listed_state<'a>(listing: &'a str, name: &str) -> Option<&'a str> {`

The state a `docker ps` listing holds for exactly `name`, or `None` when the
listing does not hold it.

`--filter name=` is a regular expression and matches every longer name that
contains this one — measured live, with `upstroke-probe-r6-longer` returned for
the filter `name=upstroke-probe-r6` — so the filter narrows the listing and
this comparison decides. `real_docker_lists_the_state_the_settlement_observation_reads`
creates the colliding name deliberately and fails if the filter stops matching
it, so the comparison is never left untested by a filter that got stricter.

## `fn liveness_of(listed: Option<&str>) -> Liveness {`

What a listing says about a container's liveness; `None` is the daemon not
holding the container at all.

The vocabulary and the fallthrough are PR6's, unchanged: a container being
removed counts as running until its record is gone, and a status this does not
enumerate lands on the terminated side. That fallthrough is the one weak arm
left among the sites that conclude a process gone, and it is not a defect
today: Docker's status vocabulary is closed and every member of it is
classified — `created`, `exited` and `dead` hold no live process — and every
way the query can fail is an `Err` before this match is reached. It would
become a defect if the runtime gained a state that means a process is still
running and is not one of the four this maps to `Running`: the census would
observe a live container terminated and `reclaim` would remove it. Refusing an
unenumerated state is the
conforming shape, but it would change PR6's behaviour with no reproduction
behind it, so the fallthrough stays.

## `const CONTAINER_STATE_FORMAT: &str = "{{.Names}}\u{1f}{{.State}}";`

The two fields the settlement observation reads. `{{.State}}` prints the same
lowercase vocabulary as `container inspect`'s `{{.State.Status}}` — measured
`created`, `running` and `exited` on the same container — which is what lets
[`liveness_of`] keep PR6's mapping while the query changes.

## `impl DockerCli` › `fn listing(&self, op: RuntimeOp, name: &str) -> Result<String, RuntimeError> {`

What the daemon holds for one container, from a command that had to reach it to
answer at all: the CLI fails when it cannot reach the daemon, so a listing that
succeeded is the daemon speaking, and the container's presence is a value in
that listing rather than a phrase in a diagnostic. An absent container is an
exit of **0** with no output, which no local failure can produce.

## `fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {`

Absence is read out of a listing that had to succeed, never out of a failed
`container inspect`'s stderr: the phrase a diagnostic carries is text the
environment shapes, and this is the observation every other settlement in the
runtime is established against.

The listing is asked under the bound the caller names (K2): the invocation's
deadline and cancellation for the supervision (`listing_within`), the
runtime's own bound for everything else (`listing`), among them the
settlements of a stop, a removal and a delivery and a reclaim's
`observe_terminated`, which run after the invocation's bounds may have passed
and must not be cut short by its cancellation.

## `fn mount_option_refusal(value: &str) -> Option<&'static str> {`

Why `value` cannot be carried exactly as one field of a `--mount` option,
or `None`. The CLI splits the option as CSV: `,` separates fields and `"`
quotes one, so either in a path would let the path rewrite the mount's
options; a control character (a newline above all) cannot ride a CSV
field intact; edge whitespace is what an option parser may trim; and an
empty value names nothing. Each is refused rather than escaped or
rewritten. `exec.rs`'s plan and `resolve.rs`'s resolution and target
check use this same predicate, so a value that resolves and plans is one
this function will carry.

## `fn mount_argument(mount: &runtime::Mount) -> Result<String, String> {`

One `--mount` argument, carrying each value exactly or refusing it
(root's recorded-mounts disposition: the earlier
`to_string_lossy().replace('\\', "/")` silently altered a non-UTF-8 path
and a Unix path holding a backslash, and joined fields with commas a path
could carry). A bind source must be UTF-8 (`to_str`, never lossy) and pass
`mount_option_refusal`; so must every target and volume name. A backslash
is an ordinary byte of a Unix name and is carried as written; only a
Windows build rewrites it to `/` (`host_spelling`), for every bind source it
mounts: the generated paths and the configured mounts. A Windows build accepts
configured mounts once `resolve.rs` has recorded each source's volume serial
and full 128-bit file id; only a platform that is neither Unix nor Windows
refuses `[runner] mounts`. `exec.rs` plans an accepted configured mount as the
same `Mount::Path` a generated path is.
`tests::a_mount_argument_carries_each_value_exactly_or_refuses_it` holds
both halves.

## `fn host_spelling(path: &str) -> String {`

The host path as `docker` on this platform takes it: unchanged on Unix,
`\` as `/` on Windows, for every bind source `mount_argument` writes, a
generated path or an accepted configured mount alike.

## `fn mount_argument(mount: &runtime::Mount) -> Result<String, String>` › `parts.push("type=tmpfs".to_owned());`

No source and no name: the surface exists only inside this
container and dies with it.

## `mod fake;`

-- test-only declarations ----------------------------------------------
At the BOTTOM, deliberately: `effects::production_region` cuts a source at
its first `#[cfg(test)]`, so a test module declared above would remove every
funnel in this file from the census that proves the Container group has one
(`PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN`).

## `impl DockerCli {`

One `docker` subcommand, raw, for the Docker-gated tests only.

Two of them need what the seam deliberately does not expose: the daemon's
**verbatim** stderr for an already-stopped container, so the transcribed
table in `tests` can be checked against the live daemon rather than against
itself; and a container carrying an **anonymous** volume, which `CreateSpec`
cannot express because `Mount::Volume` requires a name.

Below the `#[cfg(test)]` cut deliberately. `effects::production_region` stops
at the first `#[cfg(test)]` in a file, so this is invisible to every source
census — including `exec::tests::the_container_subtree_can_only_inspect_a_volume`,
which is the census that keeps production able to *inspect* a volume and
nothing else. A test fixture is not a production capability, and this is
where the tree draws that line.

## `pub(crate) use fake::{` › `LinkedRuntime, NO_OP_REAPER_PROGRAM, RecordingHooks, Start, StartPolicy, container_name_for,`

`NO_OP_REAPER_PROGRAM` is re-exported for the test doubles outside this subtree that back a
`ContainerRunner` and must say what their runner's reaper would run (`create/tests.rs`'s
`Inventory`): a double that kept the trait's default would arm a reaper over the real
`docker` CLI wherever one is on `PATH`, and be refused at its first launch where none is.

## `pub(crate) fn write_program_in_its_own_process(path: &Path, script: &str) {`

Test-only: writes `script` to `path` through `/bin/sh` in a process of its own (the process
funnel's `run_with_timeout`, bounded at a minute), then makes it executable by path, which
opens nothing. A write-then-exec fixture written through this test process's own descriptor
can be inherited by another harness thread's fork, and an `execve` of it then fails `ETXTBSY`
for as long as that fork holds it (`R6-D3`; `W2-HOST-TESTS-WRITE-THEN-EXEC-ETXTBSY`'s
mechanism, which #162 repaired for the host shims the same way); a reaper that cannot exec
its `docker` lists and kills nothing. It lives here rather than in `fake.rs` because the fake
forbids `std::process::Command`, and this file's allowance is module-wide.
`runner::host::tests::inherited_writer::the_reaper_relay_writer_leaves_no_writer_in_another_threads_fork`
holds it with the host suites' FIFO oracle.

It has twelve call sites. Three are bounded, each inside an isolated child started by
`run_test_isolated` under a deadline: `fake.rs`'s `reaper_relay_install_child`, the host suites'
`reaper_relay_writer_helper`, and the engine suite's `write_the_gate_probe_stand_in` under
`the_gate_role_probe_cases_child`. Nine are in ordinary tests with no outer bound: in
`container/tests.rs`, the test
`an_attached_start_whose_client_ended_early_asks_its_diagnostic_within_its_own_bounds` and the
helper `capability_control` (two sites); in `container/exec/tests.rs`, the test
`a_running_container_whose_observation_stalls_settles_at_its_deadline_or_cancellation_and_keeps_its_fate`;
and in `engine/tests.rs`, the helpers `git_shim`, `a_fake_cmd` and `delivery_program` and the tests
`a_mount_inside_an_inherited_common_directory_is_refused_by_run_and_resume_before_the_runtime_is_asked`
and `a_recorded_mount_whose_target_a_fresh_run_refuses_is_refused_by_the_resume_before_the_runtime_is_asked`.
Those nine are recorded as finding `PR368-WRITER-HELPER-UNBOUNDED-CALLERS`. The
funnel's end waits for its reaper's acknowledged exit without a bound, by design, so a call from
a test's own process can hold the suite for as long as that reaper is stopped (`FUA-I4-RELAY`,
PR #328's implementation review round 4).

## `pub(crate) fn run_program_in_its_own_process(program: &Path, args: &[&str]) -> Option<i32> {`

Test-only: runs a program by its path through the process funnel and returns its exit code.
Its one caller is `fake.rs`'s `reaper_relay_run_child`, the isolated child through which the
coordinator's reaper controls make their relay self-check (`R6-D2`); a call from a test's own
process would make the funnel's unbounded end there (`FUA-I4-RELAY`).


## `pub(crate) mod observed {`

Test-only: the runtime observation behind G7's native container acceptance record
(`engine::tests::container_acceptance_record`), constructed only by the armed half of
`engine::topology::entry::container_runtime`. It sits in this file's test-only tail because it
names `DockerCli`, which `effects::tests`' `NAMES_A_CONTAINER_RUNTIME` already records for this
file, and its `mount_argument` and `DockerCli::raw` are this file's own. A new module file would
have been a new member of that census's expected set.

**`ObservedRuntime`** is a `ContainerRuntime` that owns a real `DockerCli`, constructed with a
recording `ContainerTrace`, and delegates every one of the trait's operations to it, including
`reaper_program`. It returns that runtime's own result, errors included, and changes no argument,
order or bound. It is a recording wrapper, not a fake, proxy or second Docker client. Around the
delegation it notes, in the shared journal:

- for `create`: the planned `CreateSpec`, with environment names only and never a value, and each
  mount's `--mount` argument as `mount_argument` spells it for the daemon. Also the container's
  intent, read back from the private root as bytes and parsed here into the runner's own
  `ContainerIntent` (unknown fields refused), which binds the container to its invocation and to
  the policy digest the label set does not carry. The parse is here so that no module outside
  the container runner names that type, which
  `resolve::tests::no_module_outside_the_container_runner_writes_a_container_intent` enforces
  lexically. Then whether the run's `owner.json` was published, the result, and the daemon's
  answer to `docker container inspect` of the created container, before it is started;
- for `remove`: the same inspection immediately before the removal, then the removal's
  settlement;
- for `start`, `stop` and `collect`: their outcomes, and for `collect` the exit code and the
  output sizes;
- for the read-only questions (`probe`, image and volume inspection, `containers_with_label`):
  their outcomes, with an image environment reduced to its names;
- for `observe`: per container, counts of the liveness answers, because supervision polls.

The inspections use `CONTAINER_FIELDS`, a fixed `--format` of named fields: id, name, image,
`Config.Image`, labels, user, working directory, command, entrypoint, `OpenStdin`, read-only
root, `HostConfig.Mounts` (what the client asked for), `Mounts` (what the daemon holds), state,
platform and driver. The environment is left out, so the record cannot carry a value from it.
Each answer is kept exactly as the daemon printed it, with its length and SHA-256, beside its
parse. A second `DockerCli`, with tracing off, asks these questions, so the product runtime's
own trace holds only what the product asked.

**`Journal`** is the record those runtimes share. Shared ownership is the real lifecycle here
(§6). Each runtime lives inside the engine's `ContainerRunner`, or a census or inspection call,
and is dropped before `engine::run_with` or `engine::resume_with` returns, while the test reads
the journal afterwards. The runner's runtime is called from the coordinator's pipeline threads
at once. So the journal is one `Arc<Mutex<_>>`, whose single lock serializes each append and
the copy a snapshot takes. Each critical section is a push or a clone, with no nested lock or
callback. A snapshot copies the trace handles out under the lock and renders the traces after
releasing it, so no two locks are ever held together. A poisoned lock keeps its entries, as
`ContainerTrace`'s does. `snapshot` returns, per runtime, its construction site and identity
and its `DockerCli` trace as run-length pairs with the trace's digest, plus every operation in
order and the observation counts. The acceptance record compares each runtime's trace with the
journal by effect and container name, which shows that no create, start, stop or removal
bypassed the wrapper.

**The free functions** answer the record's own questions through a plain `DockerCli`:
`reachable` (the daemon's version probe), `daemon` (fixed-field `docker version` and `docker
info` answers and the current context), `image` (fixed-field `docker image inspect` of a
reference, which pulls nothing), `labelled` (the containers the daemon lists under a private
root's label), and `intent_directory`. A failed question is returned as data: the record fails
on it rather than this module panicking inside an engine thread.
