---
id: UNKNOWN-KEY-FIX-VALUES-AND-NAMES-PRINTED-WHOLE
severity: P3
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: b70ebb328740a67d09abe73b2e15feecb0de4a0e
location: src/config/read.rs:261
provenance: pre_existing
first_bad:
guard: a design decision on whether values and names echoed by design are bounded, then the change that applies it; made alone, as a security-trust fix
---

# Config values and pool or gate names are printed whole at any length

## Failure sequence

1. A value or a name the operator wrote in the settings or the pools file holds a long secret
   pasted by mistake: a pool's name or its `agent`, a gate's `name`, `[engine] shell` or
   `[routing.strategy] mode`.
2. The loader formats each whole into a warning; the capacity listing also echoes a pool's name and
   agent and the strategy mode, on purpose.
3. `upstroke capacity` exits 0 and prints the value whole on standard output. Nothing redacts it.

Run by #478's lane on `b70ebb32` at 2026-12-04T06:38:39Z, with
`upstroke capacity --config repo.toml --pools pools.toml` and the repository's fake 65-character
credential as the value: every case exits 0 and prints it whole
(`~/selfhost-fix-unknown-key-20261204/evidence/names-master/`, with `SHA256SUMS`). Noted in
`~/selfhost-kit/evidence-unfiled/unknown-key-fix-values-and-names-printed-whole.md` as a
different flaw from `UNKNOWN-POOL-KEY-NAMED-WHOLE`, which #478 fixed: that one is an unknown key
named whole, this one a value or a name. It is not a row of #478's ledger; #478 bounds keys only.

## On master

The sites, re-read at `d62550f1` (the note cites `b70ebb32`'s lines):

| Case | Where | What prints it |
|---|---|---|
| a pool's name | every `[pools.{name}]` message in `src/config/read.rs`, line 238 among them | the unknown-key warning, and the capacity listing's pool lines |
| a pool's `agent` | `src/config/read.rs:262` | the no-adapter warning, and the listing's agent lines |
| a gate's `name` | `src/config/parse.rs:400`; lines 416, 432 and 444 read, not run | the `[[gates]]` entry's warning |
| `[engine] shell` | `src/config/parse.rs:545` | the unknown-shell warning |
| `[routing.strategy] mode` | `src/config.rs:939` | the unknown-mode warning, and the `strategy:` line |

Read, not run, by the lane: a pool's `kind` text (`src/config/read.rs:152`), a window's text
(line 164) and a `sources` entry (line 174), and a pin's `agent` (`src/config.rs:957`), are
formatted whole the same way. `docs/internals/config/read.md:319`: a value, and a pool's or a
gate's name, are not keys `bounded_name` names.

The note grades it P3 at most: unlike a key, each is a value or a name the operator chose, and
the listing echoes several on purpose; a credential lands there only by a paste into a value,
which the warnings and the listing above do not bound (`LONGEST_QUOTED_VALUE`,
`src/config/read.rs:319`, is
for a refusal's quoted value). `PR478-POOL-REFUSAL-PRINTS-TABLE-NAME` records the pool's name in
two refusals as well.

## What the change that takes this up should do

Decide first, as a design question, whether a value or a name echoed by design is in scope. If it
is, print each in the same form, `<redacted: N characters>`, with a bound of its own for values,
at every site above, and decide `PR478-POOL-REFUSAL-PRINTS-TABLE-NAME` with it.
