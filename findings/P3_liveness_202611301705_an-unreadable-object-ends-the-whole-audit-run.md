---
id: AUDIT-AN-UNREADABLE-OBJECT-ENDS-THE-WHOLE-RUN
severity: P3
disposition: deferred
category: liveness
pr: 433
reviewed_sha: f1edf5c2894d845d6b5a18d7461d1f05a71c1c6f
location: scripts/pr-ready-audit.sh:912
provenance: pre_existing
first_bad:
guard: the audit sequence's refusal guard, which refuses the one pull request whose read failed and audits the rest; it edits scripts/, an instrument under MAINTAINING.md step 7, so standing delegation does not reach its merge
---

# An object the readiness audit cannot read ends the whole run

## Failure sequence

1. The audit runs under `set -euo pipefail` (`scripts/pr-ready-audit.sh:213`) and audits each pull
   request in turn by a plain call, `audit_one "$pr"` (`:912`).
2. In one pull request's range, an object the movement read needs is unavailable: a renamed file's
   old blob.
3. The read at `:1192` exits 128, printing "fatal: unable to read" and the object's id, and the
   audit exits 128 with no row for that pull request.
4. Pull requests after it in the same run print no row (read, not run).

The audit fails closed: no pull request is passed on a read that failed. The run stops instead.

**How each step is known.**

- `scripts/pr-ready-audit.sh` is blob `8f471aa5` at `3b04c1d7`, `f71d591a` and `f1edf5c2`
  (`git rev-parse`), so a run of either earlier commit's audit below is a run of `master`'s.
- **Run:** #451's round-one witnesses ran `f71d591a`'s audit on throwaway repositories,
  with GitHub stubbed, on 2026-11-29 from 13:27:00Z to 13:28:14Z (the times:
  `~/selfhost-audit-rename-20261129/evidence/round1-triage.md:7-8`; the results:
  `~/selfhost-audit-rename-20261129/evidence/round1-witnesses/results.md`; its `SHA256SUMS` checks
  OK on 2026-11-30), Part C: with `docs/guide.md` renamed to `docs/manual.md` and the old blob
  withheld, `master`'s read exits 128, "fatal: unable to read b55fe5cf…" (`:129-131`), and the
  audit exits 128 with no row (`:142`); with the old `docs` tree withheld, the same (`:144`).
  With every object present, the audit prints the row (`:140`).
- **Reported:** #433's round-four regression pass: the audit at `3b04c1d7` exited 128 when trees
  were unavailable (`~/selfhost-auditgate-20261125/evidence/review-regression-9740f68.md:5`) and
  when a root tree was unavailable (`:9`).
- **Read, not run:** later pull requests of the run print no row.

## Why P3 liveness

Graded by ruling r150.

## What the change that takes this up should do

- Refuse the one pull request whose read failed, naming the read, and audit the rest.
- Keep refusing that pull request: a read that failed never passes it.
