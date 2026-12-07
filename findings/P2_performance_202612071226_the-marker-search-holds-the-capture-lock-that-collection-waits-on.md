---
id: PR481-MARKER-SCAN-BLOCKS-COLLECTION
severity: P2
disposition: deferred
category: performance
pr: 481
reviewed_sha: 0758ef83b1efc191aa9bd20daa87abe38700c900
location: src/agent/proc/drain.rs:156
provenance: introduced_by_feature
first_bad: 85b8429728957be7360e4fe9fb787dbc584bc70a
guard: the change that next edits holds_marker_line in src/agent/proc/drain.rs or sets a longer marker, with a drain test of a long marker against a long line of near matches whose work grows no faster than the line
---

# The marker search runs under the capture lock, so collection can wait for it

## Failure sequence

Raised by #481's first pair of reviews at `0758ef83`, by the frontier and the regression lens alike,
P2 `performance`; the regression lens says "By inspection". Not reproduced: neither lens saved a
witness, and the lane driver's note says so
(`~/selfhost-kit/evidence-unfiled/owed-pr481-marker-scan-blocks-collection.md`). r214 merged #481 at
`d0445f9f` with this finding `deferred` and its record owed
(`~/selfhost-rulings-20261113/r214-pr481-merge-decision/decision.md:6`, `:30`).

1. A runner call carries an input marker. At `0758ef83`, the stdout drain takes the capture mutex
   for each read (`src/agent/proc/drain.rs:242`), appends the bytes it keeps, and, still holding the
   guard, calls `holds_marker_line` (`:250-251`).
2. `holds_marker_line` (`:147`) walks each line feed in the bytes just kept and, for each completed
   line, compares the marker at each offset of the line in turn until one matches:
   `line.windows(marker.len()).any(|window| window == marker)` (`:156`).
3. The only check on a marker, `src/agent/proc.rs:212` (the same line at `0758ef83` and at
   `455eb422`), refuses one that is empty or holds a line feed (the message at `:216`); that check
   sets no bound on its length.
4. On a timeout the supervisor ends the child (`src/agent/proc.rs:367-376` at `455eb422`, the file
   being the same at `0758ef83`) and collects each stream with the kill grace (`:440-441`, `:455`).
   Collection, `collect_with_wait` (`src/agent/proc/drain.rs:328` at `0758ef83`), takes the capture
   mutex at each pass of its loop (`:336-341`) before it compares the time spent with its grace
   (`:342`).

The frontier lens puts the search's worst case at up to (n − m + 1) × m byte comparisons for a line
of n bytes and a marker of m, and says that if the request times out during that scan, the
supervisor can kill the child and then block on the same mutex before it can check the collection
grace (`~/selfhost-capacity-codex-20261204/pr3a/evidence/review-frontier-0758ef8.md` line 3, SHA-256
`f419c227c6617172c6e18af554b9068a68fcb42de533242839f4c424ef6c0a28`). Its finding's failure sequence,
line 42 there:

> A long permitted marker has many near matches in one retained line -> the drain compares
> overlapping windows under the capture mutex -> the request times out -> collection waits for the
> entire scan before checking its grace.

The regression lens gives the same finding at the same line, by inspection, as order n × m
comparisons "in one critical section"
(`~/selfhost-capacity-codex-20261204/pr3a/evidence/review-regression-0758ef8.md` line 9, SHA-256
`cf833965c140252a41565d5ab40031ace7af2d261133786791ef662e291a54ec`). No run measured a scan or a
collection's wait.

## On master

- `src/agent/proc/drain.rs` is the same at `d0445f9f`, at `a0a1aa91` (#481's merge) and at
  `455eb422`. Against `0758ef83` it lost five comment lines above `holds_marker_line`, so at
  `455eb422` the function is at `:142`, the search at `:151`, the lock at `:237`, the call at
  `:245-246`, `collect_with_wait` at `:323`, its loop's lock at `:331-336` and its grace check at
  `:337`.
- When r214 ruled, nothing set a marker
  (`~/selfhost-rulings-20261113/r214-pr481-merge-decision/decision.md:6`). At `455eb422` the Codex
  window reader sets one: `src/tracker/windows.rs:550` passes
  `RunnerCall::default().holding_input_until(marker)`, `:577` gives `Some(codex::MARKER)`, and
  `src/tracker/windows/codex.rs:29` defines `MARKER` as the 28 bytes `"id":"upstroke-windows-read"`.
  The note's line "3b's marker is a read id of a few bytes" was written before that marker was set.
- This record ran nothing at `455eb422`: whether a scan with that marker delays collection is not
  established.

## What the change that takes this up should do

As the reviews and the note ask: a drain test of a long marker against a long line of near matches,
whose work grows no faster than the line (a linear-time matcher, or bounded work per read), and
collection that checks its grace without waiting for a scan. Keep the marker's contract at
`src/agent/proc.rs:212` and what ends the hold: a complete, line-feed-ended line inside the kept
bytes that holds the marker.
