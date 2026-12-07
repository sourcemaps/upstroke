---
id: PR482-MARKER-STATUS-PRECEDENCE
severity: P2
disposition: deferred
category: docs-contract
pr: 482
reviewed_sha: 82d79b56772678dabaf55bee74f077e91d18413f
location: design/13_design_capacity_engine.md:31
provenance: introduced_by_feature
first_bad: 3676a90b10c336635eb46c9f382c188099a05c31
guard: a documentation change to design/13_design_capacity_engine.md:31, docs/internals/tracker/windows/codex.md:74 and docs/internals/tracker/windows.md:382-383, written from src/tracker/windows.rs:603 and src/agent/proc.rs:345
---

# The Codex marker paragraph gives two statuses without the checks that come before them

## Failure sequence

Raised by #482's second pair of reviews at `82d79b56`: by the frontier lens as
`PR482-MARKER-STATUS-PRECEDENCE` and by the regression lens as `PR482-CODEX-EXIT-PRECEDENCE`, each
P2, one finding. This file records both ids; `PR482-CODEX-EXIT-PRECEDENCE` has no file of its own.
r218 merged #482 at `82d79b56` with this finding `deferred` and its record owed
(`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`), and passed its audit line
`witnessed:PR482-MARKER-STATUS-PRECEDENCE` (`:8`).

1. At `82d79b56`, `design/13_design_capacity_engine.md:31` says: "An app server still running at the
   limit reads `cli-timed-out`, and one that ends with code 0 and no such line reads
   `cli-answer-unrecognised`." `docs/internals/tracker/windows/codex.md:74` holds the same sentence.
   Both lines are the same at `455eb422`.
2. `state_of` (`src/tracker/windows.rs:603` at `82d79b56`) returns `Reason::CliTimedOut` when the
   runner timed out (`:604-605`); else `Reason::CliOutputTooLarge` when the runner limited the
   output or standard output is longer than `MAX_BODY_BYTES` (`:607-608`), which is 1 MiB
   (`src/tracker/transport.rs:62`); else `Reason::CliFailed` when the code is not 0 (`:610-611`);
   and only then judges the output (`:613-614`). So an app server that ends before the deadline with
   code 0, no answer line and more than 1 MiB on standard output is not judged: it reads
   `cli-output-too-large`.
3. The runner's poll on Unix (`src/agent/proc.rs:343-404` at `82d79b56`) asks first whether the
   child has exited (`:345`), and if it has, ends with its code (`:346-354`). Only a child that has
   not exited is checked against the output limit (`:357`), the deadline (`:367`) and a stop
   (`:377`), before a sleep of 50 ms (`:388`). So an app server that ends after the 20 seconds, but
   before the poll next looks, is taken as ended, not timed out. The loop
   built for other platforms (`:405-437`) makes the same checks in the same order.
4. The shared notes already state the second case: `docs/internals/tracker/windows.md:379-380`, at
   `82d79b56` and at `455eb422`, say "a CLI that ends just after the deadline, before the runner's
   next check, reads as ended".

The `design/13` sentence repaired one an earlier review found wrong; r218 says it "has now been
found wrong twice" (`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:24`).
`first_bad` is `3676a90b` (r1-design-13), the commit that wrote the sentence as reviewed into
`design/13_design_capacity_engine.md`, found with `git log -S 'still running at the limit'` over
`a0a1aa91..82d79b56`; the same search gives `2d779e80` (r1-notes) for
`docs/internals/tracker/windows/codex.md`.

## Witness

The lane driver's case `~/selfhost-capacity-codex-20261204/pr3b/cases/triage-pair2-hand.sh` (SHA-256
`f2a6963d9efd4828d1a18c7d12b4e7656ac8ab85fb612998f2c52762ab65a9e1`) ran on 2026-12-06 from 07:01:24Z
to 07:02:40Z, with stubs alone on `PATH`, against binaries built at `82d79b56` and at `a0a1aa91`
(#482's base, then master). Its outputs are under
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand`; that directory's `SHA256SUMS`
was checked again for this record, and all 25 files read OK. Variant
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/variants/G1b-head.sh` ran the
head's binary on three Codex stubs; each sleeps, prints a reply file and exits 0. The logs:
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G1b-exit-precedence-head.log`
(SHA-256 `aa8f7ccc2e1e8f12ad7594de91634fef521a72066af03ad1394a256feb3ff66e`) and
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G1b-exit-precedence-master.log`
(SHA-256 `b95d1a1c5f72a39be0dcd968e4f81557cb9a6971013abdf0c02fe70e2097fc41`).

| case | the stub | head `82d79b56` | base `a0a1aa91` |
|---|---|---|---|
| small | replies `{}` at once | line 1: `unavailable`, `cli-answer-unrecognised`, after 0.078 s | `not-asked`, `no-window-reader-for-agent` |
| large | replies at once with one notification line holding 1,048,576 bytes of `x` | line 2: `unavailable`, `cli-output-too-large`, after 0.077 s | the same |
| late | sleeps 20.001 s, then replies with the answer, spelled with a space after `"id":` so that the marker misses it | line 3: `read`, the week at 37, after 20.048 s | the same |

The late case depends on the poll's timing. The same run's other fixture of it,
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/variants/G1a-head.sh`, gave
`cli-timed-out`
(`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G1a-marker-status-head.log`
line 3, SHA-256 `4e0ef62b753c9957b05eb1d7407cdc1fcbeee328c9799e01fad4f670b835ae2c`), where the
frontier reviewer's run gave `read`
(`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-table.md`, row G1). The regression
lens: "The late-exit outcome depends on poll timing."
(`~/selfhost-capacity-codex-20261204/pr3b/evidence/review-regression-82d79b5.md` (SHA-256
`5910f6c399d1f7556624aa5a131ad8675f00c572719405d66e9805e3e5682e56`), line 7). The frontier lens's
finding, `~/selfhost-capacity-codex-20261204/pr3b/evidence/review-frontier-82d79b5.md` (SHA-256
`d02ce97385966bbe46b789d7c59e7cfa461f4568d0f6335bb94d66bba703939a`), line 34:

> A child survives the deadline and exits before the next supervisor check -> its captured answer is
> judged and can yield figures. A child exits 0 with oversized notification output and no answer ->
> the size check returns cli-output-too-large before the judge runs.

## What the change that takes this up should do

Change the two sentences, `design/13_design_capacity_engine.md:31` and
`docs/internals/tracker/windows/codex.md:74`, and the clause of
`docs/internals/tracker/windows.md:382-383` that says an app server still running when the
20 seconds pass reads `cli-timed-out`, so that what they say follows these
two lines, read at `82d79b56` and the same at `455eb422`, as r218 asks
(`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:24`):

- `src/tracker/windows.rs:603`, `state_of`: `Reason::CliTimedOut` when the runner timed out
  (`:604-605`); then `Reason::CliOutputTooLarge` when the output was limited or standard output is
  longer than `MAX_BODY_BYTES` (`:607-608`); then `Reason::CliFailed` when the code is not 0
  (`:610-611`); only output that passes all three is judged (`:613-614`). The printed names are in
  the witness above.
- `src/agent/proc.rs:345`, the first check of each pass of the runner's poll on Unix: whether the
  child has exited. The deadline is checked only for a child that has not (`:356`, `:367`), so
  "still running at the limit" holds only of an app server still running when a pass looks after the
  limit.

The note (`~/selfhost-kit/evidence-unfiled/owed-pr482-marker-status-precedence.md`) asks the change
to give "the checks in the order the code makes them (output size, then the runner's exit or
deadline, then the judge)". `state_of` reads `timed_out` (`:604`) before the size (`:607`), and the
poll checks the output limit (`:357`) before the deadline (`:367`), so this record does not carry
that order. r218 says that all four of #482's deferred repairs are sentences in one design file and
two notes pages (`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`).
