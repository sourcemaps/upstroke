---
id: PR483-LOOKUP-CUTOFF-EDGE-UNTESTED
severity: P3
disposition: deferred
category: correctness
pr: 483
reviewed_sha: 516a308180bb2f7be72e977244383a8ecb5e2ba5
location: src/config/read.rs:469
provenance: introduced_by_feature
first_bad: cdf80e8ab6c730cc62c30e5eada0acd1cf0110fb
guard: tests in config::read::tests for an equals sign 1,024 bytes past the error's start (named) and 1,025 (withheld), a repeated array header, and a repeated key indented 1,025 spaces
---

# No test holds the repeated-key lookup's 1,024-byte edge

## Failure sequence

1. `key_at` reads an `=` as a key's end only while
   `.take_while(|(end, _)| *end <= LONGEST_KEY_SPELLING)` holds (`src/config/read.rs:469`; lines at
   `516a3081` throughout this list), with the constant 1,024 (`:446`): an `=` 1,024 bytes past the
   error's start is read, and one 1,025 bytes past is not.
2. The lane's mutation changes `<=` to `<` there and nothing else
   (`~/selfhost-fix-redactor-20261205/evidence/triage-r2/f3-mutation-alone.diff`). On `516a3081`
   with it, `cargo-iso.sh test --locked --all-features --lib -- config::` passes all 147 tests it
   runs (`~/selfhost-fix-redactor-20261205/evidence/triage-r2/summary.txt:2`).
3. Two of those tests put a repeated key's `=` past both edges:
   `config::read::tests::a_run_that_fits_no_reading_or_two_is_withheld` (`:1405`), with a dotted key
   whose first part is 1,100 characters (`:1421`, `:1432`), and
   `config::read::tests::a_withheld_run_is_counted_in_characters` (`:1518`), with 1,100 spaces
   between the key and its `=` (`:1519`). The note names the second as the one far fixture.
4. The lane's test `config::read::tests::review_cutoff_edge`, kept in
   `~/selfhost-fix-redactor-20261205/cases/patches/triage2-tests.diff` and not on master, passes on
   `516a3081` (`summary.txt:6`) and fails under the mutation with "an `=` 1,024 bytes past the
   error's start is read" (`:7`). Through the command line, on the head build `bb17633f`, a repeated
   `k` in `[t]` with its `=` 1,024 bytes past the error's start is named,
   ``duplicate key `k` in table `t` ``, and with it 1,025 bytes past is withheld,
   ``duplicate key `<redacted: 14 characters>` ``
   (`~/selfhost-fix-redactor-20261205/evidence/triage-2-cli/results.txt:1-5`).
5. Ruling r220 reads the cutoff as bounding work, not disclosure: "The mutant withholds more, never
   less." (G3, `~/selfhost-rulings-20261113/r220-pr483-merge-decision/decision.md:16`).

## The two span findings this record names

#483's second and last review pair raised this id (frontier lens, P3, as the note records) and, the
note says, two span changes the file tests do not see, each with a mutation witness at `516a3081`.
#483's ledger records both as `fixed`, `documented`: its Risk line says a `toml` upgrade changing "a
repeated array header's or an indented key's span start, can pass" the file tests
(`~/selfhost-fix-redactor-20261205/evidence/pr-body-p2b-live.md:56`, `:85-86`). The note puts their
fixtures in this record; neither is filed apart.

- PR483-ARRAY-HEADER-SPAN-DRIFT-UNDETECTED: a span for `[[pools.dev]]` after `[pools.dev]` that
  starts one byte later (`~/selfhost-fix-redactor-20261205/evidence/triage-r2/r3-span-alone.diff`,
  in `toml_error_message`, `src/config/read.rs:291-293` at `516a3081`) leaves the 147 tests passing
  (`summary.txt:3`); the lane's `config::read::tests::review_array_header` fails under it with "an
  array header that repeats a table names it at its first byte" (`:8`). The head build's refusal
  reads "invalid table header", then ``duplicate key `dev` in table `pools` ``, at line 2, column 1
  (`results.txt:19-21`).
- PR483-INDENTED-DUPLICATE-SPAN-GUARD-GAP: a repeated key's span moved back over its line's
  indentation (`a2-span-alone.diff`) leaves the 147 tests passing (`summary.txt:4`); the lane's
  `config::read::tests::review_indented_duplicate` fails under it with "an indented repeated key is
  read from where the error starts" (`:9`). A repeated `k` indented 1,025 spaces gives
  ``duplicate key `k` in table `t` `` at line 3, column 1026 on the head build (`results.txt:7-8`).

## On master

At `486a43f5` (#485 merged at 12:20:49Z on 2026-12-07) the cutoff is `src/config/read.rs:470`, the
same text one line lower, and the two far tests are at `:1406` and `:1519`. `git grep` at `486a43f5`
finds under `src/config` no `repeat(1023)`, `repeat(1024)` or `repeat(1025)` and none of the lane's
three test names. #483's ledger defers the id as "test code (offsets 1,024 and 1,025)" and gives
first_bad `cdf80e8a` (`~/selfhost-fix-redactor-20261205/evidence/pr-body-p2b-live.md:83`);
`git log -S` at `516a3081` for the `take_while` line gives `cdf80e8a`.

## What the change that takes this up should do

A test-code change to the tests of `src/config/read.rs`, and no production change: a repeated key
with its `=` 1,024 bytes past the error's start (named) and 1,025 (withheld); `[pools.dev]` then
`[[pools.dev]]` (line 2, column 1, `dev` in table `pools`); a repeated key indented 1,025 spaces
(column 1026, `k` in table `t`). The lane's three tests in
`~/selfhost-fix-redactor-20261205/cases/patches/triage2-tests.diff` are one form of them. They
check each refusal's text, not how far `key_at` reads, so they do not guard the bounded scan
PR483-KEY-LOOKUP-SCANS-PAST-WINDOW asks for.
