---
id: PR475-OVERRIDE-CHECK-NAMES-THREE
severity: P2
disposition: deferred
category: correctness
pr: 475
reviewed_sha: a3bc646f888928edc2b3c1a6234beb5ec5b2908e
location: src/tracker/windows.rs:311
provenance: introduced_by_feature
first_bad: 227c435b65cf06785fb521daa18e6d2a6d507228
guard: for each name added to the window reader's refusal, the reader's override test takes it alone, with an empty value, and in lower case under the case-insensitive match, and asserts that no pool is asked and no runner is built
---

## Failure sequence

`upstroke capacity --windows` asks no pool while a variable named `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY` or `CLAUDE_SECURESTORAGE_CONFIG_DIR` is present (`src/tracker/windows.rs:311`), and starts each account's Claude Code with the environment it read less every name beginning `CLAUDE` or `ANTHROPIC`. Claude Code (2.1.334 and 2.1.335) lists further variables as credentials or as choosing one: `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_PROFILE`, `ANTHROPIC_CONFIG_DIR`, `ANTHROPIC_FEDERATION_RULE_ID`, `CLAUDE_CODE_OAUTH_REFRESH_TOKEN`, `ANTHROPIC_FOUNDRY_API_KEY`, `ANTHROPIC_FOUNDRY_AUTH_TOKEN`, `ANTHROPIC_AWS_API_KEY` and `AWS_BEARER_TOKEN_BEDROCK`; others choose a provider. None of these stops a read, and each reaches a worker as it reaches every agent start (`src/runner/host/environment.rs:419`), so with one exported a worker can run on another login, store or provider than the one whose windows were read. The frontier review of pull request 475 reported the case of `CLAUDE_SECURESTORAGE_CONFIG_DIR` at the reviewed commit as CW-01; ruling r198 graded it P2, that name now stops a read, and this file holds the other names. Read in the vendor's code, not run.

## What the change that takes this up should do

Add a name to the reader's refusal only with two things in hand: the vendor line showing that the name changes a worker's credential, store or provider beside a profile, and a names-only listing showing that a Claude Code session does not hand it to its children, so that the refusal does not stop every read made from such a session. Name it in design 13's sentence and the reader's notes with the refusal. Add the guard this file names. Then delete this file.
