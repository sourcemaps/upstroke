---
id: PR465-FIFO-TEST-ACCEPTS-A-SINGLE-READ
severity: P3
disposition: deferred
category: correctness
pr: 465
reviewed_sha: afe16804d4f6620802082d36d1d2660aeca59677
location: src/amend.rs:1179
provenance: introduced_by_feature
first_bad: de97e008ecde81c11c581457fd3f98bff68a7415
guard: the test-only change that puts the fixture's second edit past the first read buffer
---

# The fifo test passes a reader that stops after one read

## Failure sequence

1. Both of the fifo test's edits fit in one write and one read buffer.
2. A reader that stops after its first 8 KiB fill passes the test.
3. A longer piped edit could lose its later sections unseen.

Reproduced by #465's lane on its head `afe16804` with mutants in a scratch worktree: a reader that
takes one 8 KiB fill passes with the fixture as checked in (exit 0) and fails with 16 KiB of line
feeds before the second edit (exit 101); the head's reader passes with that padding (exit 0)
(`~/selfhost-amend-fixes-20261201/evidence/triage-2/single-read/`, `v1` to `v3`, with `SHA256SUMS`).
Raised by #465's second review pair,
`https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301007` (frontier) and
`https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301729` (regression lens).

## On master

`src/amend.rs` is the same at `ee38957d` as at `afe16804`: the writer writes
`[RETITLED_PARSER, REACCEPTED_LEXER].concat()` in one call (`:1177-1180`, the fixture at `:1179`).

## What the change that takes this up should do

Place the second edit past the first read buffer, so that a reader that stops after one fill fails
the test, and keep the test's other assertions as they are. It is test code only.
