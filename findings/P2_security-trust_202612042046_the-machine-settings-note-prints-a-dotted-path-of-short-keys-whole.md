---
id: PR478-MACHINE-NOTE-REASSEMBLES-DOTTED-KEY
severity: P2
disposition: deferred
category: security-trust
pr: 478
reviewed_sha: 2b7c603e5918911855ed7d6d9a7098c03129590f
location: src/config/layers.rs:63
provenance: pre_existing
first_bad: 52449ffcdb5692b75d701d2eb9653b583817ff19
guard: a change that bounds what the machine-settings note prints for a dotted path, after a design choice between the two bounds this file names; made alone, as a security-trust fix
---

# The machine-settings note bounds each part of a dotted key alone, so a long path of short parts prints whole

## Failure sequence

1. A machine-level `upstroke.toml` holds, under `[routing]`, a bare dotted key whose parts each fit
   the bound: 40 `k`, a dot and 40 `l`, 81 characters joined.
2. `collect` (`src/config/layers.rs:61`) names each key the machine-level file supplies beneath the
   repository's settings. It bounds each part alone (line 63) and joins the parts with dots
   (line 67).
3. The note that machine-level settings apply beneath the repository's (`src/config.rs:646`) prints
   the 81 characters whole, and `upstroke capacity` exits 0.

Raised by #478's second review pair, at `2b7c603e` (the adversarial lens, P2
`security-trust`). #478's ledger, merged with it as `d62550f1`, carries it `deferred`,
`pre_existing`, as master's own behaviour under ruling r206
(`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`). The lane's note
(`~/selfhost-kit/evidence-unfiled/pr478-dotted-machine-key-path.md`) records case a2 printing the
81 characters whole, exit 0, in `upstroke capacity`, plain and with `--windows`, on `b70ebb32`,
on pair 1's head `5a8280a0`, on `2b7c603e` and on #478's head `7ffc78c0`
(`~/selfhost-fix-unknown-key-20261204/evidence/triage-cli-3/summary.txt`,
`~/selfhost-fix-unknown-key-20261204/evidence/cli-as-ruled-4/compare.txt`). On `b70ebb32` the parts
were joined whole; #478 bounds each part at 64, which leaves this case as it was.

## On master

`src/config/layers.rs` at `d62550f1`: the comment on `supplied` (lines 52 and 53) says each key in
a path is named as `bounded_name` names it. `collect` (line 61) does that part by part:
`let shown = bounded_name(key);` (line 63), then `format!("{prefix}.{shown}")` (line 67).
`docs/internals/config/read.md:317-319` states the limit: a dotted spelling is several keys, each
measured alone, so the note shows a path of keys of 64 characters or fewer whole, whatever its
joined length.

## What the change that takes this up should do

Choose, by a design decision first, one of the two bounds the lane's note gives:

1. Bound the joined path a top-level kind supplies: measure `routing.<a>.<b>` past its first
   segment as one string against 64 and show `<redacted: N characters>` for the whole tail. One
   rule, and short dotted paths stay readable; but it measures text the operator never wrote as one
   key.
2. Name an ignored routing kind once, without its descendants (the lens's proposal): the note says
   the kind, bounded as a key, supplies settings, not each dotted path beneath it. It prints less
   and needs no joined bound, but changes what the note lists for ordinary short keys.

Either way it is a `security-trust` change, made alone (`findings/PROCESS.md:212`), with a test
that case a2's 81-character path is not printed whole.
