---
id: PR532-OMITTED-P2-ROW-SKIPS-THE-FILING-CHECK
severity: P2
disposition: deferred
category: correctness
pr: 532
reviewed_sha: 5ed33d79a4f1966ccd078daf2859fdade51f4dc3
location: scripts/pr-ready-audit.sh:1537
provenance: pre_existing
first_bad:
guard: follow-up audit hardening for omitted non-security ledger rows
---

# An accepted or deferred P2 with no findings/ file reads READY once a later review omits it

## Failure sequence

1. On a `P0–P1` lane (e.g., `ci/`), round 1 reports two P2 `correctness` findings, `CORR-1` and `CORR-2`.
2. The author repairs `CORR-2`, records `CORR-1` as `accepted-risk` (or `deferred`) in the PR body ledger, and commits no file under `findings/` for `CORR-1`.
3. Round 2 reviews the repaired head and returns `PASS` without repeating `CORR-1`.
4. The review-findings loop (`scripts/pr-ready-audit.sh:1357`), which is the only place `finding_file_count` is called, visits zero findings.
5. The post-loop ledger scan (`scripts/pr-ready-audit.sh:1537`) only inspects `security-trust` rows, so it skips `CORR-1`.
6. The audit reports `READY` and `--enqueue` merges with `CORR-1` unfiled (outside the `findings/` queue and release tech-debt sweep). By the same skip, an uncategorised P2 recorded `deferred` or `accepted-risk`, or a `rejected` P2, moves from `MANUAL` to `READY` once a later review omits it.

## What the change that takes this up should do

Extend the post-loop ledger scan in `scripts/pr-ready-audit.sh` to enforce filing cardinality (`finding_file_count == 1`) on every omitted P2 ledger row recorded `deferred` or `accepted-risk` (and route omitted `rejected` rows to `MANUAL`, as well as tracking `fixed`-row SHA verification alongside `AUDIT-JUDGES-ONE-REVIEW-OF-SEVERAL-LENSES`), with mutation tests in `.github/scripts/test-pr-ready-audit.sh`.
