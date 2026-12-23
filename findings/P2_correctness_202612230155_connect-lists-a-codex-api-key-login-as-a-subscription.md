---
id: CONNECT-LISTS-A-CODEX-API-KEY-LOGIN-AS-A-SUBSCRIPTION
severity: P2
disposition: deferred
category: correctness
pr:
reviewed_sha: a4716312fc94bf1380bcb378bedf3fbc9202f5e8
location: src/agent/codex/output.rs:161
provenance: pre_existing
first_bad:
guard: the repair in the pull request that files this record
---

# `upstroke connect` lists a Codex login by API key as a subscription

Found on 2026-12-21 by reading the code, while paid pools were being planned.

## Failure sequence

    Codex is signed in with an API key, so every call is paid by the token
    -> `codex login status` says so, and `parse_login_status` recognises it
    -> it writes a note and leaves the pool kind empty
    -> `pool_for_agent` fills an empty kind with its default, which for Codex is a subscription window
    -> the pools file says `kind = "subscription-window"` for a pool that costs money

The note above the pool says that the kind is a default. The capacity handler reads the kind, not the note, so it treats
a paid pool as an included one.

## Repair

When the login status names an API key, set the kind to `api-key`, and let the note say that the pool is metered dollars.
A login that does not say how it pays keeps the default and its comment.
