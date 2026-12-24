# The finding ledger: one file per tracked open finding

**Every tracked open finding gets its own file. One per finding — never one per pull request, and
never one per review pass.** A pass that returns six deferred findings produces six files. A
`security-trust` P3 is fixed before the merge, whether or not the pull request caused it, and any
other P3 is not recorded (owner, 2026-12-22; `MAINTAINING.md` step 5), with two exceptions: a `MUST`
deviation is fixed, and a P3 whose review names no category waits for a person, whatever row or file
it has, and is fixed when it carries a witness. The six `security-trust` P3s filed before that rule
stay until they are resolved.

**When a finding is resolved, delete the file.** This directory is the tracked open-finding queue
and nothing else. An `ls` is the backlog to work and sweep, worst first, with nothing to run and
nothing to filter.

## Looking up the December 2026 retirement

On 2026-12-20 the owner retired the 253 non-`security-trust` P3s at
`c19318639b0d57eb6501765f727a3e6a8c653cee` as accepted risk under the one-time exception in
`MAINTAINING.md` (*Tech debt sweeps*). The six security P3s stayed open. A retired ID or
path in an older guard, test or sweep record refers to the evidence at that snapshot.
Retirement does not establish a repair or resolve a pending decision. To recover the original
record, substitute the ID or filename in either command.

```bash
git grep -E '^id: <ID>$' c1931863 -- findings/
git show c1931863:findings/<filename>
```

## Naming

```
<severity>_<category>_<UTC timestamp>_<brief-description>.md

P1_correctness_202609041730_git-in-the-fixture.md
P1_liveness_202609041732_unbounded-join-on-holder.md
P2_portability_202609041735_crlf-in-name-status.md
```

Severity leads so the directory sorts worst-first with no tooling: the P1s you have to fix are at
the top. Two findings from the same pass are two files, as above.

- **Severity** `P1`, `P2`, `P3`. It changes only when a reviewer reclassifies, which is rare and
  deliberate; when it does, `git mv` the file and history follows.
- **Category** from the closed vocabulary the gates already enforce, spelled exactly as in a
  ledger row: `correctness`, `crash-consistency`, `security-trust`, `portability`, `liveness`,
  `performance`, `compatibility`, `docs-contract`. `.github/scripts/test-pr-policy.sh` rejects
  anything else in a pull request body, so a different word here would put this directory and the
  gate out of step.
- **Timestamp** `YYYYMMDDHHMM`, UTC, when the finding was recorded. Keeps names unique and orders
  findings of equal severity by age, so the oldest P1 is the first line.
- **Brief description** a few words, hyphenated, readable at a glance.

**The stable identifier is not in the filename.** It lives in `id`, because that is what pull
request bodies, ledger rows and source comments cite, and a citation must not break when a finding
is reclassified. `grep -rl 'id: PR135-…' findings/` finds the file.

## The file

```markdown
---
id: PR135-FIXTURE-GIT-IN-THE-FIXTURE
severity: P1
disposition: deferred     # deferred | accepted-risk — why it is still here
category: correctness
pr: 135
reviewed_sha: af53b8f...   # full SHA the finding was found at
location: src/workspace_manager/fixture.rs:212
provenance: pre_existing   # pre_existing | introduced_by_feature | fix_regression | undetermined
first_bad:                # SHA or prior finding ID, when known
guard: <the sweep or change that should take this up>
---

## Failure sequence

Input or state, then the step that goes wrong, then the wrong result. Concrete, not abstract.

## What the change that takes this up should do
```

The fields are the columns of a body's ledger row, so a row and a file carry the same facts and
neither is transcribed from the other by hand.

A finding that records a red takes the shape `PROCESS.md` §10 sets: its last section says only
what the change that takes it up must keep and must make observable.

**One `id:` line per file.** A file whose frontmatter names two ids is two findings in one file:
`scripts/pr-ready-audit.sh` counts it as the file for neither, and blocks each id it names as
`multi-id-file`, whether the finding is deferred or accepted.

**A `security-trust` P2 or P3 is always must-fix, and a non-`security-trust` P2 `deferred` or
`accepted-risk` in a `P0–P1` lane is accepted without a manual read when filed once here (owner
rulings, 2026-12-15 and 2026-12-22).** In every lane, a `security-trust` P2 or P3 reported in the
newest review (flagged by the review JSON or its ledger row) blocks regardless of disposition and
cannot be self-attested without a fresh pass, and any unfixed `security-trust` ledger row blocks
even when omitted from the newest review (`MAINTAINING.md` step 5 names the blockers and the limit
on `fixed` rows). In lanes whose `must_fix_for` is `P0–P1` (`feature`,
`refactor`, `ci`, `gate`, `docs`, `findings`, `fix-p0p1`), an unwitnessed, non-`MUST` P2 classified
in one of the seven non-`security-trust` categories by both the review JSON and its ledger row may
be `deferred` or recorded `accepted-risk` without a manual read **when filed once under
`findings/`** so it stays visible in this directory and the release tech-debt sweep (0 files blocks
as `no-file:<id>`, and an uncategorised review P2 recorded `deferred` or `accepted-risk` goes to
`MANUAL`). A P2 in a `P0–P2` lane (`standards`, `fix-p2`, `bulk-fix-p2`, `fix-p3`), a P2 carrying
a failing test, reproduction or mutation witness, or a `MUST` deviation, is still fixed whatever its
row says (`MAINTAINING.md` step 5).

## Deleting is safe, and where the permanent record lives

A deleted finding is not lost. Three things outlive it:

- **The pull request body's ledger table**, which lists every recorded finding of that pull request
  with its disposition, including the ones fixed before merge. That table is validated by
  `validate-pr-body.sh` and `validate-pr-ledger-evidence.sh` and is the auditable record.
- **Git history.** `git log --diff-filter=D -- findings/ reviews/findings/` lists every finding
  ever closed or retired by an owner-directed P3 sweep, and `git show` recovers the file. **Both prefixes, always.** The ledger lived at
  `reviews/findings/` until 2026-09-12, so a finding closed before then was deleted from the old
  path and `-- findings/` alone cannot see it: on this history the two-prefix query names 75
  closures and the one-prefix query names 1, and the closure of
  `P1_correctness_202609040301_pid-identity-under-a-host-wildcard-waiter.md` at `30c8e46b` is one
  of the 74 it loses. It loses them *silently* -- a pathspec that matches nothing exits 0 with no
  output -- which is the same defect `findings-in-range.sh` carried at its `git ls-tree`, and the
  two were fixed together.
- **`48f2af7a:reviews/FINDINGS.md`**, for everything up to 2026-09-04: the closed ledger, read at
  that object since it left master on 2026-11-24.

The one thing this costs is a grep. Checking whether a defect has recurred used to be a search of
one file; it is now a search of this directory for tracked open findings and `git log` for closed
ones. That matters here — this project does record second sightings — so when you close a finding
whose shape looks likely to return, say so in the body's row rather than relying on the file being
findable.

## What did not change

- **A pull request body still carries its own ledger table**, with the canonical nine-column
  header, listing every recorded finding of that pull request. The body groups by pull request; this
  directory does not.
- **The closed ledger keeps its resolved history**, as the same ledger up to 2026-09-04, and since
  2026-11-24 it is read at `48f2af7a:reviews/FINDINGS.md`. Its sections keep their numbers,
  because source comments and design sections cite them by number
  (`48f2af7a:reviews/FINDINGS.md` §4, §19, §20 and others, in 25 places across 16 files). Nothing is
  renumbered, and its dated narrative and audit sections are left as their authors wrote them. What
  did move is its open rows: every one is a file here now, under the same `id`, so this directory
  is the tracked open-finding queue and that file is the history
  behind it. It is closed to new sections; new tracked findings come here.
- **The review-preservation rule still applies.** `MAINTAINING.md` step 5 lets a push that only adds
  finding files keep its frontier review, so recording a finding does not cost a pass. Any other
  change to the ledger after the review, deleting a resolved finding included, needs the recorded
  read that step names. This file and `PROCESS.md` are not part of the ledger there.
