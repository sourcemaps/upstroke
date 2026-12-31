## 13. Documentation and observability

New or changed public items have their contract written down concisely beside the item in Rustdoc,
with `# Errors`, `# Panics` and `# Safety` where they apply. Keep inline comments brief and focused
on non-obvious invariants — `SAFETY:` obligations (§11), concurrency protocols (§10), and allowlist
placement markers. Doctests are documentation here: `cargo test --all-targets` does not run them,
so executable evidence lives in a unit or integration test that a named CI command runs.

A comment explains the code as it behaves now, with reasons that still hold. History — what the code
used to do, which change or review altered it — stays in Git. This narrows what §4 and this section
let a comment hold; it relaxes neither. An existing comment is brought to it when the code it
describes is materially touched (§1); doing so never removes a `SAFETY:` obligation, a concurrency
protocol or a marker that a test or gate reads.

Per-module mirrored notes under `docs/internals/` MUST NOT return:
`.github/scripts/test-docs-consistency.sh` C5 refuses any re-introduction of `docs/internals/` or
`//! Extended notes:` pointers. Do not duplicate source prose in a separate notes tree;
architectural and contract documentation lives in `DESIGN.md` / `design/`.

Process output is product surface. `println!` and `eprintln!` are denied (`clippy::print_stdout`,
`print_stderr`) outside the named output modules — the CLI binary (`src/main.rs`, crate-level
`#![expect]` for both), the terminal interaction module (`src/interaction.rs`, module-level
`#![expect]` for `print_stderr`), and examples (`examples/probe.rs`, crate-level `#![expect]` for
`print_stdout`).

A change to behaviour, configuration, events, persisted data, CLI output or a supported platform
updates the design (`design/`) and any user documentation in the same pull request. A code comment
or review note is never the only record of a contract.

Events and diagnostics make decisions reconstructable: they identify the operation and stable domain
ids, preserve causal errors, and distinguish retryable, parked, cancelled and terminal outcomes. They
never expose secrets. Logs are diagnostic evidence, not a second source of state.

Enforced by: the two print lints; `.github/scripts/test-docs-consistency.sh` (C5) for keeping
`docs/internals/` retired; review for the contracts themselves, what comments hold and
same-change documentation.
