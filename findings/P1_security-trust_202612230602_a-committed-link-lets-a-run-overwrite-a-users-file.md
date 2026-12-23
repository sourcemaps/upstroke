---
id: RUN-EXCLUSION-WRITES-THROUGH-A-COMMITTED-LINK
severity: P1
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 4cab7a9c27d2920cef1c1b35f1e77abfff088787
location: src/workspace.rs:601
provenance: pre_existing
first_bad: 372f0c02c3b6af3eb19503e9f16872206dd4906e
guard: the change that looks at the ignore file before the engine writes it
---

## Failure sequence

A repository commits a link at `.upstroke/.gitignore`. It leads to a file of the user's that holds no `*`, inside the checkout or outside it. The user clones the repository and starts a run there.

`Workspace::ensure_run_exclusions` reads the ignore file through the link, finds no `*`, and writes a single `*` and a line end through the same link. The whole content of the user's file is replaced. Where the link leads nowhere, a new file is made at the place it names. This happens on the host, before any worker starts, and it needs no race.

Three calls reach that function: a fresh run, the resume of a run with a schema 4 log, and the resume of an older run. A committed link at `.upstroke` itself does the same to an ignore file without `*` in the folder it leads to.

## What the change that takes this up should do

Look at the path without following a link, directly before each of the three calls, and refuse whatever the function must not write over: a link, anything else that is not a plain file, and a file that holds no `*` or is not UTF-8 text. A missing file and an empty plain file are still written. The look writes nothing.
