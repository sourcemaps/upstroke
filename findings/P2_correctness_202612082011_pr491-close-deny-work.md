---
id: PR491-CLOSE-DENY-WORK
severity: P2
disposition: deferred
category: correctness
pr: 491
reviewed_sha: 97c682703980f96b2f7791957b8334a487ee1a8e
location: src/capacity/protocol.rs:501
provenance: introduced_by_feature
first_bad:
guard: the close-answer reader and writer before protocol version 1 ships
---

## Failure sequence

The regression lens of #491's first review pair at `97c68270` raised this as PR491-CLOSE-DENY-WORK,
P2, and the lane's triage kept it as its row G2
(`~/selfhost-capacity-protocol-20261208/evidence/triage-1/table.md:18`). Line numbers below are
master `0ba10538`'s, where #491 merged; the triage gives the same arm as
`src/capacity/protocol.rs:508` at the reviewed head.

1. A caller reads the answer to its close with `parse_close_answer`, and the line is a well-formed
   deny whose `work` is the token `w-1`:
   `{"protocol":1,"type":"deny","work":"w-1","reason":"unknown-grant","at":"1970-01-01T00:00:00Z","as_of":null}`.
2. The reader's `deny` arm reads it as the same `RawDeny` a request's answer uses and returns
   `CloseAnswer::Deny` (`src/capacity/protocol.rs:499-501`), whose `Deny` holds `work` as an
   `Option<Token>` (`:198-199`). Nothing checks that `work` is null.
3. The line is accepted as `Ok(CloseAnswer::Deny(_))`, and `CloseAnswer::render` writes it back
   through `Deny::line` with `"work":"w-1"` retained (`:274-281`, `:312-320`). Section 27's deny
   row requires `work` to be null for a deny answering a close
   (`design/27_design_capacity_protocol.md:41`), so the reader accepts, and the writer emits, a
   close answer the protocol does not allow.

The doctest at line 23 of `~/selfhost-capacity-protocol-20261208/work/triage1/probes-head.rs`
asserts that this line reads as `Ok(CloseAnswer::Deny(_))`. It passed at `97c68270` (the triage row
above), and again, unedited, on master `0ba10538`
(`~/selfhost-pr491-followup-20261208/evidence/master-probes.log:6`).

## What the change that takes this up should do

Refuse that line as `malformed` in the close-answer reader. Represent a close deny so that its
writer can only emit `"work":null`. Exercise the null round trip through the close-answer reader and
writer, and the refusal of a non-null `work`. The guard is the close-answer reader and writer before
protocol version 1 ships (section 27, "Changing version 1",
`design/27_design_capacity_protocol.md:83`).
