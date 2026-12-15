---
id: PR521-FINDINGS-GATES-NOTE-CLAIMS-PYTHON-PIN
severity: P3
disposition: deferred
category: docs-contract
pr: 521
reviewed_sha: 5c5be97be109d07ff6be8fcfbd7e57024f608149
location: docs/internals/effects/tests/ci_model.md:1926
provenance: introduced_by_feature
first_bad: 5c5be97be109d07ff6be8fcfbd7e57024f608149
guard: next `docs-contract` cleanup sweep touching `docs/internals/effects/tests/`
---

## Failure sequence

`docs/internals/effects/tests/ci_model.md:1923-1927` states that `ci_findings_gates_job_complaints` pins the job's "Python 3.12 setup", whereas `src/effects/tests/workflow.rs` only verifies that any `uses:` names a pinned action with allowed input names and that the `run:` scripts equal `SHELL_GATES` (`test-pr-ready-audit.sh`'s own interpreter guard enforces CPython 3.12). Three neighboring statements in the internals notes were also left describing the pre-fast-path job set:

- `docs/internals/effects/tests/ci_model.md:787-789` (`setup-python` used in one step; `findings-gates` adds a second)
- `docs/internals/effects/tests/workflow.md:1222-1224` (every checking-out job installs a toolchain at step 1; `classify` and `findings-gates` do not)
- `docs/internals/effects/tests/workflow.md:1230-1232` (`with:` on checkout refused whole; `classify`'s checkout requires `with: {fetch-depth: 0, persist-credentials: false}`)

(Also noted by the PR #521 Pair 2 regression lens under `PR521-NOTES-STATE-CHECKS-THE-ORACLE-DOES-NOT-MAKE`.)

## What the change that takes this up should do

Update `docs/internals/effects/tests/ci_model.md` (`:787-789`, `:1923-1927`) and `docs/internals/effects/tests/workflow.md` (`:1222-1232`) so the notes accurately state what `ci_findings_gates_job_complaints` and `checkout_complaints` check (and note that `test-pr-ready-audit.sh` itself enforces CPython 3.12), or explicitly pin the `actions/setup-python` `3.12` step in `ci_findings_gates_job_complaints`.
