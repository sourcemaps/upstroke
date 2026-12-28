# CLAUDE.md

Context for AI coding sessions working on this repository (`AGENTS.md` points here).

## What upstroke is

A headless Rust orchestration engine for AI coding agents (**conductor, not an instrument**). It
normalizes an annotated markdown plan into a dependency graph of typed tasks, dispatches official
coding-agent CLIs in isolated git worktrees, verifies via gates and independent review, escalates
up a model chain, and commits only what passes.

Binding invariants (`DESIGN.md` §4 / `design/04_design_invariants.md` — read before touching the
engine, event log, capacity, or questions):

- **Agents edit files; the engine owns git.** Agents never commit.
- **The engine never speaks HTTP.** Only `src/tracker.rs` (`upstroke capacity --refresh`) speaks
  HTTPS via a `curl` subprocess, and `run`/`resume` never call it.
- **Ground truth is the diff, not the transcript.**
- **Every state transition is an event.** State is derived solely by replaying `events.jsonl`.
- **Official CLIs only.** No ToS-violating proxies or undocumented endpoints.

## Authority & repo map

- `DESIGN.md` + `design/` — sole living product design (`§4` invariants, `§21` build order, `§25` export schema). Update in the same PR as behavioral changes.
- `CODING_STANDARDS.md` + `standards/` — Rust standards; `standards/SWEEP.md` holds the §6/§7 transitional activation rule.
- `MAINTAINING.md` — authoritative change lifecycle, review/triage policy, trust boundary, release contract.
- `CONTRIBUTING.md` — contributor rules and CLA.
- `findings/` — one file per open finding (`findings/README.md`, `findings/PROCESS.md`). Retired pre-2026-09-04 records live at `48f2af7a:reviews/FINDINGS.md`.
- `effects/` + `clippy.toml` — rustc-resolved effect denylist & allowlists (`src/effects/tests.rs`).
- `src/` — single Rust crate (see `src/lib.rs` for top-level modules). `docs/` is published via GitHub Pages.

## Gates & baseline

Run the nine CI gates (fmt, clippy, test, MSRV `1.85.0`, and the 5 `test-*.sh` gates under
`.github/scripts/`) from the repo root (use `upstroke-build cargo ...` on shared build boxes):

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo +1.85.0 check --locked --all-targets --all-features
bash .github/scripts/test-release-record.sh
bash .github/scripts/test-pr-policy.sh
bash .github/scripts/test-pr-ledger-evidence.sh
bash .github/scripts/test-docs-consistency.sh
bash .github/scripts/test-pr-ready-audit.sh
```

The full test command runs locally once per pull request, on the head that first goes to its final
review; the other eight, and the tests of the changed area, run before every push
(`MAINTAINING.md` step 3).

Edition 2024, MSRV `1.85.0` (there is **no** `rust-toolchain.toml`). Hard Rust rules enforced in
`Cargo.toml` `[lints]`, `clippy.toml`, and `src/effects/tests.rs`: `unwrap_used`, `expect_used`,
`panic`, `todo`, `unimplemented`, `dbg_macro`, `print_stdout`, `print_stderr`, `unsafe_op_in_unsafe_fn`,
and rustc-resolved effect/funnel boundaries. Remaining review-bound rules: binary-edge-only `anyhow`/
`clap`, no panicking `v[i]`/`&v[a..b]` indexing, deliberate `?`, and justified `Arc`/locks/clones
(`standards/SWEEP.md`).

## How a change lands & standing delegation

`MAINTAINING.md` steps 1–7 govern: draft PR early, branch prefix in `.github/scripts/validate-pr-branch.sh`,
conventional commit title + 6-section body checked by `.github/scripts/validate-pr-body.sh`, green
`upstroke-ci` + `upstroke-pr-policy`, frontier review (`scripts/lane.sh`), triage (`scripts/pr-ready-audit.sh`),
then enqueue.

Standing merge delegation (`MAINTAINING.md` step 7) reaches a PR **only** when nothing in its diff
can alter what a required check runs or how it judges (**first limb**: instruments vs subjects — a
change's own product regression test is a subject, while workflows, `.github/scripts/`, `scripts/`,
`Cargo.toml` `[lints]`, `clippy.toml`, `effects/`, `src/effects/`, and test-harness/gate-control
machinery are instruments) and nothing amends the delegation, review, or triage rules (**second
limb**: `MAINTAINING.md`, `CLAUDE.md`, `AGENTS.md`, `findings/PROCESS.md`). If a diff touches any
instrument or rule — or you cannot tell — leave the PR with the owner.

## Operational traps

- **Shared-box Cargo isolation:** Never run bare `cargo test` in parallel or share an unset
  `CARGO_TARGET_DIR` (`src/runner/container/fake.rs`, `R5-SEAMS-006` — concurrent bare runs remove
  each other's live Docker containers). Use `upstroke-build`.
- **Exit codes vs output:** `codex login status` prints "Not logged in" and exits **0**;
  `git rev-parse <bad>` echoes its argument to stdout. Use `git rev-parse --verify --quiet`.
- **Non-interactive shells skip `~/.bashrc`** (`case $- in *i*)`); source required setup above that guard.
- **Verify by hash, not line count**; diff dirty trees after a worker dies; verify persistence across reboots.
- **Doc-pinning tests:** `src/export.rs`, `src/capacity/`, and `.github/scripts/test-release-record.sh`
  pin exact sentences/JSON in `README.md`, `MAINTAINING.md`, `design/15_design_event_log_resume_run_layout.md`,
  `design/25_design_export_decisions_schema.md`, and `design/27_design_capacity_protocol.md`.
