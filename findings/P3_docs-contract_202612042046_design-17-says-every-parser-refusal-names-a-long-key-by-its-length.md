---
id: PR478-DESIGN-OVERSTATES-PARSER-REDACTION
severity: P3
disposition: deferred
category: docs-contract
pr: 478
reviewed_sha: 7ffc78c0dbc25bac9e8239f6c05ec2e6f8d33997
location: design/17_design_configuration_reference.md:263
provenance: fix_regression
first_bad: 7abe5230eaa6fab63fb06b452293b5bbebc59e8d
guard: the parser-refusal redactor change of ruling r206 Pin 6, which scopes the sentence or makes it true
---

# Design 17 says the parser's own refusals name a long key by its length; a refusal toml writes does not always

## Failure sequence

1. The design's rule for what a settings file refuses says a warning names a key past 64 characters
   "by its length alone, as `<redacted: N characters>`, as the parser's own refusals name it"
   (`design/17_design_configuration_reference.md:263`).
2. A refusal `toml` or serde writes does not pass through `bounded_name`; it passes through
   `redact_quoted`, which measures a name that holds a backtick in pieces
   (`docs/internals/config/read.md:314-317`; `PR478-BACKTICK-KEY-DISCLOSURE`).
3. A quoted 65-character key holding a backtick, repeated in `[budgets]`, is refused with the key
   whole, exit 1, so the parser's own refusal does not name it by its length.

Raised by all three lenses of #478's third review pair, at `7ffc78c0`, against #478's sentence
(first bad `7abe5230`). #478's ledger, merged with it as `d62550f1`, carries it `deferred`, under
ruling r207 (`~/selfhost-rulings-20261113/r207-pr478-merge-decision/decision.md:4-9`, its
exceptions, and lines 27 and 28, its first two points), exceptions (b) and (c): the lane's note
stands for this file until the next findings pull request. The note
(`~/selfhost-kit/evidence-unfiled/pr478-design-overstates-parser-redaction.md`) records the cases,
run with `upstroke capacity --windows`
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-cli-4/design-cases.sh`, with `SHA256SUMS`):
bt65, a quoted 65-character key holding a backtick repeated in `[budgets]`, exit 1 and the key
whole on `b70ebb32` and on `7ffc78c0` alike; q67, a quoted routing kind of 64 zeros and a space
given twice, `<redacted: 67 characters>` on both, the quotes counted.

## On master

At `d62550f1`, `design/17_design_configuration_reference.md:263` holds the sentence as #478 wrote
it, and `docs/internals/config/read.md:302-317` states the narrower truth: the messages the loader
formats name a key through `bounded_name`; a refusal `toml` or serde writes does not pass through
it.

## What the change that takes this up should do

Scope the sentence to the messages the loader formats through `bounded_name`, as
`docs/internals/config/read.md:302-317` does, or make it true by the redactor change
`PR478-BACKTICK-KEY-DISCLOSURE` records. Ruling r207 names that follow-up as the one that does
either.
