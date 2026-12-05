---
id: PR478-GATE-KEY-LIST-COLLISION
severity: P3
disposition: deferred
category: correctness
pr: 478
reviewed_sha: 2b7c603e5918911855ed7d6d9a7098c03129590f
location: src/config.rs:677
provenance: pre_existing
first_bad: 52449ffcdb5692b75d701d2eb9653b583817ff19
guard: the change that compares a layered load's warnings by file, kind and keys as separate fields
---

# Two files' gate key lists can render alike, so a resume drops the repository's gate warning

## Failure sequence

1. A resume of a run whose log records its gates reads today's `[[gates]]` only to compare it, so a
   gate entry's unknown key is a warning naming the settings file (`src/config/parse.rs:482-487`).
2. On a layered load the machine file and the repository file each give a gate entry a different
   66-character quoted unknown key beside a short one. The warning joins an entry's unknown keys
   into one list (`src/config/parse.rs:402`).
3. A quoted key that holds the list's separator, a backtick, a comma, a space and a backtick, lets
   the two different key lists join to the same text.
4. The loader puts the repository's path in place of the machine file's path in each machine
   warning, each key named whole (`src/config.rs:674-677`), and drops a repository warning whose
   text, each key named whole, matches one of them (line 692). The
   repository's gate warning is taken for the machine's and is not given.

Raised by #478's second review pair, at `2b7c603e` (the frontier, P3 `correctness`). #478's ledger,
merged with it as `d62550f1`, carries it `deferred`, `pre_existing`, as master's own behaviour
under ruling r206 (`~/selfhost-rulings-20261113/r206-pr478-round2/decision.md:107-110`). The lens's
test `config::tests::distinct_gate_key_lists_keep_the_repository_warning`, applied by the lane
(`~/selfhost-fix-unknown-key-20261204/cases/triage-2.json`, cases p2-3-head and p2-3-master),
FAILED on `b70ebb32` (`~/selfhost-fix-unknown-key-20261204/evidence/triage-t2/p2-3-master.log:10`)
and on `2b7c603e` (`~/selfhost-fix-unknown-key-20261204/evidence/triage-t2/p2-3-head.log:10`). The
lane's note (`~/selfhost-kit/evidence-unfiled/pr478-gate-key-list-collision.md`) records that it
was not run on #478's head `7ffc78c0`, whose comparison names each key whole: that separates
equal-length long keys, but the joined list is still compared as text. The note adds that the lens
reports pair 1's head passing the test.

## On master

At `d62550f1` the comparison runs when both the machine pass and the merged pass warned
(`src/config.rs:653`). It interprets each table again with every key named whole (line 656), puts
the repository's path in place of the machine file's path in each machine warning (lines 674 to
677), and keeps a repository warning only when its text is not among them (line 692). The gate
warning's key list is joined text (`src/config/parse.rs:402`).

## What the change that takes this up should do

Compare a warning's file, kind and keys as separate fields, the keys as a list rather than their
joined text, with the lens's test, `distinct_gate_key_lists_keep_the_repository_warning`, passing.
