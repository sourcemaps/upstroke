---
id: EXPORT-SETTLEMENT-RULE-IS-WEAKER-THAN-THE-EVENT-LOGS
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 5bd9f5dd5a691af03b9b6d0c88d87aa43e36bc07
location: src/export.rs:771
provenance: pre_existing
first_bad:
guard: the next change to the attempt-settlement rule in either `src/events/mod.rs` or `src/export.rs`
---

# `export-decisions` checks a settlement by a weaker rule than the event log's

## Failure sequence

1. Two functions decide whether an attempt's settlement (its ladder transition and its parking)
   is consistent with its failure. They are `valid_attempt_decision` (`src/events/mod.rs:1644`)
   and, in `export-decisions`' sequential path, `validate_settlement` (`src/export.rs:728`).
2. The event log's rule refuses:
   - any transition on a `NeedsHuman` failure (`src/events/mod.rs:1660-1667`);
   - a `Retry` or `Escalate` on an outage failure, which may only `Defer` or park on an `Unblock`
     question (`:1680-1688`);
   - any decision on a `Declined` or `Interrupted` failure (`:1689-1694`).
3. Export's transition check accepts a `Retry` or `Escalate` for any failure at all
   (`src/export.rs:771-777`), so it admits the first two of those shapes, and a `Retry` or
   `Escalate` on a `Declined` failure. An `Interrupted` failure it refuses by the event's kind:
   an `attempt_finished` carrying one is refused (`src/export.rs:826-833`), and an
   `attempt_interrupted` carries no transition (`src/export.rs:688-703`).
4. On a settlement recorded while the log is at schema 3, export never decides alone. It calls
   `ensure_supported_schema` first (`src/export.rs:160`), and that function applies the event
   log's rule to every `attempt_finished` recorded at schema 3 (`src/events/mod.rs:1354-1365`),
   so a settlement the stricter rule refuses fails there.
5. On a settlement recorded while the log is at schema 1 or 2, even one an upgrade to 3 follows,
   `ensure_supported_schema` skips the check (`src/events/mod.rs:1239-1241`), since it reads the
   schema in force at each event (`:1232-1238`), and export still validates each settlement
   (`src/export.rs:278`). There, export's rule is the
   only one applied.

**How each step is known.**

- **Read:** each step, from the code at `5bd9f5dd`, not run.
- **Not established:** that a settlement recorded at schema 1 or 2 can carry an atomic transition
  the two rules would decide differently. If it cannot, export's rule never decides anything the
  stricter one has not
  already decided, and this record is only a duplicated rule kept weaker than its twin.
- **Found by** the divisi leaf inventory of 2026-12-01 (lab note
  `proposals/2026-12-01-divisi-leaf-inventory.md`, §3 row V4). The outage predicate the two rules
  share is itself written three times (`src/ladder.rs:131`, `src/events/mod.rs:1656`,
  `src/export.rs:764`).

## Why P3 correctness

No observed or constructed log is decided wrongly. The risk is the next edit: a change to one
copy that the other does not get, read by a reviewer as the rule.

## What the change that takes this up should do

- One settlement-validity rule, applied by both the event log and `export-decisions`, or export's
  copy made to refuse what the event log refuses, with a test of each shape in step 2.
- Whatever schema 1 and 2 logs are meant to admit is stated where the rule lives, since that is
  where the two copies can disagree.
