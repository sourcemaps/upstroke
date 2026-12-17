---
id: PR622-PASS-THROUGH-WRAPPERS-UNDERCUT-FORBID
severity: P2
disposition: accepted-risk
category: docs-contract
pr: 622
reviewed_sha: 892bf5727c0c8cfc0f38cfc4a9ff54e9085b8867
location: src/engine/tests.rs:65
provenance: introduced_by_feature
first_bad:
guard: future legacy-engine test de-allowlisting sweep (when `src/engine/tests.rs` retires `LEGACY-EFFECT` and migrates legacy tests off raw `std::fs`/`Command` helpers)
---

## Failure sequence

A contributor adds a filesystem write/delete, writable `File` handle, stdout write, `Command` spawn, or disallowed legacy engine call inside any of the 12 `src/engine/tests/*.rs` submodules carrying `#![forbid(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]` -> calls private `super::*` helpers (`fs_write`, `fs_remove_dir_all`, `fs_create_file`, `write_all_to`, `TestCommand::new(...).spawn()`, or legacy `run`/`resume` wrappers defined in `src/engine/tests.rs:69-308`) -> `cargo clippy --all-targets --all-features -- -D warnings` and `effects::tests::` pass with zero diagnostics -> the `#![forbid(...)]` header blocks only direct `std::fs`/`Command`/`Write` spellings while delegating `src/engine/tests.rs`'s frozen legacy allowance across the 12 child test files and leaving `effects/allowlist.toml:1553-1631` naming `src/engine/tests.rs` as the parent module.

## Why accepted-risk on PR #622

- No production trust boundary is affected (`docs-contract`, not `security-trust`): `mod tests;` in `src/engine/mod.rs:26-27` is private `#[cfg(test)]` and every helper wrapper in `src/engine/tests.rs:69-308` is private (`fn`/`struct`), so neither production code nor `engine::topology::*` can call them.
- `FROZEN_LEGACY_ALLOWLIST` prohibits expanding `effects/allowlist.toml` for mechanical test splits; centralizing private legacy-effect helpers in the already-allowlisted parent `src/engine/tests.rs` is the mechanical trade-off that reduces the 33,400-line monolith to 3,666 lines (`-89.0%`) without widening the frozen legacy allowlist.
- PR #622's title and Summary/Scope prose were updated to describe the 12 files accurately as private test submodules delegating legacy effects through `src/engine/tests.rs` helpers rather than claiming the split eliminates legacy effect usage.

## What the change that takes this up should do

When the legacy-engine test suite retires `LEGACY-EFFECT` or migrates tests onto effect-checked fixtures, remove the private pass-through helpers in `src/engine/tests.rs:69-308` (or scope them to test temp directories / narrow fixture operations) so the 12 `src/engine/tests/*.rs` submodules carry zero inherited legacy-effect surface.
