---
id: PR491-PROBE-SURROGATE-REFUSAL
severity: P2
disposition: deferred
category: correctness
pr: 491
reviewed_sha: 97c682703980f96b2f7791957b8334a487ee1a8e
location: src/capacity/protocol.rs:516
provenance: introduced_by_feature
first_bad:
guard: refusal order through all four public readers before protocol version 1 ships
---

## Failure sequence

#491's first review pair at `97c68270` raised this twice: the frontier lens as
PR491-PROBE-SURROGATE-REFUSAL and the regression lens as PR491-JSON-PROBE-REFUSAL-ORDER, both P2.
The lane's triage joined the two as its row G1
(`~/selfhost-capacity-protocol-20261208/evidence/triage-1/table.md:17`). Line numbers below are
master `0ba10538`'s, where #491 merged; the triage gives the same probes as
`src/capacity/protocol.rs:527` at the reviewed head.

1. A reader is given the literal line `{"protocol":2,"\uDEAD":null}`. The escape is a lone UTF-16
   surrogate: valid JSON string syntax, but it has no Rust text.
2. Each of the four public readers (`parse_request`, `parse_answer`, `parse_close`,
   `parse_close_answer`) calls `frame` first. Its version probe (`src/capacity/protocol.rs:516`)
   reads `VersionProbe` from the whole line, and serde_json decodes the unknown member's name as
   text to match it against the field names. The decode fails, and `frame` returns `unreadable`.
3. So all four readers return `unreadable`, although section 27's step 5 reads `protocol` alone and
   passes over the other members, which need only be JSON, and step 6 then requires
   `unsupported-version` carrying 2 (`design/27_design_capacity_protocol.md:23-24`, `:30`). The
   same escape in an ignored value, `{"protocol":2,"x":"\uDEAD"}`, does give `unsupported-version`
   carrying 2.
4. On `{"protocol":1,"type":"\uDEAD"}` the version probe passes. The second probe reads the type at
   line 524, into the `String` of `TypeProbe`; that decode fails too, so all four readers return
   `malformed`, where step 8 requires `unknown-type` (`design/27_design_capacity_protocol.md:25-26`):
   the value is a string, and it names no type any reader reads.

The doctests at lines 9 and 16 of `~/selfhost-capacity-protocol-20261208/work/triage1/probes-head.rs`
assert both wrong results in all four readers. They passed at `97c68270` (the triage row above), and
again, unedited, on master `0ba10538`
(`~/selfhost-pr491-followup-20261208/evidence/master-probes.log:7` and `:9`).

## What the change that takes this up should do

Read member names and the `type` string without requiring them to decode to Rust text. Skip unknown
members while still checking the line's JSON syntax, so step 5 keeps refusing bad JSON, trailing
text and a missing or repeated `protocol`. Recognize a well-formed `type` string that names no known
type as `unknown-type`. Test both lines in each of the four readers: the first gives
`unsupported-version` carrying 2, the second `unknown-type`. The guard is refusal order through all
four public readers before protocol version 1 ships (section 27, "Changing version 1",
`design/27_design_capacity_protocol.md:83`).

## At #497 (2026-12-09, ruling r258): what reading member names raw cost

#497, #491's follow-up, took this finding up as G1, beside #491's other deferred row, G2. Its repair
compared member names as decoded bytes, without requiring the decoded name to be valid Rust text,
first with the syntax check before the member reads and then, after a correction, with the member
reads first. At `e9bc19e0` a Unicode escape for the letter `p` was recognized in the spelling of
`protocol`: in that commit's test, all four readers reported `unsupported-version` carrying 2
(`docs/internals/capacity/protocol.md:398-402`, `src/capacity/protocol.rs:1536-1545`). Both orders
made a refused line allocate more than master does, so seven reverts under ruling r258 took the
repair out, and #497 merged at `0b6dac9a` carrying G2 alone. This file stays open at P2 under both
of its IDs.

Master `0ba10538`, where #491 merged, was the control for every measurement below, and `bb8d2116`
was the narrowed head, carrying G2 alone. Each figure is the largest single allocation, in bytes,
that a program observed at each of its two input sizes; the last row counts allocation calls. The
`PR497-` IDs are #497's names for these cases, not findings filed here.

| Case | Revision measured, probe order | Input | Master | Measured revision | `bb8d2116` |
| --- | --- | --- | --- | --- | --- |
| `PR497-DUPLICATE-PROTOCOL-NESTING-ALLOCATION` | `e6f17331`, syntax check first | repeated `protocol` with a nested value, depths 1 and 256 | 40, 40 | 40, 256 | 40, 40 |
| `PR497-DUPLICATE-PROTOCOL-PRESCAN` | `e6f17331`, syntax check first | repeated `protocol` with a nested value, depths 1 and 4096 | 40, 40 | 40, 4096 | 40, 40 |
| `PR497-CONTROL-NAME-NESTING-ALLOCATION` | `e9bc19e0`, member read first | raw control character in a member name before a nested value, depths 1 and 4096 | 40, 40 | 40, 4096 | 40, 40 |
| `PR497-SURROGATE-KEY-TRAILER-ALLOCATION` | `e9bc19e0`, member read first | escaped lone-surrogate name before trailing text, suffix lengths 1 and 8192 inside the escaped key, the single trailing `x` unchanged | 40, 40 | 40, 8195 | 40, 40 |
| `PR497-FAILED-MEMBER-RUNS-END` | `e9bc19e0`, member read first | work after a failed member read | 2 calls | 3 calls | 2 calls |

The control-name figures are that program's invalid-name lines; its valid-name lines measured 40 and
4096 bytes on master, `e9bc19e0` and `bb8d2116` alike. All seven archived programs, these five and
two from #497's first review pair, exited zero on the narrowed head and matched master's figures.

**Evidence.** The figures are those of the dated note
`~/selfhost-kit/evidence-unfiled/pr497-g1-raw-name-approach-20261209.md`. Its receipts are four
directories of `~/selfhost-pr491-followup-20261208/evidence/`: `pair2-allocation/` for the two
`e6f17331` programs, `corrections-allocation/` for the control-name comparison, `c3-allocation/` for
the trailer and failed-read programs, and `narrow-allocation/` for all seven on `bb8d2116`. The
corrections verdict on `e9bc19e0`, the independent regression read that raised the trailer and
failed-read cases, is https://github.com/sourcemaps/upstroke/pull/497#issuecomment-7557928969.

**Under r258 continuation 3 item 4**, which ordered the note
(`~/selfhost-rulings-20261113/r258-pr497-merge-decision/decision-c3.md:35-39`), the note says:

A fix that reads member names raw requires an approach ruling before any lane starts. That ruling
must settle what a refused line may cost.

For serde_json 1.0.151's name-reading choices, a name read as validated text or as unvalidated
decoded bytes with nothing between, the decision cites `de.rs` lines 2215–2224 and 2317–2322.
