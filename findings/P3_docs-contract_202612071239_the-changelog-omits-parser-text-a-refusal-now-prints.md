---
id: PR483-SCOPE-OMITS-NEWLY-PRINTED-TABLE-PATH
severity: P3
disposition: deferred
category: docs-contract
pr: 483
reviewed_sha: 516a308180bb2f7be72e977244383a8ecb5e2ba5
location: CHANGELOG.md:5
provenance: introduced_by_feature
first_bad: 6d8bae068a9ac7b02db9e83aa521d2d9d3dc750f
guard: a clause in the CHANGELOG entry of pull request 483 saying that a table path of at most 16 characters after a repeated key, and the parser's own words after a repeated root key or a dotted key, are now printed
---

# The CHANGELOG does not say which parser text a refusal now prints

## Failure sequence

1. #483 measures each name a TOML refusal holds as a whole. Its CHANGELOG entry (`CHANGELOG.md:5-13`
   at `516a3081`) gives the bounds on unknown, repeated and dotted keys and on unknown variants,
   says the names a refusal lists as expected are printed whole, and gives the 16-character bound on
   a table path the parser names (`:9-10`).
2. Five refusals print text on the head build that the other build gave by its length
   (`~/selfhost-fix-redactor-20261205/evidence/triage-2-cli/results.txt`). The head build,
   `bb17633f`, differs from `516a3081` under `src` only in `src/config/read.rs`'s tests; the other,
   `d149ce04`, has the `src/config` of #483's base `1ba1ca18`:

| case | head build | other build | lines |
|---|---|---|---|
| a pool `blue` repeating the three-character key `` k`' `` | ``duplicate key `k`'` in table `pools.blue` `` | ``duplicate key `k`'<redacted: 23 characters> `` | `:24`, `:55` |
| a pool `blue` repeating the key `` n`' `` | ``duplicate key `n`'` in table `pools.blue` `` | ``duplicate key `n`'<redacted: 23 characters> `` | `:27`, `:58` |
| a 67-character key holding a backtick, repeated under `[pools.dev]` | ``duplicate key `<redacted: 67 characters>` in table `pools.dev` `` | ``duplicate key `<redacted: 65 characters>`'<redacted: 22 characters> `` | `:30`, `:61` |
| a root key `` a`b `` repeated | ``duplicate key `a`b` in document root `` | ``duplicate key `a`b`<redacted: 17 characters> `` | `:11`, `:42` |
| under `[t]`, a dotted key that extends the integer key `` a`b `` | ``dotted key `a`b` attempted to extend non-table type (integer) `` | ``dotted key `a`b`<redacted: 45 characters> `` | `:14`, `:45` |

Each exits 1. The head prints a table path of at most 16 characters (`pools.blue`, `pools.dev`) or
the parser's own words (`in document root`, `attempted to extend non-table type (integer)`), each
within its bound. The entry gives the bound but does not say that this text is now printed.

## The narrower ids this record names

The frontier lens's PR483-SHORT-TABLE-PATH-OMITTED-FROM-SCOPE and the regression lens's
PR483-SCOPE-OMITS-RESTORED-TABLE-PATH asked for #483's Scope alone. #483's ledger records both as
`fixed`, `documented` (`~/selfhost-fix-redactor-20261205/evidence/pr-body-p2b-live.md:79-80`): the
Scope's list of text printed where master hid it names "a table path of at most 16 characters after
a repeated key (`pools.blue`)" (`:10`). Neither is filed apart. This record, the adversarial lens's,
asks for the CHANGELOG clause that the Scope's fix did not carry.

## On master

At `486a43f5` (#485 merged at 12:20:49Z on 2026-12-07) #483's entry is `CHANGELOG.md:15-23`, below
the entries of #485 and #484, in the same words as at `516a3081`; the bound is at `:19-20`.
`git blame` at `516a3081` gives the entry's lines 5-8 to `6d8bae06` and lines 9-13 to `516a3081`;
#483's ledger gives first_bad `6d8bae06`
(`~/selfhost-fix-redactor-20261205/evidence/pr-body-p2b-live.md:81`). Ruling r220:
"`CHANGELOG.md:9-10` already gives the 16 bound; the owed clause says it is newly printed." (G1,
`~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:17`).

## What the change that takes this up should do

A documentation change to #483's CHANGELOG entry, and no code change: a clause saying that a table
path within 16 characters, and the parser's own words after a repeated root key or a dotted key, are
now printed (the note's change). Ruling r220 sends it to one follow-up pull request with the other
two #483 records (point 2, `~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:26`).
