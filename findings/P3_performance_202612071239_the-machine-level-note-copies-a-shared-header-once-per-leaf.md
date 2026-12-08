---
id: PR484-MACHINE-NOTE-RECOPIES-SHARED-HEADER
severity: P3
disposition: deferred
category: performance
pr: 484
reviewed_sha: 35f54e29a5989fa8adaf1176927cc8f1dd8115e5
location: src/config/layers.rs:88
provenance: fix_regression
first_bad: 686259b0d91f85f5c5f77c17994b98c3a0663739
guard: the next change to how the machine-level note names a leaf, which carries each key's character count down collect and joins only a tail that fits
---

# The machine-level note copies a shared header once per leaf to measure it

## Failure sequence

1. A machine-level `upstroke.toml` holds one long table header, such as `[routing.<1,048,576 q>]`,
   with many scalar leaves the repository file does not set (the probe's form,
   `~/selfhost-fix-dotted-note-20261206/evidence/spec1-probe/spec1-probe.py`). `capacity` writes a
   note listing those leaves.
2. `supplied` (`src/config/layers.rs:58`; lines at `35f54e29` throughout this list) walks the
   machine table through `collect` (`:64`), which keeps the keys above each value on a stack and, at
   each leaf the repository leaves alone, pushes `named(keys)` (`:77`).
3. `named` (`:84`) bounds the first key alone (`:85`) and joins every key after it with dots before
   measuring the result as one name: `shown.push(bounded_name(&rest.join(".")));` (`:88`). Under the
   long header, each leaf's join copies the whole header into a new string, whose characters
   `bounded_name` counts to print a length marker. The joined string is a temporary, dropped at the
   end of that statement.
4. At `00a131a7`, master when #484 was reviewed, `collect` bounded each key once, before descending
   into its children (`let shown = bounded_name(key);`, `src/config/layers.rs:63` there), and built
   each path from the bounded prefix (`:64-68`), so the header was measured once.

## What the probe measured

The lane's SPEC-1 probe (`~/selfhost-fix-dotted-note-20261206/evidence/spec1-probe/`, with
`SHA256SUMS`) ran
`upstroke capacity --config <repository file> --pools <machine directory>/pools.toml` once per row,
with an empty repository file and an empty `pools.toml`, timing each run by wall clock
(`time.monotonic`) under a 300 s timeout. It read no memory figure. Every row exits 0. Its output
names the two builds only as `master` and `kit`; the lane's triage records the "Same debug build of
each tree" (`~/selfhost-fix-dotted-note-20261206/evidence/spec-pass-triage.md:15`), and the note
calls them master and the fix.

| header, characters | leaves | master | the fix | lines |
|---|---|---|---|---|
| 65 | 4,096 | 0.09 s | 0.10 s | `summary.txt:2`, `:7` |
| 65,536 | 4,096 | 0.10 s | 0.11 s | `summary.txt:3`, `:8` |
| 262,144 | 4,096 | 0.11 s | 0.14 s | `summary.txt:4`, `:9` |
| 1,048,576 | 4,096 | 0.17 s | 0.32 s | `summary.txt:5`, `:10` |
| 1,048,576 | 16,384 | 0.43 s | 1.07 s | `summary-large.txt:2`, `:5` |
| 1,048,576 | 65,536 | 1.57 s | 4.03 s | `summary-large.txt:3`, `:6` |

Each figure is one run. The note reads the cost as linear, about 2.5 times master's; the probe holds
one run per row, at four header lengths with 4,096 leaves and three leaf counts with a header of
1,048,576 characters. At 65,536 leaves the output line holding the note was 3,069,203 characters
long on master and 2,621,561 with the fix (the probe's `note bytes`, `summary-large.txt:3`, `:6`).
Ruling r224: "1.07 s against 0.43 s on a 1 MiB header is short of its aim, not a regression"
(`~/selfhost-rulings-20261113/r224-pr484-merge-decision/decision.md:17`).

## Raised and deferred

The frontier pass of #484's first review pair raised it, P3, with no witness, at `35f54e29` on
master `00a131a7`, as the note records
(`~/selfhost-kit/evidence-unfiled/pr484-machine-note-recopies-shared-header.md`). Ruling r223
deferred it and named the fix: "carry each key's character count down `collect`; join only a tail
that fits" (step 8, `~/selfhost-rulings-20261113/r223-pr484-round-one/decision.md:48`). #484's
ledger row reads `deferred`, `fix_regression`, `performance`, first_bad `686259b0`
(`~/selfhost-fix-dotted-note-20261206/evidence/pr-body-r2b-76a12a9-live.md:63`, the lane's copy of
the merged body); `git log -S` at `35f54e29` for the text of line 88 gives `686259b0` ("t-bound
attempt 1"). Ruling r224 sends this file to the next findings pull request (point 3,
`~/selfhost-rulings-20261113/r224-pr484-merge-decision/decision.md:25`).

## On master

#484 merged as `455eb422`. At `486a43f5` (#485 merged at 12:20:49Z on 2026-12-07),
`src/config/layers.rs` is the same file as at `35f54e29`: `named` at `:84-91`, the join at `:88`.
Its test `config::layers::tests::supplied_measures_the_path_past_its_section_as_one_name` (`:237`)
checks the note's text for dotted paths past their section.

## What the change that takes this up should do

Carry each key's decoded character count down `collect` beside the key stack, and let `named` join
only a tail whose counted length fits the bound of 64; a tail that does not fit is given by its
summed length, with no copy of the header. The note's text stays the same; only the work to produce
it changes. A test can pin the text for a header past 64 characters with many leaves, beside
`config::layers::tests::supplied_measures_the_path_past_its_section_as_one_name` (the note's change;
r223 step 8 names the same).
