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
