---
id: PR781-A-NEIGHBOUR-THAT-DIFFERS-IN-AN-ACCENTED-COMPONENT-LOSES-ITS-REPLACEMENTS
severity: P2
disposition: deferred
category: correctness
pr: 781
reviewed_sha: 13e03389585405289c022e5bcb2ff5d00c3327cc
location: src/runner/host/environment.rs:158
provenance: introduced_by_feature
first_bad:
guard: the pull request that has the host runner ask the filesystem whether two spellings name one directory
---

## Failure sequence

The managed repository is the folder `repo` inside a folder `café`, and a role reads another repository, the folder
`repo` inside a folder `cafè` beside it, that carries a replacement of its own. The condition is written with
`ca*[! -~]*` for `café`, matches both, and the role reads the second one's recorded objects instead of the replacing
ones. Before pull request 781 the condition held the name's own bytes, and the second one kept its replacements. The
same happens to every name that keeps the same ASCII characters around at least one byte outside printable ASCII; to
any other name that holds such a byte, where the managed name is wholly outside ASCII, such as `проект`; and to any
text of one character or more in the place of a run such as `ß`, `strange` beside `straße`, so that beside a
folder named `ß` alone it happens to every name that does not start with a dot, `lib` among them. Where the managed Git
directory is a separate one with such a name, an ordinary checkout named `worktrees` in a folder whose name fits is
matched too. A path whose other components differ, or that has another number of components, is not affected.

## What the change that takes this up should do

Ask the filesystem whether two spellings name one directory, instead of matching names by a pattern. No pattern can
tell another spelling from a neighbour.
