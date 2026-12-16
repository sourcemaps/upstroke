---
id: SCHEMA-UPGRADE-RULE-UNDER-TEST-IS-NOT-THE-ONE-THAT-RUNS
severity: P3
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 5bd9f5dd5a691af03b9b6d0c88d87aa43e36bc07
location: src/topology/schema.rs:141
provenance: pre_existing
first_bad:
guard: the next change to the event-schema ceiling or to which schema upgrades a log may record
---

# The schema-upgrade rule the tests pin is not the one that runs

## Failure sequence

1. `check_upgrade_transition` (`src/topology/schema.rs:141-149`) states which `run_schema_upgraded`
   transitions are admissible. It refuses an upgrade to the topology schema or beyond as
   `NoUpgradePath`, and one that does not raise the schema as `NotAnUpgrade`. Its test module
   (from `src/topology/schema.rs:213`) pins both, including a sweep of every `from` in 0–5 against
   every `to` in 0–6 (`:542-552`).
2. No production code calls it. Inside the crate its only callers are in that test module, and
   `NoUpgradePath` and `NotAnUpgrade` are constructed nowhere else, so neither refusal can reach
   an operator.
3. The check that does run is inline in `ensure_supported_schema` (`src/events/mod.rs:1206-1229`).
   It refuses a transition whose `from` is not the current schema or whose `to` does not raise it,
   and then a log whose effective schema passes `SCHEMA_VERSION` as "written by a newer upstroke".
   An upgrade to schema 4 is refused with that message, not as `NoUpgradePath`.
4. The ceiling both rules turn on, 3, is defined three times: `LATEST_LEGACY_SCHEMA`
   (`src/topology/schema.rs:8`), `SCHEMA_VERSION` (`src/events/mod.rs:25`) and
   `LAST_SEQUENTIAL_SCHEMA` (`src/config.rs:294`).

Both rules refuse the same transitions today where `from` is the log's current schema; one whose
`from` is not, only the inline rule refuses (`src/events/mod.rs:1210`), since
`check_upgrade_transition` is not given the current schema. They also differ in the refusal an
operator sees, and the sweep exercises `check_upgrade_transition` alone: the inline rule's tests go
through replay (`src/events/mod.rs:2189`, `:2228`).

**How each step is known.**

- **Read:** each step, from the code at `5bd9f5dd`, not run. Step 2 is a search of `src/` for the
  function and the two variants.
- **Not established:** whether a library consumer calls `check_upgrade_transition`. It is `pub` in
  the library (`src/lib.rs:27`, `src/topology/mod.rs:17`).
- **Found by** the divisi leaf inventory of 2026-12-01 (lab note
  `proposals/2026-12-01-divisi-leaf-inventory.md`, §3 row V6).

## Why P3 correctness

Nothing is admitted or refused wrongly today. The risk is that a change to which upgrades are
admissible is made in the tested function, passes its tests, and changes nothing that runs.

## What the change that takes this up should do

- One upgrade rule, the one the tests exercise, called by `ensure_supported_schema`, which keeps
  its check that `from` is the log's current schema (`src/events/mod.rs:1210`); or the unused
  function removed and its tests moved onto the inline rule.
- One definition of the legacy ceiling, read by all three places.
