---
id: PR483-KEY-LOOKUP-SCANS-PAST-WINDOW
severity: P3
disposition: deferred
category: performance
pr: 483
reviewed_sha: 516a308180bb2f7be72e977244383a8ecb5e2ba5
location: src/config/read.rs:467
provenance: introduced_by_feature
first_bad: cdf80e8ab6c730cc62c30e5eada0acd1cf0110fb
guard: the next change to key_at, which bounds its line to 1,025 bytes with get() before either search; the edge tests PR483-LOOKUP-CUTOFF-EDGE-UNTESTED asks for hold offsets 1,024 and 1,025
---

# The repeated-key lookup reads its whole line before its 1,024-byte cutoff

## Failure sequence

1. A repository file passed as `--config` holds `[t]`, then `k = 1`, then on line 3 a repeated `k`
   followed by 32 MiB of spaces and `= 2` (the long-line case of
   `~/selfhost-fix-redactor-20261205/work/scripts/cli-triage-2-scan.py`). The parser refuses the
   repeated key and names its table after it.
2. The run the refusal's reading inspects, `` k` in table `t ``, holds a backtick, so
   `duplicate_key_reading` does not return at its first test (`src/config/read.rs:418`; lines at
   `516a3081` throughout this list) and, the refusal not being about a header and its start not
   following a `{`, calls `key_at` (`:432`).
3. `key_at` takes the error's line with `lines().next()` (`:467`), which finds that line's end, past
   32 MiB. `match_indices('=')` (`:468`) then searches from the line's start for an `=`; the first
   lies past 32 MiB, and only then does `take_while` (`:469`) compare its offset with
   `LONGEST_KEY_SPELLING`, 1,024 (`:446`), and stop.
4. No `=` lies within 1,024 bytes, so `key_at` gives nothing and the refusal withholds the run,
   ``duplicate key `<redacted: 14 characters>` `` (`:408`). The lookup read the line twice, to its
   end and to its first `=`, where at most its first 1,025 bytes can hold an `=` it accepts.

## What was measured

`~/selfhost-fix-redactor-20261205/evidence/triage-2-cli/scan-timing.txt` holds three runs per file
and build of `upstroke capacity --config <file> --pools <empty file>`, each timed by wall clock
(`time.monotonic`) in the script above. Every run exits 1 with a refusal.

| file | head build `bb17633f` | build `d149ce04` | lines |
|---|---|---|---|
| the long-line case above | 0.414, 0.413 and 0.414 s; the run withheld | 0.405, 0.406 and 0.405 s; ``duplicate key `k` in table `t` `` | `scan-timing.txt:1-6` |
| the same, with `k = 2 #` and 32 MiB of `x` on line 3 and no later `=` | 1.191, 1.192 and 1.196 s; the key named | 1.188, 1.191 and 1.187 s; the key named | `:7-12` |

The two builds differ in more than `key_at`. The head build, `bb17633f`, differs from `516a3081`
under `src` only by 33 added lines of `src/config/read.rs`'s tests. The other, `d149ce04` (the merge
of #480), has `src/config` and `src/config.rs` equal to those of `1ba1ca18`, #483's base, while 21
other files under `src` differ from that commit. So the gap between 0.413-0.414 s and 0.405-0.406 s
is not shown to be the lookup's, and no other line length was timed. Ruling r220 reads these rows as
"short of its aim, not a regression" (G2,
`~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:15`).

## On master

At `486a43f5` (#485 merged at 12:20:49Z on 2026-12-07), `key_at` is `src/config/read.rs:467-471`,
one line below its place at `516a3081`, with the same text: `lines().next()` at `:468`, the cutoff
at `:470`, `LONGEST_KEY_SPELLING` at `:447`. The internals note says "How far along its line
[`key_at`] looks for the `=` that ends a key: at most 1,024 bytes from the error's start"
(`docs/internals/config/read.md:358-359` at `486a43f5`); r220 records that it "reads as a scan
bound" (`~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:30`). #483's ledger gives
first_bad `cdf80e8a` (`~/selfhost-fix-redactor-20261205/evidence/pr-body-p2b-live.md:82`, the lane's
copy of the merged body); `git log -S` at `516a3081` for the `take_while` line, for `fn key_at` and
for `lines().next()?` each gives `cdf80e8a` ("upstroke: t-duplicates attempt 1").

## Raised by

The second and last review pair of #483, at `516a3081`: the frontier lens P3 and the regression lens
P3, `performance`, as the note records
(`~/selfhost-kit/evidence-unfiled/pr483-key-lookup-scans-past-window.md`). #483's ledger defers it:
"none in this diff: a production line; an unfiled note" (`:82` there). Ruling r220 passed it by name
(`no-file:PR483-KEY-LOOKUP-SCANS-PAST-WINDOW`,
`~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:8`) and sends the three #483
notes to the next findings pull request (point 2, `:26`). No follow-up pull request for #483 was
open at 12:27Z on 2026-12-07.

## What the change that takes this up should do

A production change to `key_at`: bound the line to 1,025 bytes with `get()`, on a character
boundary, before either search, so that an `=` at offset 1,024 stays eligible, and say in
`docs/internals/config/read.md` that the scan is bounded too (the note's change). The edge tests
PR483-LOOKUP-CUTOFF-EDGE-UNTESTED asks for guard it.
