---
id: PR532-UNNAMED-FINDING-HIDES-ITS-SECURITY-ROW
severity: P3
disposition: deferred
category: security-trust
pr: 532
reviewed_sha: 5ed33d79a4f1966ccd078daf2859fdade51f4dc3
location: scripts/pr-ready-audit.sh:1397
provenance: pre_existing
first_bad:
guard: follow-up audit hardening for unnamed findings beside security-trust rows
---

# A security-trust row is never matched when the newest review gives the finding no id

## Failure sequence

1. The newest review uses the prose form (or a JSON finding omitting `id`) and lists a numbered P2 about a trust boundary, so `scripts/pr-review-parse.py` emits no `id` and no `category`.
2. The author records the ledger row as `P2`, `security-trust`, `fixed` and pushes a repair commit.
3. The review-findings loop (`scripts/pr-ready-audit.sh:1397-1399`) appends `manual:P2-without-id` and `continue`s before looking up any ledger row.
4. The post-loop ledger scan skips the row because its disposition is `fixed`.
5. `audit_state` evaluates head movement (`repairs`) ahead of `manual:` blockers and reports `NEEDS-ATTEST` (or `MANUAL` if unmoved), rather than blocking as `open-security-P2`.

## What the change that takes this up should do

When the newest review contains any unnamed (`id == ""`) P2 finding, have `scripts/pr-ready-audit.sh` block on any `P0`/`P1`/`P2` `security-trust` ledger row regardless of disposition (including `fixed`), with a regression test in `.github/scripts/test-pr-ready-audit.sh`.
