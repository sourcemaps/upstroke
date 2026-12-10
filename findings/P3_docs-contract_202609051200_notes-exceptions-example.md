---
id: ASTRA165-007
severity: P3
disposition: deferred
category: docs-contract
pr: 165
reviewed_sha: 9699c27396e6eff34be9a86bc634f042080cb280
location: docs/internals/README.md:40
provenance: pre_existing
first_bad: PR156-SHARED-EXAMPLE
guard: PR156-SHARED-EXAMPLE must compare the pointer example and general rule with retained SAFETY, concurrency, and governance obligations
---

## Failure sequence

The README says a module with notes keeps one pointer and "nothing else," while
its three-line example retains a module description and the opening rule omits
the required SAFETY, concurrency, and governance exceptions. The host notes also
conflict with the allowlist-placement marker at `src/runner/host.rs:3`, leaving
migration guidance contradictory.

## What the change that takes this up should do

Provide a single-pointer example and state the retained exceptions explicitly, including the governed allowlist marker and other at-site obligations.

The review established the conflicting example at README lines 43 through 45,
the opening rule at line 10, and the HostRunner notes at line 4 by inspection.
Prior row PR165-SHARED-002 and carrier PR156-SHARED-EXAMPLE refer to this finding.
The carrier assignment remains pending actual integrated repair evidence.

## At #436's close (2026-12-08, ruling r238): the README hunk is `94ca8794`

#436, batch one of the Codex cleanup lane, took this finding up and closed unmerged after two review
rounds. Both rounds required changes, for the other members: round one read `51a8cc62`, round two
read `db8f82c3` on base `d5aff4f5`. Round two's frontier JSON is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295203 and its regression lens is
https://github.com/sourcemaps/upstroke/pull/436#issuecomment-7180295610.

**The hunk.** `94ca8794753ef1595082528ab26926fac38ba57b` (trailer `Finding: ASTRA165-007`) changes
one sentence of `docs/internals/README.md` under "Getting from the code to a note":

- `-One marker, in the module header, and nothing else:`
- `+One marker, in the module header; beside it the source keeps only the four site-required exceptions`
- `+listed under "What moves" below:`

It is the commit's whole diff (one file, two lines in, one out). It is on the kept branch, not on
master.

**What the passes said.** Neither comment raises a finding on `docs/internals/README.md` or this
hunk. The regression lens's closing paragraph covers it with the rest of the batch:

> On the unmodified head `db8f82c30829fb88dc2d5a1b7a661335b7520c97`, the affected modules, README
> consumer, and existing halt control passed through `upstroke-build` with 229 passed and five
> ignored. Both documentation gates passed. A tracked-tree search found zero remaining references to
> the four deleted finding filenames or IDs.

The one frontier finding that bears on every member, this one included, is about the batch's
records, not the hunk. Frontier P3 `PR436-BATCH-MEMBER-LEDGER-ROWS-MISSING`, at
`findings/PROCESS.md:606` as of `db8f82c3` and `b87a43ac` alike (its title and failure sequence):

> The four batch closures have no canonical ledger rows

> Delete the four member finding files -> mention their IDs only in the summary -> the batch lacks
> the member closure rows required at queue entry

**Why it is still open.** r238 closed #436 whole rather than land this one sentence: a docs lane
costs more than one sentence earns (`r184 decision.md:45`, as r238 cites). The owner can say "436
README" to land this member alone on the fast path: r238 point 9 puts that choice to the owner.

**What the change that takes this up should do, in addition to the section above.** `94ca8794`
covers the "nothing else" sentence at this file's location (`docs/internals/README.md:40` as of its
reviewed sha, line 59 at `b87a43ac`). Check it against the rest of this file before reusing it: the
example it places at README lines 43 through 45 (as of its reviewed sha; lines 61 through 63 at
`b87a43ac`, where the example holds the pointer alone), the opening rule at line 10 (lines 10 and 11
at `b87a43ac`, which already name the site-required exceptions), and the HostRunner notes against
the allowlist marker at `src/runner/host.rs:3` (as of its reviewed sha and `b87a43ac` alike). Give
the closure its ledger row.
