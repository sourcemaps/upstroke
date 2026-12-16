---
id: W474-05
severity: P3
disposition: deferred
category: correctness
pr: 474
reviewed_sha: 8e079cf92546417496fce01917ca63e31fb6f4e7
location: src/tracker/windows.rs:175
provenance: introduced_by_feature
first_bad: 4e401d5691a13c1b0c4a251add1f6b53472f44aa
guard: a document test rendering an empty document whose asked_at is 253402300800, asserting that the renderer refuses it, or that every time it prints is read back by the repository's RFC 3339 reader
---

## Failure sequence

The document's `asked_at` is a public u64 that the judge's date range does not bound. An empty document whose `asked_at` is 253402300800 renders with success (`src/tracker/windows.rs:175`) and prints `10000-01-01T00:00:00Z`, which the repository's own RFC 3339 reader, `unix_from_rfc3339`, refuses for its five-digit year; the document's notes (`docs/internals/tracker/windows.md`) promise the form `YYYY-MM-DDTHH:MM:SSZ` for every time the document holds. The frontier review of pull request 474 reported it at the reviewed commit, and the operator's triage reproduced it there with the reviewer's witness test, which fails with that time in its message.

## What the change that takes this up should do

Keep every time the document prints inside the four-digit years its notes promise: refuse to render a document whose `asked_at` is later than 9999-12-31T23:59:59Z, or bound it where it is set. Add the guard this file names. Then delete this file.
