---
id: PR478-BACKTICK-KEY-DISCLOSURE
severity: P2
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: 5a8280a01ac33787c76d90d8781477f00c4e8f02
location: src/config/read.rs:354
provenance: pre_existing
first_bad: 99fcb43808a8413fc0600690952a8910106cb127
guard: "the parser-refusal redactor change of ruling r206 Pin 6: an approach ruling, a spec pass, then the key taken from the error's span in the file; made alone, as a security-trust fix"
---

# A parser refusal prints a key past 64 characters whole when the key holds a backtick

## Failure sequence

1. A settings file holds a quoted key of more than 64 characters with a backtick inside it: an
   unknown key in `[budgets]`, or a key repeated in a pool.
2. `toml` or serde refuses the file. Its message encloses the decoded key in backticks and does
   not escape the backtick inside it.
3. The loader passes the message through `redact_quoted` (`src/config/read.rs:340`), which ends a
   backticked run at the next backtick (line 354) and measures each run alone (line 370).
   The key is measured in two pieces, each of 64 characters or fewer, and both are kept.
4. The refusal names the whole key, and the command exits 1.

Raised by #478's first review pair, at `5a8280a0`, twice: the frontier as
`PR478-BACKTICK-KEY-DISCLOSURE`, and the other lens as `PR478-TOML-DELIMITER-EXPOSES-UNKNOWN-KEY`
(the `deny_unknown_fields` refusal writes an over-limit quoted key holding a backtick between
backticks unescaped; `redact_quoted` ends the run at the inner backtick and copies the rest
unmeasured). The two are one defect, and this file records both ids under the first. #478's
ledger, merged with it as `d62550f1`, carries it `deferred`, `pre_existing`, each row under
ruling r206 (`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`), which withdrew
the round that changed this redactor: a refusal `toml` or serde writes prints on #478's head as
on its base `b70ebb32`.

The lane's note (`~/selfhost-kit/evidence-unfiled/pr478-parser-refusal-redactor.md`) records the
case of both rows: a quoted 65-character key, 32 `a`, a backtick and 32 `b`, in `[budgets]` and
as a duplicate pool key, printed whole, exit 1, on `b70ebb32` and on #478's head `7ffc78c0`
alike, in `upstroke capacity`, plain and with `--windows`
(`~/selfhost-fix-unknown-key-20261204/evidence/cli-as-ruled-4/compare.txt`; the cases are
`~/selfhost-fix-unknown-key-20261204/evidence/triage-cli-3/triage-3.py`). The note also records
that a pasted key with no backtick and no separator text is bounded at 64 in these refusals
already.

## On master

`src/config/read.rs` at `d62550f1`: `redact_quoted` (line 340) reads each quoted run up to the
next quote of the same kind (line 354) and counts its characters alone (line 370). `slot`
(line 384) gives a backticked run after a name lead such as "unknown field " or "duplicate key "
the bound of 64 (lines 321 and 323 to 329) and any other backticked run the bound of 16 (line 319).
A backticked name has no escape, so a run never holds a backtick.
`docs/internals/config/read.md:314-317` states the limit: a refusal `toml` or serde writes does
not pass through `bounded_name`, and a name that holds a backtick is measured in pieces.

## What the change that takes this up should do

Take the key from the error's span in the file (`toml::de::Error::span`, the bytes the parser
points at), not from the message text; bound that, and print the message with the key replaced.
Ruling r206 puts an approach ruling first (which errors carry a span that covers the key alone,
inline tables and repeated headers included), then a spec pass, before any run. It is a
`security-trust` fix, made alone (`findings/PROCESS.md:212`), and it closes both ids: a
65-character key holding a backtick, unknown in `[budgets]` or repeated in a pool, is named by
its length alone.
