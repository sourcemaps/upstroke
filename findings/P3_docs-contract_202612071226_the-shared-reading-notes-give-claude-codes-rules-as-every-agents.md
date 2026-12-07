---
id: PR482-SHARED-NOTES-ASSUME-CLAUDE
severity: P3
disposition: deferred
category: docs-contract
pr: 482
reviewed_sha: 82d79b56772678dabaf55bee74f077e91d18413f
location: docs/internals/tracker/windows.md:69
provenance: introduced_by_feature
first_bad: bc6121a68573bfd0dfef5e302b09411443a50a34
guard: a documentation change to docs/internals/tracker/windows.md that gives its as_of, model-list and percentage rules as Claude Code's and points Codex readers to docs/internals/tracker/windows/codex.md
---

# The shared Reading notes give Claude Code's rules as every agent's

## Failure sequence

Raised by #482's second pair at `82d79b56`: by the regression lens as
`PR482-SHARED-NOTES-ASSUME-CLAUDE` (P3), and, of the percentage rule alone, by the frontier lens as
`PR482-SHARED-NOTES-CODEX-PERCENT` (P3). This file records both ids; the narrower
`PR482-SHARED-NOTES-CODEX-PERCENT` has no file of its own. r218 merged #482 with them `deferred` and
their record owed (`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`), and
passed `witnessed:PR482-SHARED-NOTES-CODEX-PERCENT` (`:8`).

1. At `a0a1aa91`, before #482, the reader asked Claude Code alone
   (`docs/internals/tracker/windows.md:303` there: "Claude Code only"). `bc6121a6`
   (c3b-notes-windows) made the page the notes of a reader of Claude Code and Codex (`:339` at
   `82d79b56`: "Claude Code and Codex only"), and kept three rules the page gave when the reader
   asked Claude Code alone, found at `a0a1aa91` at `:68`, `:78` and `:331`. `first_bad` is
   `bc6121a6`, found with `git log -S 'Claude Code and Codex only'` over `a0a1aa91..82d79b56`.
2. `docs/internals/tracker/windows.md:69-70` at `82d79b56`: a `Reading` holds "`as_of`, the one time
   the answer carries". A Codex reading's `as_of` is null: `src/tracker/windows.rs:616` sets
   `as_of: None`, and the notes themselves say a Codex answer "carries no time" (`:394-395`).
3. `docs/internals/tracker/windows.md:80`: the model windows are `Unreadable` when "the answer gave
   something other than a list". For Codex, `docs/internals/tracker/windows/codex.md:125-130`, rule
   (g), reads them from `result.rateLimitsByLimitId`: `absent` for a member absent, `null` or `{}`,
   or holding one object bucket whose `normalModelSlug` is absent or `null`; `unreadable` otherwise.
4. `docs/internals/tracker/windows.md:375`: "`100.00000000000000001` reads as 100." For Codex,
   `docs/internals/tracker/windows/codex.md:117-118`, rule (e): `usedPercent` "must be a JSON
   integer from 0 to 100", and "Otherwise the window is `unreadable`".

These lines are the same at `455eb422`.

## Witness

The lane driver's case `~/selfhost-capacity-codex-20261204/pr3b/cases/triage-pair2-hand.sh` (SHA-256
`f2a6963d9efd4828d1a18c7d12b4e7656ac8ab85fb612998f2c52762ab65a9e1`) ran on 2026-12-06 from 07:01:24Z
to 07:02:40Z, with stubs alone on `PATH`, against binaries built at `82d79b56` and at `a0a1aa91`
(#482's base, then master). Its outputs are under
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand`; that directory's `SHA256SUMS`
was checked again for this record, and all 25 files read OK.

- `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G6a-codex-percent-head.log`
  (SHA-256 `a368bd09787cb1cb25b5385ea725f394fcff8aa65aafe16ad64ed1774af0ad63`), head `82d79b56`, one
  five-hour window and one bucket whose `normalModelSlug` is `null`: line 1, `usedPercent` spelled
  `100`, `100 read 100 absent`; line 2, spelled `100.00000000000000001`,
  `100.00000000000000001 unreadable None absent`.
- `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G6b-assume-claude-head.log`
  (SHA-256 `37a05eb573732c646077715ba1c4648a8ae477989e3f9469f4892d02c98df09d`), head, one reply with
  the five-hour `usedPercent` `100.00000000000000001`, the week at 37 and one bucket whose
  `normalModelSlug` is `null`: line 1, the state, `as_of`, `age_seconds` and `model_windows`,
  `read None None absent`; line 2, the five-hour window `unreadable` and the week `read` at 37.
- `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G6b-assume-claude-master.log`
  (SHA-256 `577d2f41ffca4131870d3eff24fbcd97fd575daa27401b7ac4c9ad4c5ed52fed`), base `a0a1aa91`:
  `not-asked None None None`; the base has no Codex reader.

The regression lens's finding,
`~/selfhost-capacity-codex-20261204/pr3b/evidence/review-regression-82d79b5.md` (SHA-256
`5910f6c399d1f7556624aa5a131ad8675f00c572719405d66e9805e3e5682e56`), line 3, begins:

> The shared `Reading` notes still describe `as_of` as a time every answer carries, classify
> non-list model data as `unreadable`, and say `100.00000000000000001` reads as 100.

The frontier lens's, `~/selfhost-capacity-codex-20261204/pr3b/evidence/review-frontier-82d79b5.md`
(SHA-256 `d02ce97385966bbe46b789d7c59e7cfa461f4568d0f6335bb94d66bba703939a`), line 72, of the
percentage alone:

> A Codex window supplies 100.00000000000000001 -> the integer check rejects the floating-point
> representation -> the document reports unreadable where the shared notes predict 100.

## What the change that takes this up should do

Change `docs/internals/tracker/windows.md` (`:69-70`, `:80` and `:375` at `455eb422`) so that the
three rules are given as Claude Code's, and point Codex readers to
`docs/internals/tracker/windows/codex.md`'s rule (e), the integer percentage, and rule (g), the
bucket. No code change.
