---
id: ANTIGRAVITY-STARTS-THE-PROGRAMS-A-CHECKOUT-NAMES
severity: P1
disposition: deferred
category: security-trust
pr:
reviewed_sha: f2c349f668b307376dd565e8d1f7e53e2a2b7046
location: src/agent/antigravity.rs:125
provenance: pre_existing
first_bad: 98622a29
guard: the pull request that files this record repairs it
---

## Failure sequence

1. The checkout an attempt runs in has, at its top, an entry named `.agents`, `.agent`, `_agents` or `_agent`. The repository may have committed it, or only the candidate under review may hold it.
2. `build` makes the command without looking at the checkout.
3. The Antigravity CLI reads that folder and starts the hooks, MCP servers and plugins it names, as the user. It does so in an edit attempt and in a read-only one, and it does not ask whether the user trusts the repository.

The settings the adapter passes bind the tools the model calls. They do not bind these programs. Design section 20 says that reviewers are read-only, and this breaks it.

Measured on 2026-12-22 with `agy` 1.6.2, a throwaway home and a local stand-in for the model service. No flag or setting found turns all of it off.

## Limits

- Only Linux was measured. macOS, Windows, a session signed in with an account, and a run in a container were not.
- Files that appeared in the checkout while the CLI was running started nothing in that process. They start with the next one in the same checkout.
- The entries `skills` and `rules` of such a folder started nothing. Their texts reach the model.
- No released version has the Antigravity adapter.

## What the change that takes this up should do

Refuse to build the command, for a worker and a reviewer, fresh or resumed, while one of the four names is a file or a link, is a folder that holds anything but `skills` and `rules`, or cannot be read. Refuse an extra argument that adds a folder too, because the CLI reads these names there as well.
