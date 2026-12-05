---
id: PR478-POOL-REFUSAL-PRINTS-TABLE-NAME
severity: P2
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: 2b7c603e5918911855ed7d6d9a7098c03129590f
location: src/config/read.rs:138
provenance: pre_existing
first_bad: 35558b22b573d0caef342423ec71aa69403361fc
guard: the change that decides, with UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE, whether a name the operator chose is bounded; made alone, as a security-trust fix
---

# Two pool refusals print the pool's name whole at any length

## Failure sequence

1. The pools file holds a pool whose name is 70 characters, and the pool has no `agent`, or one of
   its fields has the wrong type.
2. `parse_pool` refuses it with the pool's name as written: `[pools.<name>] has no` and the field
   (`src/config/read.rs:158`), or `[pools.<name>]:`, `toml`'s message for the field, then the
   expected fields (line 138). The name is added after the parser's message is sanitized
   (line 136).
3. `upstroke capacity` exits 1 and prints the 70 characters whole.

Raised by #478's second review pair, at `2b7c603e` (the adversarial lens, P2
`security-trust`). #478's ledger, merged with it as `d62550f1`, carries it `deferred`,
`pre_existing`, as master's own behaviour under ruling r206
(`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`). The lane's note
(`~/selfhost-kit/evidence-unfiled/unknown-key-fix-values-and-names-printed-whole.md`, its section
"Added 2026-12-04") records cases a3 and a3t exiting 1 with the name whole on `b70ebb32`, on
pair 1's head `5a8280a0`, on `2b7c603e` and on #478's head `7ffc78c0` alike
(`~/selfhost-fix-unknown-key-20261204/evidence/cli-as-ruled-4/compare.txt`; the cases are
`~/selfhost-fix-unknown-key-20261204/evidence/triage-cli-3/triage-3.py`). Both sites
predate #478, which bounds keys only.

## On master

`src/config/read.rs` at `d62550f1`: the type refusal formats `[pools.{name}]: {e}` (line 138)
after `toml_error_message` has sanitized `toml`'s text (line 136), and the missing-agent refusal
formats `[pools.{name}] has no` and the field (line 158). `docs/internals/config/read.md:319`: a
pool's or a gate's name is not a key `bounded_name` names.
`UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE` records the same name, whole, in warnings and in
the capacity listing.

## What the change that takes this up should do

Decide, with `UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE`, whether a name the operator chose
is bounded. If it is, name the pool in both refusals as `<redacted: N characters>` past the bound,
with a test that a 70-character pool name is not printed whole when the pool has no `agent` or a
field of the wrong type. A `security-trust` change, made alone (`findings/PROCESS.md:212`).
