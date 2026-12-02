---
id: PR459-FROZEN-PLAN-REFUSAL-OVERSTATED
severity: P3
disposition: deferred
category: docs-contract
pr: 459
reviewed_sha: 934c5afddcb0f4c8305d489bbcf7e7edf4eec953
location: docs/internals/export.md:107
provenance: introduced_by_feature
first_bad:
guard: the next change to these notes, which says what each plan read detects; #459's ledger set the next findings pull request, #469, as its latest, and #469 only files it; no test pins the sentence
---

# The export notes say any change to a frozen plan ends an amended export

## Failure sequence

1. Attempts precede a run's last amendment.
2. The export reads the frozen plan for that prefix.
3. The plan is replaced before the first row is built.
4. The closing check reads only the log and liveness, and the export succeeds, where the notes say
   a frozen plan removed or changed while an amended run is being exported ends that export in an
   error.

Witnessed by #459's lane on its head `934c5afd`: with the plan replaced, the export returned the
unamended rows and a second load refused
(`~/selfhost-amend-export-20261130/evidence/triage-1/witness-head.diff` and `witness-head.log`); on
master `b6605ce7` the plan replaced right after the export's one plan read is not seen either
(`witness-master.diff`, `witness-master.log`). The window is master's; the sentence is #459's.
Raised by #459's review pair,
`https://github.com/sourcemaps/upstroke/pull/459#issuecomment-7296840432` and
`https://github.com/sourcemaps/upstroke/pull/459#issuecomment-7296840882` and
`https://github.com/sourcemaps/upstroke/pull/459#issuecomment-7296841513` (frontier, its JSON
verdict, regression lens); the regression lens's id for it is `PR459-FROZEN-PLAN-REFUSAL-WINDOW`,
an alias. #459's ledger, merged with it as `800be136`, carries it `deferred`.

## On master

At `ee38957d`, `docs/internals/export.md:106-109` says each prefix observation re-reads the frozen
plan and checks its digest, "so a frozen plan removed or changed while an amended run is being
exported ends that export in an error".

## What the change that takes this up should do

Say what each plan read detects. The lane's proposed text: "Each prefix observation re-reads the
frozen plan and checks its digest, so a plan that is missing, or digests to other than the recorded
value, at one of those reads ends the export in an error; a change after the last read is not seen,
and no row takes its text from a plan with another digest." It is a notes change only.
