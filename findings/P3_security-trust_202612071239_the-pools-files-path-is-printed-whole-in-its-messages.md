---
id: PR485-POOL-NAME-REPEATED-IN-WARNING-PATH
severity: P3
disposition: deferred
category: security-trust
pr: 485
reviewed_sha: 2b7969194e3238630e1168415c7924f822a34c96
location: src/config/read.rs:241
provenance: pre_existing
first_bad: 35558b22b573d0caef342423ec71aa69403361fc
guard: a design decision on whether a path the operator passed is bounded in config messages, then the change that applies it, made alone as a security-trust change
---

# The pools file's path is printed whole in the messages about that file

## Failure sequence

1. The operator names the pools file on the command line, `--pools <path>`. The lane's triage names
   the file after a 70-character pool (70 `p`) or with 70 `z`
   (`~/selfhost-fix-pool-refusal-20261207/work/triage-1-cli.py`; every name synthetic).
2. `parse_pool` refuses a pool through `config_error` (`src/config/read.rs:125-126`; lines at
   `2b796919`, #485's head, throughout this list), an `UpstrokeError::Config` that holds the path.
   That error's text is `config error in {}: {message}` with `.path.display()` (`src/error.rs:115`,
   the same at `455eb422` and `486a43f5`), so the path is printed whole. The note records every
   refusal of the file as such an error, but a file that cannot be read, or is not UTF-8, fails as
   an `UpstrokeError::Io`, whose text `failed to read {}: {source}` prints the path whole too
   (`src/error.rs:97`, `src/config.rs:1089`, the same at `486a43f5`).
3. `parse_pool` warns of an unknown key with the pool's name bounded, `[pools.{shown}]` (`:135`,
   `:239`), followed by the path, whole: `path.display()` (`:241`).
4. So a file named after a 70-character pool prints those 70 characters in each such message, though
   the head names the pool `[pools.<redacted: 70 characters>]`.

## The run

The lane's triage ran `upstroke capacity [--windows] --config repo/repo.toml --pools machine/<file>`
at 11:27:49Z on 2026-12-07 with binaries it labels `master` and `head`; the lane's binaries are
`~/selfhost-fix-pool-refusal-20261207/bin/upstroke-master-455eb422` and
`~/selfhost-fix-pool-refusal-20261207/bin/upstroke-head-2b796919`
(`~/selfhost-fix-pool-refusal-20261207/evidence/triage-1-cli/`, with `SHA256SUMS`). It counts how
often the 70-character run appears in standard output and standard error together, how many of those
sit in the pools file's path, and whether the label reads `[pools.<redacted: 70 characters>]`.
Counts are plain, then with `--windows` (`summary.txt:2-7` for `455eb422`, `:9-14` for the head).

| case | `455eb422` | head `2b796919` |
|---|---|---|
| a 70-`p` pool with the unknown key `colour`, the file named after it | exit 0; 4 and 3, one in the path | exit 0; 3 and 2, one in the path; label redacted |
| the same pool and key in `pools.toml` | exit 0; 3 and 2, none in the path | exit 0; 2 and 1, none in the path; label redacted |
| a 70-`p` pool with no `agent`, the file named after it | exit 1; 2 and 2, one in the path | exit 1; 1 and 1, the one in the path |
| a 70-`p` pool with `reserve = "x"`, the file named after it | exit 1; 2 and 2, one in the path | exit 1; 1 and 1, the one in the path |
| pool `p` with no `agent`, the file named with 70 `z` | exit 1; 1 and 1, the one in the path | the same |
| a TOML syntax error, the file named with 70 `z` | exit 1; 1 and 1, the one in the path | the same |

The last two rows print the path whatever the pool's name, the last before any pool is read. In the
`pools.toml` row no run sits in the path; the note reads the head's 2 and 1 as the capacity report's
listing, which #485 keeps (`CHANGELOG.md:5-8` at `486a43f5`). Ruling r227: "F1 is master's own, and
the head does not worsen it."
(`~/selfhost-rulings-20261113/r227-pr485-merge-decision/decision.md:16`).

## On master

#485 merged at 12:20:49Z on 2026-12-07 as `486a43f5`, whose tree under `src` equals that of the
reviewed head `2b796919`, so the head's lines above are master's now (`src/config/read.rs:125-126`,
`:135`, `:237-241` at `486a43f5`). At `455eb422`, #485's base, the warning named the pool whole,
`in [pools.{name}] in {} (ignored)` (`:238`), and printed the path at `:240`. first_bad is
`35558b22` (2026-08-09), `src/config.rs:925-926` there, as the note gives it; `git log -S` at
`455eb422` for `in [pools.{name}] in {} (ignored)` gives `35558b22` and `c90cf0ca`, which split
`src/config.rs` into children (at `2b796919` it also gives `83aeb2c0`, #485's change to the bounded
name). #485's frontier and ledger cite the format line, `:239` at `2b796919`
(`~/selfhost-fix-pool-refusal-20261207/evidence/pr-body-r1b-2b79691-live.md:59`); this record's
location is the line that prints the path.

## The same class, filed on master

The path is the operator's own argument. The note places this in the class of
UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE, a value or a name the operator chose printed whole,
which is filed on master, at `486a43f5`, as
`findings/P3_security-trust_202612042046_config-values-and-pool-or-gate-names-print-whole-at-any-length.md`.
This record does not change that file: its rewrite, which r227 point 2 also owes
(`~/selfhost-rulings-20261113/r227-pr485-merge-decision/decision.md:25`), is r226 c1 step 7's and is
made apart from this record.

## What the change that takes this up should do

This is a `security-trust` id, filed and not fixed here (`findings/PROCESS.md:212` at `486a43f5`).
Decide whether a path the operator passed is bounded in config messages at all. If it is, bound it
where `UpstrokeError::Config` and `UpstrokeError::Io` format the path, and in each warning that
prints it, for each config file, not in `parse_pool`, in a change of its own.
