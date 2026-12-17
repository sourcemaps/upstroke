---
id: CFG-REGIONS-DROPS-UNATTRIBUTED-CHILD-AND-FILE-GUARDS
severity: P2
disposition: deferred
category: correctness
pr: 622
reviewed_sha: 33d1a2714822c8ad4ebfec660129b1fad708942e
location: src/effects/tests/cfg.rs:627
provenance: pre_existing
first_bad: 647a70b3481671275537b3511f635fee01bccda2
guard: cfg_regions_propagates_inherited_guards_through_unattributed_child_modules
---

## Failure sequence

`cfg_regions()` in `src/effects/tests/cfg.rs:455-530` calls `scan_file()` in Pass 1 to discover child module declarations, and `scan_file()` (`src/effects/tests/cfg.rs:627-656`) only pushes to `declarations` inside `if !pending.is_empty()` without tracking enclosing inline modules -> any external `mod child;` without its own outer `#[cfg(...)]` (including children under a `#[cfg(test)]` parent like `src/effects/tests.rs` or inside an inline guarded module like `#[cfg(test)] pub(crate) mod test_support { pub(crate) mod readiness; }` in `src/agent/proc.rs` or `#[cfg(unix)] mod cleanup { mod scopes; }` in `src/rundir.rs`) drops its parent's inherited file/module guard -> inner `#[cfg(...)]` attributes in the child are misclassified without the ancestor guard (e.g., `#[cfg(unix)]` resolves as non-test `unix` instead of `all(test, unix)`, and `#[cfg(windows)]` inside an unattributed child of a `#[cfg(unix)]` module fails to resolve as uncompilable `all(unix, windows)`).

In addition, Pass 2 of `scan_file()` only emits `CfgSite` entries for explicit `#[cfg(...)]` attributes written inside the file and never emits a file-level gate when `file_guard` is `Some(...)`, and `CfgPred::conjunction()` does not flatten/deduplicate nested `All` predicates (so a `#[cfg(test)]` child of a `#[cfg(test)]` parent produces `all(all(test, test), ...)` instead of `all(test, ...)`) -> whole-file test modules without inner `#[cfg(...)]` attributes (or with nested `all(all(test, test), ...)`) are omitted from `under_a_file_guard` in `src/effects/tests/ci_workflow.rs:1184-1196` -> once PR #622 raises `WHOLE_FILE_TEST_MODULES.len()` from 165 to 177 past the accidental inline-test slack (~174), `every_platform_this_crate_configures_for_has_a_clippy_gate_the_aggregate_requires` fails on all 3 OSes in the `master` merge queue (`only 174 file(s) carry a 'test' guard the census resolved ... resolves 177 whole-file test modules on its own`).

## What the change that takes this up should do

1. Record every external `mod child;` declaration (including unattributed ones, visibility-qualified `pub(...) mod child;`, and declarations nested inside inline `mod ... { ... }` scopes) in `scan_file()`, tracking enclosing `inline_path` and local guard scopes (`inner_scopes` + `item_scopes` + `pending`), and resolve candidate paths through `module_dir(path)` + `inline_path`.
2. Check for module declaration cycles deterministically (`declaration_cycle`) and duplicate declarations targeting the same file, flatten and deduplicate `CfgPred::conjunction`, and propagate `guards[parent]` through unattributed child edges to fixed point.
3. Emit a file-level `CfgForm::Gate` `CfgSite` (at line 1 with `written: ""`) whenever `file_guard` is `Some(guard)`, and in `every_platform_this_crate_configures_for_has_a_clippy_gate_the_aggregate_requires` keep the existing count assertion while additionally verifying every `WHOLE_FILE_TEST_MODULES` path receives a resolved file-level `test` guard.
4. Add unit regression tests proving inherited `test` propagation (with and without inner `#[cfg(...)]`), uncompilable `all(unix, windows)` detection through an unattributed child of a `#[cfg(unix)]` parent, inline-module inherited child guards, and `under_a_file_guard` accounting for files with no inner `#[cfg(...)]`.
