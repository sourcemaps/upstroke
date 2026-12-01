---
id: PR455-TEAR-CLOSURE-LEAVES-LIVE-REPORT-REFERENCES
severity: P3
disposition: deferred
category: docs-contract
pr: 455
reviewed_sha: dd943df3173b26e3459ef1874b502bd1568408d2
location: findings/P3_correctness_202611220302_a-snapshot-removal-beside-a-tear-lost-its-registration-on-hosted-windows.md:11
provenance: introduced_by_feature
first_bad: dd943df3173b26e3459ef1874b502bd1568408d2
guard: the change that next edits the tear finding's guard, or the findings pull request that deletes that file, whichever is first
---

# The tear finding's closure leaves two records pointing at it

## Failure sequence

1. The tear finding's guard has a findings pull request delete its file after the hundredth
   successful push run of CI on master with no red recorded.
2. Its last section still asks the change that takes it up to make observable what the report does
   not print.
3. Two open PR452 records name, as their latest deadline, the change that takes up that finding.
4. If the count is reached while they are open, the deletion removes the change they wait on, and
   the diagnostic duty is left with no owner.

Raised as item 6 of tooling-r159d's proof pass, one regression pass on `dd943df3` that was not
posted
(`~/selfhost-orch/workers/tooling-r159d/proof/realpass/kit/evidence/review-regression-dd943df.full.md`);
this pull request's driver read it against master, as its note asks. Filed by reading the three
files on master; nothing to run.

## On master

At `ee38957d`, the tear finding (`CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE`) has the
hundred-run deletion in its guard (line 11) and its last section at lines 467 to 469. The guards of
`PR452-REGISTRATION-LINE-FRAMING` and `PR452-INTENT-LOOKUP-ERROR` (line 11 of each) end "at the
latest the change that takes up CI-FLAKE-WINDOWS-WORKSPACE-TEAR-REGISTRATION-GONE".

## What the change that takes this up should do

Say in the tear finding's guard what the deletion does with its last section's duty and with the
two records that cite it: hand them a guard of their own, or keep the file until they close. It is
a findings change only.
