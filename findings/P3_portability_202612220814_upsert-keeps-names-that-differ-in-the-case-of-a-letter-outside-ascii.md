---
id: PR781-WINDOWS-UPSERT-KEEPS-UNICODE-CASE-DUPLICATES
severity: P3
disposition: deferred
category: portability
pr: 781
reviewed_sha: 0e8151a2e7f3a9ab8545f78753f8385827616d7b
location: src/runner/host/environment.rs:514
provenance: pre_existing
first_bad:
guard: the next change to the host runner's environment on Windows
---

## Failure sequence

With `KeyCase::Insensitive`, a base that holds `CAFÉ` and then `café`, and an overlay that sets `CAFÉ`: `same_key`
compares ASCII letters without case and every other byte exactly, so `upsert` leaves both entries, sets the first,
and the old value is last. Windows compares names without case beyond ASCII, so a child there may receive the old
value. The vector was measured on Linux with the setting for Windows; no Windows child was started. None of the
names the runner sets for itself holds such a letter.

## What the change that takes this up should do

Compare names as Windows does, with its ordinal comparison that ignores case, and test it with a child on Windows.
