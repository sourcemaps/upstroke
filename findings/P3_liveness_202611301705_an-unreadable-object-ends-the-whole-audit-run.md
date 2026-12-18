---
id: AUDIT-AN-UNREADABLE-OBJECT-ENDS-THE-WHOLE-RUN
severity: P3
disposition: deferred
category: liveness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:960
provenance: pre_existing
first_bad:
guard: the audit sequence's refusal guard, which refuses the one pull request whose read failed and audits the rest; it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# An object the readiness audit cannot read ends the whole run

## Failure sequence

1. The audit runs under `set -euo pipefail` (`scripts/pr-ready-audit.sh:250`) and audits each pull
   request in turn by a plain call, `audit_one "$pr"` (`:960`).
2. In one pull request's range, a tree object the movement walk needs is unavailable (for example,
   the root tree or a changed subtree of a post-review ordinary commit). *(The earlier witness
   using a renamed file's missing old blob no longer fails the walk once
   `AUDIT-MOVE-INTO-LEDGER-KEEPS-REVIEW` replaced porcelain `git log --name-only` with tree-only
   `git diff-tree --no-renames -z`, which never opens blob objects; missing trees still trigger
   this finding.)*
3. The `git diff-tree` read at `:1284` exits non-zero, printing "fatal: unable to read tree" and
   the tree's id, `audit_one` returns 1, and `set -e` ends the whole audit with exit 1 and no row
   for that pull request.
4. Pull requests after it in the same run print no row (read, not run).

The audit fails closed: no pull request is passed on a read that failed. The run stops instead.

**How each step is known.**

- **Run:** `.github/scripts/test-pr-ready-audit.sh` (`MUT-MOVE-INTO-LEDGER-KEEPS-REVIEW`, cases 12
  and 13) removes a post-review ordinary commit's root tree object (alone and beneath a clean merge)
  and confirms the audit exits non-zero with `unable to read tree` and prints no PR row; with the
  tree intact it prints the row.
- **Earlier master runs (pre-plumbing):** #451's round-one witnesses ran `f71d591a`'s audit on
  throwaway repositories, with GitHub stubbed, on 2026-11-29 from 13:27:00Z to 13:28:14Z (the
  times: `~/selfhost-audit-rename-20261129/evidence/round1-triage.md:7-8`; the results:
  `~/selfhost-audit-rename-20261129/evidence/round1-witnesses/results.md`; its `SHA256SUMS` checks
  OK on 2026-11-30), Part C: with the old `docs` tree withheld, `master`'s read exited 128 with no
  row (`:144`), and with `docs/guide.md` renamed to `docs/manual.md` and the old blob withheld,
  `master`'s porcelain rename read also exited 128 (`:129-131`, `:142`).
- **Reported:** #433's round-four regression pass: the audit at `3b04c1d7` exited 128 when trees
  were unavailable (`~/selfhost-auditgate-20261125/evidence/review-regression-9740f68.md:5`) and
  when a root tree was unavailable (`:9`).
- **Read, not run:** later pull requests of the run print no row.

## Why P3 liveness

Graded by ruling r150.

## What the change that takes this up should do

- Refuse the one pull request whose read failed, naming the read, and audit the rest.
- Keep refusing that pull request: a read that failed never passes it.
