---
id: EMIT-JSON-WRITES-THROUGH-A-LINK
severity: P1
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 3c023f8cf194e34de10a25f92157876296f10c22
location: src/validate.rs:260
provenance: pre_existing
first_bad: fcf341db1a4089c48e8e1d86f961f82c1f3e8ba2
guard: the change that refuses a link where the normalized plan is written
---

## Failure sequence

A repository commits a link under the name that `upstroke validate --emit-json` writes in the current folder. The link leads to a file of the user's, inside the checkout or outside it. The user clones the repository, changes into it and runs the command.

`Report::write_normalized_json` opens the name with `fs::write`, which follows the link. The normalized plan replaces the whole content of the user's file, and the command reports that it wrote the plan. Where the link leads nowhere, a new file is made at the place it names. Nothing looks at the name first, and it needs no race.

## What the change that takes this up should do

Look at the name without following a link, directly before the write. Refuse a link and leave it as it is, and return any error of that look except a missing file. A missing file and a plain file are still written as before. The look writes nothing.
