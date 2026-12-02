---
id: PR458-EDIT-READER-COPIES-BODY-HINTS
severity: P3
disposition: deferred
category: performance
pr: 458
reviewed_sha: 9de2123df0648789c15a48fb2f02c1bbe2060645
location: src/plan/markdown.rs:112
provenance: pre_existing
first_bad:
guard: the next change to the edit reader or the assembler, which moves each owned hint into the list instead of copying it; no test pins the cost
---

# The edit reader copies each body hint it owns

## Failure sequence

1. A body hint is not among the `paths=` values.
2. The reader lends it to `push_unique`.
3. The helper allocates a second copy of a string the reader already owns.

Raised by #458's second review pair (row I),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296273764` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296274200` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7296274637` (regression lens);
read, not run. Master's plan assembler has the same loop and helper.

## On master

At `ee38957d`, `parse_edit_file` (`src/plan/markdown.rs:102`) loops `for hint in &hints` and calls
`push_unique(&mut path_hints, hint)` (`:114-116`); `push_unique` pushes `candidate.to_owned()`
(`src/plan/markdown/hints.rs:38-42`); the assembler's loop is the same
(`src/plan/markdown/assemble.rs:32-34`).

## What the change that takes this up should do

Move each owned hint into the list instead of copying it, in the edit reader and the assembler
alike. No test pins the cost.
