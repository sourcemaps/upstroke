---
id: AMEND-FIFO-TEST-UNREACHABLE-WITHOUT-EXPECT
severity: P3
disposition: deferred
category: correctness
pr: 472
reviewed_sha: 3701c457ba69890f17804bc1fe03f1b637ab62a2
location: src/amend.rs:1503
provenance: fix_regression
first_bad: ea4e90b98d3b979ed48cd153101841c9f98b19e7
guard: the next change to the amend module, which replaces the fifo test's unreachable with a panic or gives it the per-site expect with a reason
---

# The amend fifo test ends in an unreachable with no per-site expect

## Failure sequence

1. `amend::tests::an_edit_file_piped_through_a_fifo_is_read_to_its_end` (`src/amend.rs:1453`, inside
   `mod tests` from `src/amend.rs:488`) waits for the dry run's reply and its writer. It leaves the
   loop only by `break` once both have finished, or by a failing `assert!` at its deadline
   (`src/amend.rs:1550-1557`).
2. After the loop it binds the reply with `let ... else`, and the `else` arm is
   `unreachable!("the wait ends only once the dry run has answered")` (`src/amend.rs:1558-1560`),
   with no per-site `#[expect(clippy::unreachable, reason = ...)]`.
3. `standards/07_standards_errors_and_panics.md:50-54` denies `unreachable!` in tests, like
   `.unwrap()`: Clippy has no `allow-unreachable-in-tests`, and a test that needs one carries the
   per-site `#[expect]` with a `reason`.
4. No behaviour depends on the arm, which cannot be reached; the defect is the breach of the
   standard. The note records that no lint catches it yet; the `[lints.clippy]` table of
   `Cargo.toml` (`Cargo.toml:117-125`) does not name `clippy::unreachable`.

Ruling r195 found it in its read of #472's delta `d24a9067` to `3701c457`, excepted it by name
for #472's merge, graded it P3 and ordered it filed after the merge, naming its fix
(`~/selfhost-rulings-20261113/r195-pr472-merge-decision/decision.md`, exception 3 and operator
point 4; its SHA-256 is recorded at `~/selfhost-fix465-20261202/evidence/r195-decision.sha256`, and
the delta's at `~/selfhost-fix465-20261202/evidence/delta-3/`). Commit `ea4e90b9`
(`upstroke: r2-fifo attempt 1`) added it, and #472 merged as `d3c3e44b` on 2026-12-02 (the note
`~/selfhost-kit/evidence-unfiled/amend-fifo-test-unreachable-without-expect.md`).

## On master

At `d62550f1` the arm is at `src/amend.rs:1559`; the note's line 1503 is its line at `3701c457`
and at `d3c3e44b`.

## What the change that takes this up should do

In the next change to `src/amend.rs`, make the arm a `panic!`, the carve-out `panic!` already has in
tests, or give it the per-site `#[expect(clippy::unreachable, reason = ...)]` the standard requires.
