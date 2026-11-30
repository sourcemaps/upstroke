---
id: AUDIT-QUOTED-LEDGER-NAME-EARNS-REPAIR-CREDIT
severity: P3
disposition: deferred
category: correctness
pr: 451
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:1218
provenance: pre_existing
first_bad:
guard: the audit sequence's additions-only change, which reads a ledger path whose name is not printable ASCII as a ledger rewrite with no repair credit (ruling r121 item 2, answers 1 and 4); it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge; until it merges, MAINTAINING.md step 5's read of the whole delta, which a NEEDS-ATTEST row still requires
---

# A ledger file whose name Git quotes earns repair credit in the readiness audit

## Failure sequence

1. A pull request's base holds a finding file whose name Git quotes,
   `findings/P3_correctness_202611290100_café-note.md`. The review's ledger row for an unrelated,
   unwitnessed finding says `fixed`. A push after the review deletes the quoted-name file and
   changes nothing else.
2. `scripts/pr-ready-audit.sh:1192` lists the paths the push touched with
   `git log --no-merges --name-only`, which prints that name in Git's quoted form, beginning with
   a double quote: `"findings/P3_correctness_202611290100_caf\303\251-note.md"`.
3. `:1218` compares the listed text with the ledger's prefixes; the quoted text matches none, so
   it is counted outside the ledger, and `:1222` sets `moved=repairs`.
4. `:1400` counts `repairs` as a repair for every `fixed` row it reaches (a witnessed finding is
   blocked before it, at `:1328-1330`), so the unrelated, unwitnessed row raises no
   `fixed-but-head-unmoved` blocker, and `:532-533` print NEEDS-ATTEST. An ASCII-named finding
   renamed inside the ledger, in the same position, prints NOT-READY with that blocker.

**How each step is known.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Run:** #451's round-one witnesses ran `f71d591a`'s audit on throwaway repositories, with
  GitHub stubbed, on 2026-11-29 from 13:27:00Z to 13:28:14Z (the times:
  `~/selfhost-audit-rename-20261129/evidence/round1-triage.md:7-8`; the results:
  `~/selfhost-audit-rename-20261129/evidence/round1-witnesses/results.md`; its `SHA256SUMS`
  checks OK on 2026-11-30). With the unrelated row `fixed`, deleting the quoted-name file
  (`:10`), appending a line to it (`:14`), deleting it and adding the same bytes as
  `findings/P3_correctness_202611290100_cafe-note.md` in two commits (`:18`; the name, `:68`),
  and adding
  `findings/P3_correctness_202611290200_naïve-note.md` (`:22`) each print NEEDS-ATTEST
  `moved=repairs` with no blocker. Renaming the ASCII-named `old.md` to `renamed.md` prints
  NOT-READY `moved=ledger-only` `blockers=fixed-but-head-unmoved:DOC-ISSUE` (`:26`).
- **Run:** with a clean PASS and no `fixed` row, the same four print NEEDS-ATTEST
  `moved=repairs` (`:9`, `:13`, `:17`, `:21`), and the ASCII rename prints READY
  `moved=ledger-only` (`:25`): the same quoting costs an addition its READY. Under an inherited
  `core.quotePath=false`, the addition reads READY `moved=ledger-only` (`:33`), and with the
  `fixed` row NOT-READY with the blocker (`:34`).
- **Run:** #451's round-two witness W4, on the same audit: renaming `findings/ordinary.md` to
  `findings/café.md`, a name Git quotes, prints NEEDS-ATTEST `moved=repairs`
  (`~/selfhost-audit-rename-20261129/evidence/round2-witnesses-b/audit-w4-quoted-dest-pass-master.log:2`,
  SHA-256 `357f75a45afcc451c1377bd0a0da2b65028de54a28398e3b313cdf87678cfa43`).
- **Read:** no finding on `master` has a name Git quotes by default: of the names that
  `git ls-tree -r --name-only -z f1edf5c2 -- findings/` lists, 0 hold a byte outside printable
  ASCII, a double quote or a backslash.
- **Not run:** a real pull request; any name Git quotes other than the three above.

## Why P3 correctness

Graded by ruling r150:

- The audit prints NEEDS-ATTEST here, never READY (`:532-533`). That read of the whole delta is
  what judges a repair (`MAINTAINING.md:161-163`), and deleting a ledger file repairs no
  unrelated row.
- The same quoting makes the audit stricter about the review: an addition loses READY.
- It needs a name Git quotes, and no finding has one.
- Unlike `AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW`, no file outside the ledger leaves the tree unread.
- #451's own form of this, a regression inside a `security-trust` fix, was triaged P2
  `security-trust`; no pass graded `master`'s own.

## Related, not the same

`AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW`
(`findings/P2_security-trust_202611280753_a-push-that-moves-a-file-into-the-finding-ledger-keeps-the-review.md`):
the same read lists only a rename's destination, so a move into the ledger keeps the review.

## What the change that takes this up should do

- Read a ledger path by its bytes, not by Git's quoted spelling. Under ruling r121 item 2's
  answers 1 and 4, a ledger path whose name is not printable ASCII is a ledger rewrite and
  earns no repair credit.
- Keep the witnesses above as its cases.
