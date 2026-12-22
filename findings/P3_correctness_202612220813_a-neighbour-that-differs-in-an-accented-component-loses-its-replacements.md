---
id: PR781-A-NEIGHBOUR-THAT-DIFFERS-IN-AN-ACCENTED-COMPONENT-LOSES-ITS-REPLACEMENTS
severity: P3
disposition: deferred
category: correctness
pr: 781
reviewed_sha: 0e8151a2e7f3a9ab8545f78753f8385827616d7b
location: src/runner/host/environment.rs:158
provenance: introduced_by_feature
first_bad:
guard: the pull request that takes up links in a repository's common directory
---

## Failure sequence

The managed repository is the folder `repo` inside a folder `café`, and a role reads another repository, the folder
`repo` inside a folder `own` beside `café`, that carries a replacement of its own. The condition is written with `*`
for `café`, matches both, and the role reads the second one's recorded objects instead of the replacing ones. A path
that differs in any all-ASCII component, or has another number of components, is not affected.

## What the change that takes this up should do

Ask the filesystem whether two spellings name one directory, instead of matching every name. No pattern can tell
another spelling from a neighbour.
