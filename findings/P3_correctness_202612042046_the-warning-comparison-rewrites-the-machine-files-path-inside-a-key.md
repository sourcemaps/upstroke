---
id: PR478-WARNING-PATH-REWRITES-KEY
severity: P3
disposition: deferred
category: correctness
pr: 478
reviewed_sha: 2b7c603e5918911855ed7d6d9a7098c03129590f
location: src/config.rs:674
provenance: pre_existing
first_bad: 52449ffcdb5692b75d701d2eb9653b583817ff19
guard: the change that compares a layered load's warnings by file and key as separate fields
---

# The warning comparison rewrites the machine file's path inside a key, so an inherited warning is given twice

## Failure sequence

1. The machine-level settings hold a 75-character unknown `[routing]` key whose text holds the
   machine file's relative path, and both files warn.
2. To find a repository warning that restates a machine one, the loader puts the repository's path
   in place of the machine file's path in each machine warning's text (`src/config.rs:674-677`).
3. The replacement rewrites the path's text inside the key too, so the inherited warning no longer
   matches its restatement (line 692).
4. The warning is given twice, once against a repository file that does not hold the key.

Raised by #478's second review pair, at `2b7c603e` (the adversarial lens, P3 `correctness`). #478's
ledger, merged with it as `d62550f1`, carries it `deferred`, `pre_existing`, as master's own
behaviour under ruling r206 (`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`).
The lane's note (`~/selfhost-kit/evidence-unfiled/pr478-warning-path-rewrites-key.md`) records case
a5 in `upstroke capacity`, plain and with `--windows`: two warnings, the key whole, on `b70ebb32`;
one on pair 1's head `5a8280a0`; two on `2b7c603e`; and two on #478's head `7ffc78c0`, the key
shown as `<redacted: 75 characters>`
(`~/selfhost-fix-unknown-key-20261204/evidence/cli-as-ruled-4/a4a5.txt`; the cases are
`~/selfhost-fix-unknown-key-20261204/evidence/triage-cli-3/triage-3.py`).

## On master

At `d62550f1`, `src/config.rs` lines 674 to 677 call `warning.replace` with the machine file's
displayed path and the repository's, on the whole rendered text of each machine warning, and line
692 keeps a repository warning only when that text is not among the results. Nothing limits the
replacement to the place where the warning names its file.

## What the change that takes this up should do

Compare a warning's file and its key as separate fields, never by putting one path in place of the
other in rendered text; with a test in which a machine key holds the machine file's path and its
warning is given once.
