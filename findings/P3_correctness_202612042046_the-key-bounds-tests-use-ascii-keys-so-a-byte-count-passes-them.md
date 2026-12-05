---
id: PR478-KEY-BOUND-TESTS-ACCEPT-BYTE-COUNTS
severity: P3
disposition: deferred
category: correctness
pr: 478
reviewed_sha: 7ffc78c0dbc25bac9e8239f6c05ec2e6f8d33997
location: src/config/read.rs:410
provenance: fix_regression
first_bad: 8c7bf955e67378397a701d8ea7915a9abca27f54
guard: the parser-refusal redactor follow-up of ruling r207 point 2, with a multibyte key on each side of the bound in test code
---

# The key bound's tests use ASCII keys, so a byte count in place of a character count passes them

## Failure sequence

1. `bounded_name` counts characters (`name.chars().count()`, `src/config/read.rs:410`), as #478's
   notes say.
2. Every test of the bound uses ASCII keys, where a byte is a character.
3. With the count changed to bytes (`name.len()`), the 137 library tests the `config::` filter
   selects still pass, 4441 filtered out, so a multibyte key of 64 characters or fewer could be
   redacted and none of those 137 would fail.

Raised by #478's third review pair, at `7ffc78c0` (the adversarial lens, P3 `correctness`), as a
gap in #478's tests (first bad `8c7bf955`). #478's ledger, merged with it as `d62550f1`, carries it
`deferred`, under ruling r207 (`~/selfhost-rulings-20261113/r207-pr478-merge-decision/decision.md:4-9`,
its exceptions, and lines 27 and 28, its first two points), exceptions (b) to (d). The lane's
mutation (`~/selfhost-fix-unknown-key-20261204/cases/triage-3.json`, case t3-bytes-head):
`name.chars().count()` made `name.len()`, `config::` 137 passed, 0 failed
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-t3/t3-bytes-head.log:148`).

## What the change that takes this up should do

In test code only: a multibyte key on each side of the bound, one of 64 characters but more than
64 bytes named whole, and one of 65 characters redacted, so that the byte-count mutation fails.
Ruling r207 puts this test in the parser-refusal redactor's follow-up.
