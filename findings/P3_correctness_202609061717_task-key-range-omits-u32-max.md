---
id: REVIEW212-TASK-KEY-RANGE-OMITS-MAX
severity: P3
disposition: deferred
category: correctness
pr: 212
reviewed_sha: 2c6d93d66d6144d39a3b1414f2cc7f9b20910a4c
location: src/topology/fold/outcome.rs:35
provenance: introduced_by_feature
first_bad: 303a023a75185b837a06c1ae057d46e30ce90006
guard: the next change to `src/topology/fold/outcome.rs`
---

## Failure sequence

Location as first recorded: `src/topology/fold/outcome.rs:35`,
`structurally_admissible` (as of the reviewed sha).

Finding 7 of PR #212's frontier pass.

`structurally_admissible` converts `self.tasks.len()` with
`u32::try_from(..).unwrap_or(u32::MAX)` and then iterates `0..keys`. A
half-open range stops one short of its bound, so the last key it examines is
`TaskKey(keys - 1)`.

`TaskRegistry::index_key` (`src/topology/registry.rs:463`) derives a key from
a dense index with `u32::try_from(index)`, so `TaskKey(u32::MAX)` is a valid
key: it is the key of the task at index `u32::MAX`, in a registry of
`u32::MAX + 1` tasks. At that length the conversion saturates to `u32::MAX`,
the range is `0..u32::MAX`, and `TaskKey(u32::MAX)` is never examined. If it
is the only ready or retry-ready task and no queued candidate is eligible,
`structurally_admissible` answers false, the run derives an ending outcome
instead of `NotEnding`, and a `run_finished` recording that outcome is
accepted while a dispatchable task remains.

The cardinality is extreme and no plan the ingestion accepts reaches it. The
boundary is still wrong, and it is wrong in the direction that ends a run
with work outstanding rather than the direction that refuses one.

## What the change that takes this up should do

Derive the bound so that no valid key is excluded -- iterate the registry's
own keys, or convert with `saturating_add(1)` on an inclusive range, or
refuse a registry this fold cannot enumerate rather than silently truncating
it. Whichever shape is taken, the test has to distinguish it from today's:
an assertion over a small fixture registry passes under both, so the witness
has to be the boundary itself, at a stubbed length, or the conversion has to
stop being a place where a boundary can hide.

## At #436's close (2026-12-08, ruling r238): selection, admissibility and the closure scan must share one range

#436, batch one of the Codex cleanup lane, took this finding up and closed unmerged after two review
rounds. Both rounds required changes: round one read `51a8cc62`, round two read `db8f82c3` on base
`d5aff4f5`. Round two's frontier JSON is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295203 and its regression lens is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295610. Quotations below are from
those two comments.

**#436 concerns three of the places that enumerate task keys.** On master (`0a4de9c0`,
read 2026-12-08) all three use the same saturating half-open range,
`u32::try_from(len).unwrap_or(u32::MAX)` and then `0..len`. At that commit `awaited_reset`
(`src/engine/topology/run.rs:1893`), `retained_keys` (`src/engine/topology/settle.rs:263`),
`observe_late` (`src/engine/topology/ledger.rs:622`) and `keys` in
`src/engine/topology/reachability.rs:606` use it too. The three are:

- selection, `src/engine/topology/select.rs:505`;
- structural admissibility, `src/topology/fold/outcome.rs:36`, in `structurally_admissible` (this
  file's location, line 35);
- the run closure scan, `keys` in `src/engine/topology/closure.rs:379`.

**What #436 changed.** Round one's `ef743461` widened admissibility alone. Round two's `db8f82c3`
added `TaskKey::range` (`src/topology/registry.rs:25`) and moved selection (`select.rs:504`) and
admissibility (`outcome.rs:36`) onto it. It left the closure scan (`closure.rs:377` at the head) on
the old range, because that file was outside the diff.

**The regression.** With selection reaching the last key and closure not, a halt left that key in
flight and closure refused to finish. Regression lens, item 1:

> **A halt can leave the highest task key in flight.** At a registry length of `4,294,967,296`, I
> verified that selection reaches key `4,294,967,295` while run closure stops at `4,294,967,294`. I
> also ran the coordinator on both revisions with the key ceiling scaled to `2`. When key `1`
> halted, the base interrupted key `0` and recorded `run_finished(Halted)`. The candidate had also
> dispatched key `2`. Closure interrupted only key `0`, left key `2` in flight, and refused to
> finish. The closure scan needs the shared `TaskKey::range`.

The lens cites the selector at `src/engine/topology/select.rs:474` and the closure scan at
`src/engine/topology/closure.rs:377`, both as of `db8f82c3` (the same line numbers at `b87a43ac`).
The frontier pass of the same head raised no finding on the range itself.

**Its evidence named a removed helper.** Frontier P3
`PR436-MUTATION-EVIDENCE-NAMES-REMOVED-HELPERS`, at `src/topology/registry.rs:25` as of `db8f82c3`
(its title and failure sequence):

> The validation cites mutations of round-one implementations

> Replace last_task_key and is_variant_line in round two -> retain validation that names mutations
> of those removed helpers -> the stated evidence cannot establish that the reviewed range and
> census fail under their corresponding regressions

The regression lens, on #436's body:

> Its mutation receipts name `last_task_key` and `is_variant_line`, both removed since round one.
> Those receipts need their original SHA or replacement evidence.

**What the change that takes this up should do, in addition to the section above.** Use one key
range for all three places, selection, admissibility and the closure scan, in the same change, so
that no key can be dispatched that closure does not see. Witness that with the scaled-ceiling halt
the lens ran: key `2` dispatched, key `1` halting, and closure interrupting every key in flight and
recording `run_finished(Halted)`. Take mutation evidence against the code as merged, not a helper an
earlier round removed. As this file already says, no accepted plan reaches the edge; r238 weighed
that when it closed #436 rather than widen its diff (`BRIEF.md:139`). #436's `ef743461` and
`db8f82c3` remain on the kept branch for reference; neither is on master.
