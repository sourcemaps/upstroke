---
id: PR458-UNICODE-LINE-SEPARATOR
severity: P3
disposition: deferred
category: correctness
pr: 458
reviewed_sha: ba9669fc4ecc3e41697ffb1ea719ffa35578d690
location: src/amend.rs:163
provenance: pre_existing
first_bad:
guard: a fix of its own in the line builder
---

# A Unicode line separator passes the terminal line builder

## Failure sequence

1. A section title holds U+2028, the line separator.
2. The dry run's problem line carries it.
3. The line builder escapes control characters only, and U+2028 is not one.
4. A reader that honours Unicode line breaks sees an extra line.

Witnessed by #458's lane on its head `ba9669fc`: the problem line carries U+2028 raw
(`~/selfhost-amend-dryrun-20261130/evidence/triage-1/cli/u2028-head.txt`, with `SHA256SUMS`).
Raised by #458's first review pair,
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588010` (frontier),
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294588621` (its JSON verdict) and
`https://github.com/sourcemaps/upstroke/pull/458#issuecomment-7294589097` (regression lens); #458's
ledger, merged with it as `39d97d6f`, carries it `deferred` as master's own: the line builder is
master's.

## On master

At `ee38957d`, `one_line` (`src/util/terminal.rs:11`) and `TerminalLines` (`:29`) escape what
`char::is_control` names (`:12`, `:19`); U+2028 and U+2029 are not control characters and pass as
they are.

## What the change that takes this up should do

Escape U+2028 and U+2029, and any other character a reader may take as a line break, in the line
builder; with a test of each.
