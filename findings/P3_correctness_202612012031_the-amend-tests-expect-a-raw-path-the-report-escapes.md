---
id: PR458-TEST-EXPECTED-PATH-CONTROLS
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: 9de2123df0648789c15a48fb2f02c1bbe2060645
location: src/amend.rs:648
provenance: introduced_by_feature
first_bad: 64b9a042ca10e0f24a88fc0c8622086e96cc3f7d
guard: a test-only pull request
---

# The amend tests expect a raw path the report escapes

## Failure sequence

1. `TMPDIR` holds a tab.
2. The dry run's report escapes it.
3. Three helpers that build the expected output interpolate the raw path.
4. Six of the seven amend tests fail.

Run by #458's lane on its head `9de2123d`: with a tab in `TMPDIR`, 6 failed and 1 passed
(`~/selfhost-amend-dryrun-20261130/evidence/triage-3/tmpdir-tab-head.log`); with a plain `TMPDIR`
all 7 passed (`tmpdir-plain-head.log`, with `SHA256SUMS`). Raised by #458's second review pair
(row H), `https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296273764` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296274200` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296274637` (regression lens).

## On master

At `ee38957d` the helpers are `expected` (`src/amend.rs:681`, the path at `:685`), `not_an_edit`
(`:703`, `:707`) and `expected_for` (`:730`, `:734`), each formatting `.display()` of a path.

## What the change that takes this up should do

Build the expected path the way the report does, through the same escaping, so that the tests pass
under any `TMPDIR`; with one run under a `TMPDIR` holding a tab. It is test code only.
