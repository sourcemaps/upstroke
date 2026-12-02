# `src/export.rs`

Extended notes for [`src/export.rs`](../../src/export.rs).

The code is the authority for what it does; this file is the whole of its prose, moved out of
the source verbatim. Each section is headed by the line of code the comment sat above, spelled
as it is in the source, so the heading is the grep string that finds the code.

## Module

Local, read-only projection of a run's recorded routing decisions.

## `#![allow(clippy::disallowed_methods)]`

LEGACY-EFFECT: this module is in the **frozen legacy section** of
`effects/allowlist.toml`, which carries its justification and the condition
under which the section shrinks. `decisions.effect_site_inventory.mechanism` (2).

## `pub struct Loaded {`

A successful load plus recoverable residue the caller must surface on a
separate channel from the machine-readable export.

## `struct ExportUsage {`

Export-schema-1 usage. This intentionally is not the engine's `Usage`:
adding an internal field must not silently add a public JSON key.

## `pub fn load(repo_root: &Path, wanted: &str) -> Result<Loaded, UpstrokeError> {`

Load and validate one stable run snapshot. No config, source plan, adapter,
or report is consulted.

## `pub fn load(repo_root: &Path, wanted: &str) -> Result<Loaded, UpstrokeError> {` › `let legacy = || {`

Always perform the closing stability check before returning a projection
error. Otherwise a racing resume could make a transient moving view look
like permanently invalid input.

## `fn failure_projection(kind: FailureKind) -> (&'static str, &'static str) {`

Deliberately exhaustive and wildcard-free: a new FailureKind is a compile error here.

## `fn is_supported_rfc3339(value: &str) -> bool {`

Validate the RFC 3339 subset Upstroke can record.

Event timestamps come from `SystemTime` as ordinary Unix seconds, so the
writer can never emit `:60`. Rejecting leap-second notation avoids accepting
it on arbitrary dates (which requires an external announcement table) while
retaining every timestamp an authentic Upstroke writer can produce.

## `struct Fixture` › `_tree: crate::rundir::scratch_tree::ScratchTree,`

The guard over the tree `Fixture::new` acquired, declared last so it drops after everything
else the fixture holds.

## `impl Fixture` › `fn new(tag: &str, events: Vec<Value>, tasks: Vec<Value>) -> Self {`

The root was `temp_dir()/upstroke-export-<tag>-<pid>-<n>`: a process id and a counter that
restarts at zero in every process, created over whatever stood there and removed by a `Drop` that
discarded the result, so a process drawing a recycled pid could compute the name a crashed
predecessor had left and build over it (`PR7-SCRATCH-FIXTURE-LEAK`). `acquire` refuses an
occupied root, names it with a ULID, and reclaims it when the guard drops.

## `fn exported_timestamps_use_the_supported_rfc3339_profile()` › `"2024-02-29T23:59:60.123Z",`

`:60` is not accepted blindly on a leap-year date, and even a
historical leap second is outside the writer's supported subset.

## `fn both_formats_preserve_start_order_reviews_and_frozen_features() {` › `fs::write(`

These current inputs are traps: the exporter must never consult them.

## `fn amendment_offsets(bytes: &[u8], events: &[TopologyEvent]) -> Vec<usize> {`

The byte offset at which each `plan_amended` line of the log begins, in log
order: the total length of the committed lines before it. The log's events are
its newline-terminated lines, one for one, so the walk pairs each event with
its own line. A log with no `plan_amended` has none.

## `fn schema_4_rows(`

D10 (PR12), the minimal schema-4 export: attempts only, one row per
`attempt_started`, joined to its task's registry entry as that entry stood
when the attempt started (so a dynamic repair task is exported like an
original, and a `plan_amended` recorded after the start does not reach the
row), in today's row shape. Values the schema-4 log does not record are left
empty where the shape allows (`adapter_cli_version`). The selection origin is
`user_override` when an answered binding override for the task names the
attempt's agent and model, `pin` for a pinned rung, and `auto` otherwise. No
merge verification, merge or other integration-ledger event becomes a row;
that ledger stays in `status` and `report.json`. The snapshot rule is
legacy's: a live run refuses, and the closing stability check runs whatever
the projection returned.

A row's `attempt_started_at` is the attempt's admission, which precedes its
slot permit. So a row's interval can include waiting for a slot, and
overlapping rows are not worker concurrency (design/25, "What an attempt's
interval is not").

A log that holds a `plan_amended` is observed again up to the line where an
amendment begins, once for each amendment an attempt precedes with no other
amendment between them, and never otherwise; one such prefix observation is
held at a time, released before the next is made, so the export holds up to
two observations where an unamended log needs one. Each prefix observation
re-reads the frozen plan and checks its digest against the recorded value. A
read failure, including a missing plan, or a digest mismatch ends the export
in an error. Changes after the last plan read escape detection. Any frozen
plan text in a row comes from bytes with the recorded digest.

## `fn build_row_4(`

`build_row`'s projection over a schema-4 attempt. An `attempt_interrupted`
settlement, or none, is an interrupted attempt with no record. Otherwise the
settlement's record supplies duration, cost, usage, failure and reviews,
validated as legacy validates them. That record is `attempt_finished`'s for an
attempt that did not succeed, and `candidate_prepared`'s for one that did:
`candidate_prepared` is the fold's only successful settlement.

Until brief 4's D4 documentation pass, `schema_4_rows` keyed settlements on
`attempt_finished` and `attempt_interrupted` alone. Every successful schema-4
attempt was then exported as a dangling, interrupted start, with no finish
time or cost. This is the same omission S9's projection had (`engine::report`,
`from_topology`). The export witness, P12-W18, now holds every row to its own
settlement.
