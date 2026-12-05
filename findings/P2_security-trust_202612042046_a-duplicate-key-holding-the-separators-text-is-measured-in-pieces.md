---
id: PR478-DUPLICATE-KEY-BOUNDARY-OVERLAP
severity: P2
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: 2b7c603e5918911855ed7d6d9a7098c03129590f
location: src/config/read.rs:376
provenance: pre_existing
first_bad: 99fcb43808a8413fc0600690952a8910106cb127
guard: "the parser-refusal redactor change of ruling r206 Pin 6: an approach ruling, a spec pass, then the key taken from the error's span in the file; made alone, as a security-trust fix"
---

# A duplicate key holding part of the table separator is measured in pieces and can print whole

## Failure sequence

1. A table repeats a key of more than 64 characters whose text holds a backtick and then part of
   the duplicate-key refusal's separator, the words " in table ".
2. `toml` refuses the file: "duplicate key", the key between backticks, and for a table
   "in table" and the table's path between backticks; for an inline table, the key alone. A
   backtick inside the key is not escaped.
3. The parser's closing backtick completes the separator the key began. `redact_quoted` measures
   the prefix before the key's own backtick alone, and the rest of the key is copied as message
   text (`src/config/read.rs:354`).
4. Each piece fits its bound, and a key past 64 characters reaches the terminal whole; the
   command exits 1.

Raised by #478's second review pair, at `2b7c603e`, as a source finding that the merge base
permits too. #478's ledger, merged with it as `d62550f1`, carries it `deferred`, `pre_existing`,
under ruling r206 (`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`). Pair 2
also raised three ids against that round's change to this redactor
(`PR478-INLINE-DUPLICATE-KEY-DISCLOSURE`, `PR478-PARTIAL-SEPARATOR-TRUNCATES-DUPLICATE-KEY`,
`PR478-DUPLICATE-HEADER-EXPOSES-TABLE-NAME`); r206 withdrew the change, and the ledger carries
those three `fixed`.

The lane's note (`~/selfhost-kit/evidence-unfiled/pr478-parser-refusal-redactor.md`) records
these cases, each run in `upstroke capacity`, plain and with `--windows`, with the same lines on
`b70ebb32` and on #478's head `7ffc78c0`
(`~/selfhost-fix-unknown-key-20261204/evidence/cli-as-ruled-4/compare.txt`):

| Case | Input | Result |
|---|---|---|
| f1b | an inline table repeating an 88-character key: 60 `e`, a backtick, the words " in table ", a backtick, 16 `f` | exit 1, the key whole |
| a1 | `[pools.p]` repeating a 71-character key: 60 `i`, a backtick, and the words " in table " with the trailing space | exit 1, the key whole |
| a1i | the same partial separator after 60 `j`, in an inline table | exit 1, the key whole |
| f2p | a repeated pool header whose name is 24 `g`: `toml` names the pool in the key's place and `pools` as the table | exit 1, the name whole: 24 characters, under the key bound, but a table's name read as a key |

## On master

`src/config/read.rs` at `d62550f1`: "duplicate key " is one of the leads after which `slot`
(line 384) bounds a backticked run at 64 (line 327); `redact_quoted` (line 340) ends a backticked
run at the next backtick (line 354) and measures each run alone (line 370). Nothing tells where a
name that holds a backtick ends, nor a key from a table path.

## What the change that takes this up should do

The same change as `PR478-BACKTICK-KEY-DISCLOSURE`: take the key from the error's span in
the file, bound that, and print the message with the key replaced, after the approach ruling and
spec pass ruling r206 asks for; a `security-trust` fix, made alone. Cases f1b, a1 and a1i name
the key by its length alone, and f2p's table name is not measured as a key.
