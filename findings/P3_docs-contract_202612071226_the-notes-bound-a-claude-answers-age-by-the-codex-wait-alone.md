---
id: PR482-CLAUDE-DELIVERY-AGE-BOUND
severity: P3
disposition: deferred
category: docs-contract
pr: 482
reviewed_sha: 82d79b56772678dabaf55bee74f077e91d18413f
location: docs/internals/tracker/windows.md:385
provenance: introduced_by_feature
first_bad: 2d779e8047c52e5f6a8b3e70c986c6ae6bd3a1ad
guard: a documentation change to docs/internals/tracker/windows.md:384-386 that counts the later calls in an answer's age at printing
---

# The notes bound a Claude Code answer's age at printing by the Codex wait alone

## Failure sequence

Raised by #482's second pair's frontier lens at `82d79b56`, P3, with a case run on the head and the
base. r218 merged #482 with it `deferred` and its record owed
(`~/selfhost-rulings-20261113/r218-pr482-merge-decision/decision.md:6`), and passed
`witnessed:PR482-CLAUDE-DELIVERY-AGE-BOUND` (`:8`).

1. `docs/internals/tracker/windows.md:382-386` at `82d79b56` (the same at `455eb422`): when no line
   of a Codex request's output holds the marker, its input stays open "until the app server ends or
   the 20 seconds pass"; "Claude Code is asked first, so that wait ages no Claude Code answer at its
   receipt, where its age is judged. The document is printed after every pool is asked, so by then
   an answer is older by up to that wait, and a reset it gives may have passed."
2. The bound counts the Codex wait alone. A Claude Code answer received before another Claude Code
   account is asked is also aged, before printing, by that later call.

## Witness

The lane driver's case `~/selfhost-capacity-codex-20261204/pr3b/cases/triage-pair2-hand.sh` (SHA-256
`f2a6963d9efd4828d1a18c7d12b4e7656ac8ab85fb612998f2c52762ab65a9e1`) ran on 2026-12-06 from 07:01:24Z
to 07:02:40Z, with stubs alone on `PATH`, against binaries built at `82d79b56` and at `a0a1aa91`
(#482's base, then master). Its outputs are under
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand`; that directory's `SHA256SUMS`
was checked again for this record, and all 25 files read OK. Variant
`~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/variants/G5-both.sh` gave a
pools file two Claude Code pools, the second with a profile, whose stub answers after 3 s when
`CLAUDE_CONFIG_DIR` is set, and one Codex pool whose stub reads its three lines and then waits for
its input to close. For each Claude Code pool it measured, in whole seconds, from the pool's
`received_at` to just after the command returned. The control, `variants/G5-claude-only-both.sh`, is
the same file without the Codex pool.

| binary | the Codex pool | the two Claude Code answers' ages | log line |
|---|---|---|---|
| head `82d79b56` | `cli-timed-out` | 23 and 20 s | `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G5-age-bound-both.log` line 1 (SHA-256 `a265dda4b41bcad04ebaed30c0074cfe701a294af333adc57f3bb088acc91df8`) |
| base `a0a1aa91` | `no-window-reader-for-agent` | 3 and 0 s | the same file, line 2 |
| head and base, control | none | 3 and 0 s on each | `~/selfhost-capacity-codex-20261204/pr3b/evidence/triage-pair2-hand/G5-claude-only-both.log` lines 1-2 (SHA-256 `ecff7f60a6930c864f1e0b40bdf7a5fb53507adba3d56f46d17bfe44f1015590`) |

So on the head the first answer was 23 s old just after the command returned, more than the 20 s
wait the sentence gives as its bound, and each answer was 20 s older than in the control, to the
whole second. A pools file without a Codex pool read alike on both binaries. One run of each.

The frontier lens's finding,
`~/selfhost-capacity-codex-20261204/pr3b/evidence/review-frontier-82d79b5.md` (SHA-256
`d02ce97385966bbe46b789d7c59e7cfa461f4568d0f6335bb94d66bba703939a`), line 64:

> The first Claude account returns -> another Claude call takes three seconds -> Codex times out
> after twenty seconds -> the first receipt is already 23 seconds old when the document is
> delivered.

`first_bad` is `2d779e80` (r1-notes), the commit that wrote "by up to that wait", found with
`git log -S`.

## What the change that takes this up should do

Change the sentence at `docs/internals/tracker/windows.md:385-386` so that it bounds an answer's age
at printing by the time of the calls made after its receipt, to which the Codex wait adds up to 20
seconds for each Codex pool asked (`docs/internals/tracker/windows.md:393` says Codex has one
account), not by that wait alone. No code change.
