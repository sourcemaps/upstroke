---
id: RELEASE-JOBS-RESTORE-A-SHARED-BUILD-CACHE
severity: P2
disposition: deferred
category: security-trust
pr: TBD
reviewed_sha: 04355e9fc823bcee2be8301557e5b387948ff21f
location: .github/workflows/release.yml:709
provenance: pre_existing
first_bad: a9d55c17f5667289a32c8c61ae5695d6a40fb52e
guard: the change that builds the release archives and the crate without a cache
---

## Failure sequence

The jobs `binaries` and `crates-io` of the release workflow restore a build cache with the action Swatinem/rust-cache before they build. A run for a version tag can read any cache entry that a run on `master` saved. The action finds an entry by the beginning of its name, so an entry from an earlier run is restored even where the full name differs.

An earlier run on `master` saves an entry that holds a wrong or tampered file, for example a compiled dependency or a program in Cargo's own folder for programs. The run for the tag restores it and builds with it, and nothing verifies what is in the entry. What is published can then hold something that does not stand in the tagged source.

## What the change that takes this up should do

Delete the two steps, so that both jobs build from scratch, and let the release test refuse a cache in every job that ships. The jobs that only test can keep their caches: a bad entry there could falsify a test, not a shipped file.
