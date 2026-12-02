---
id: W474-02
severity: P2
disposition: deferred
category: correctness
pr: 474
reviewed_sha: 8e079cf92546417496fce01917ca63e31fb6f4e7
location: src/tracker/windows/claude.rs:86
provenance: introduced_by_feature
first_bad: 75c0ab48f414c33210a7199479e188424e82a5f7
guard: the judge's and the document's tests run in a build with serde_json's arbitrary_precision feature on, asserting the same readings and the same printed text as the default build; or a check that refuses to build with the feature on
---

## Failure sequence

Cargo unifies a dependency's features across a build, so any crate in the graph that asks for serde_json's arbitrary_precision feature turns it on for upstroke's serde_json too. With it on, serde_json hands each decimal number to the judge's map visitor (`src/tracker/windows/claude.rs:86`), which reads every map as a JSON object. A valid window of 25.25 then reads `Unreadable`; an unread member of 1e400, which voids the read in the default build, is taken with the answer's figures; and the document prints a window of 25.25 as 25.2500. No crate in today's graph turns the feature on. The review pair of pull request 474 reported it at the reviewed commit, the frontier lens as W474-02 and the regression lens as PR474-NUMBER-FEATURE-UNIFICATION: this file is the one record of both. The operator's triage reproduced it there: with the feature turned on in the manifest, three of the 31 tests under tracker::windows fail. The regression lens found four tracker tests outside this module failing the same way on the pull request's base.

## What the change that takes this up should do

Make the judge's readings and the document's text the same whether or not serde_json's arbitrary_precision feature is on: read the feature's number map as the number it carries, or refuse to build with the feature on. Add the guard this file names. Then delete this file.
