---
id: PR101-CFG-ATTR-APPLIED-CFG-INVISIBLE-TO-THE-SCAN
severity: P2
disposition: deferred
category: correctness
pr: 101
reviewed_sha:
location: src/effects/module_scan.rs:220
provenance: pre_existing
first_bad:
guard: the slice that next widens scan_module_declarations in src/effects/module_scan.rs
---

## Failure sequence

At `3af9696`, `scan_module_declarations` (`src/effects.rs:2207`, now at `src/effects/module_scan.rs:220` delegating to `scan_modules` at `:226`) treated a `cfg_attr` as significant **only when its text contains `path`** — `"cfg_attr" if raw.contains("path") => pending_path = true,` at `3af9696` (`:2282`) — so `#[cfg_attr(all(), cfg(test))] mod hidden_tests;`, which rustc applies as `#[cfg(test)]` and compiles only under test, was read as an **unconditional** declaration and the file it names stayed in every census's domain as production. A fixture call in that file would then sit inside the production censuses, where it could mask the deletion of a real production call — the exact failure the skip sets exist to prevent. Note: `42c9bc4f` (2026-09-24) subsequently changed this mechanism; on HEAD, `src/effects/module_scan.rs:272-275` sets `pending_path` when `raw.contains("path")`, and `:276-318` expands `cfg_attr` via `applied_attributes` and pushes each generated `cfg` as a gate under its predicate (pinned for `#[cfg_attr(not(test), cfg(test))] mod x;` at `src/effects/tests/modules.rs:393`). Whether to retire this record is left to a separate triage decision outside the structural split of `src/effects.rs`.

## What the change that takes this up should do

Owner, as the ledger records it: the slice that next widens `scan_module_declarations` in `src/effects/module_scan.rs`.

Predates W1 by months; no W1 or W2 diff touches it. Widening the scan to **decide** `cfg_attr` predicates changes what every census in the crate scans, and a measurement change gets its own review. Originally recorded in the tree as a stated limit, with the measurement that established it, in `declared_whole_file_test_modules`' doc comment at `3af9696` (`src/effects.rs:2022-2039`; that function now lives at `src/effects/inventory.rs:537` and the doc comment was removed prior to the effects split) — so a repair must update any surviving limit note in the same change or leave a comment describing a hole the code no longer has. Full derivation, venue and required evidence: **§43**

Appended to `48f2af7a:reviews/FINDINGS.md` §2 by §43, the 2026-09-03 W1/W2 decomposition review, which recorded it as pre-existing: neither introduced nor activated by the diff in front of it. The row carried no severity label; **P2** here is this migration's judgement from the consequence described above, not the reviewer's own word.
