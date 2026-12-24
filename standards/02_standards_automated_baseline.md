## 2. Automated baseline

Every change MUST pass the nine local baseline commands from the repository root (CI enforces the
same nine gates — formatting and the five Bash gates in `lint` on Linux, and Clippy, MSRV, and the
compiled `--all-targets --all-features` test targets via build-once `cargo-nextest` archives with
one process per test across Linux, macOS, and Windows — while the local command runs the suite in
libtest):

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

The full test command MUST pass locally once per pull request, on the head that first goes to its
final review. The other eight, and the tests of the changed area, MUST pass before every push. A
head that moves after the local full run relies on CI's full matrix and the merge queue
(`MAINTAINING.md` step 3).

CI splits the nine across jobs on every push to `master`, every merge-queue entry, and every
full-matrix pull request: `classify` inspects the diff first; `lint` runs rustfmt, Clippy
and the five Bash gates; `build-tests-linux`, `build-tests-macos`, and `build-tests-windows`
compile `--all-targets --all-features` once per OS into a `cargo-nextest` archive and capture
that platform's host acceptance and container capability records; `test-linux` runs the prebuilt
Linux archive in four partitions, `test (ubuntu-latest, k of 4)`, `test-macos` runs the prebuilt
macOS archive in eight partitions, `test (macos-latest, k of 8)`, each under 20 minutes, and
`test-windows-hosted` runs the prebuilt Windows archive on `windows-latest` in sixteen partitions,
`test (windows-latest, k of 16)`, each under 25 minutes with a 107-test floor
(`16 * 107 = 1,712 >= 1,700`, `MAINTAINING.md` step 3); `msrv` runs
the locked check for each of the three targets, each
checked natively on its own platform; `lint (windows)` runs Clippy natively and builds every
target as the hosted Windows compile witness; `lint (macos)` runs Clippy on Linux for
`aarch64-apple-darwin`. On a pull request touching exclusively allowlisted docs,
finding records, or policy/shell-gate scripts (`classify` emits `findings_only`),
`findings-gates` runs all five Bash gates in place of the Rust/OS matrix while the merge queue still
runs every native job (`MAINTAINING.md`, Repository rules). `upstroke-ci` aggregates every leg and
is the required context. The
`--locked` MSRV check is what proves the floor against the dependency set a release ships.
`test-release-record.sh` needs `jq` and `python3`. `test-pr-policy.sh` only works from the root.

Edition 2024, MSRV 1.85.0; code and dependencies stay compatible with both the MSRV and current
stable. A green baseline is necessary, not sufficient: nothing past this section is checked by a
compiler.

Lints:

- Lint levels are repository policy and live only in `Cargo.toml`'s `[lints]` tables. A crate-root
  `#![allow]` or `#![deny]` does not change policy.
- Fix warnings at their cause. A suppression is as narrow as practical and says why. Prefer
  `#[expect(lint, reason = "…")]`, which retires itself when its cause goes; it only works on a leg
  that compiles the region and promotes warnings to errors (§11).
- Enable a new lint in the commit that makes the tree clean under it, and only if the lint exists
  on the MSRV. Never enable `pedantic`, `nursery` or `restriction` wholesale. Do not rewrite clear
  code to satisfy a stylistic lint; configure or narrowly suppress it.
- `clippy.toml`'s `disallowed-*` denylist is effect-funnel enforcement (§3), not style. A denied
  path enforces nothing unless a Clippy leg compiles the platform where it exists; the resolution
  census in `src/effects/tests.rs` checks every entry against a linked probe and carries an injected
  misspelt control. A per-site `#[expect]` of a governed lint may stand below module level only in
  a file whose `effects/allowlist.toml` row records the lint and the exact annotation count.

Enforced by: the nine commands; `[lints]`; `clippy.toml` with the effects census.
