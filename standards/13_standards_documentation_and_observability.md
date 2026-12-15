## 13. Documentation and observability

New or changed public items have their contract written down concisely beside the item in Rustdoc,
with `# Errors`, `# Panics` and `# Safety` where they apply. Keep inline comments brief and focused
on non-obvious invariants — `SAFETY:` obligations (§11), concurrency protocols (§10), and allowlist
placement markers. Doctests are documentation here: `cargo test --all-targets` does not run them,
so executable evidence lives in a unit or integration test that a named CI command runs.

Per-module mirrored notes under `docs/internals/` were retired on 2026-12-15 (the historical essays
remain in git history; `.github/scripts/test-docs-consistency.sh` C5 refuses any re-introduction of
`docs/internals/` or `//! Extended notes:` pointers). Do not duplicate source prose in a separate
notes tree; architectural and contract documentation lives in `DESIGN.md` / `design/`.

Process output is product surface. `println!` and `eprintln!` are denied (`clippy::print_stdout`,
`print_stderr`) outside the named output modules — the CLI binary and the terminal interaction
module — each of which carries a crate-level `#![expect]` stating its contract; examples carry the
same expectation.

A change to behaviour, configuration, events, persisted data, CLI output or a supported platform
updates the design (`design/`) and any user documentation in the same pull request. A code comment
or review note is never the only record of a contract.

Events and diagnostics make decisions reconstructable: they identify the operation and stable domain
ids, preserve causal errors, and distinguish retryable, parked, cancelled and terminal outcomes. They
never expose secrets. Logs are diagnostic evidence, not a second source of state.

Enforced by: the two print lints; `.github/scripts/test-docs-consistency.sh` (C5) for keeping
`docs/internals/` retired; review for the contracts themselves and same-change documentation.
