---
id: PR475-WARNING-POOL-NAME-COLLISION
severity: P3
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a20541431c68d6b7bc7d5d45a8d41c4754d82508
location: src/tracker.rs:325
provenance: introduced_by_feature
first_bad: dc7c9a2e97263940f30a92f9adb1972e1f5c49ae
guard: a read_windows test giving two pools whose names differ by an escape a misspelled key each, expecting two different warnings
---

## Failure sequence

One pool is named `é` and another with the six characters `é`, and each misspells `profile` as `profiel`. `read_windows` escapes each warning above ASCII and keeps a backslash as it is, so the first name's warning is escaped into the second's text: `upstroke capacity --windows` prints the same warning for both, and the operator cannot tell which pool's profile was ignored. The document keeps the two apart, since its JSON writes the backslash doubled. Pull request 475's review reported it at the reviewed commit, and the operator's triage reproduced it there; plain `capacity` prints the two warnings apart.

## What the change that takes this up should do

Escape a warning so that two different texts never print as the same line, and add the guard this file names. Then delete this file.
