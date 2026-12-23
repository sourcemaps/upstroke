---
id: CODEX-KEEPS-ITS-OWN-SANDBOX-UNDER-THE-CONTAINER-RUNNER
severity: P2
disposition: deferred
category: correctness
pr: 782
reviewed_sha: 0018e60488687d88a821a4541f05f6b4d58e4532
location: src/agent/codex.rs:291
provenance: pre_existing
first_bad: f27020d6102320d82c4673e2bf77da7aae29aafe
guard: the change that makes Codex work under the container runner, or the one that takes the exception out of design sections 20, 21 and 26
---

# Under the container runner Codex is not started in the mode the design names

## Failure sequence

1. A run uses the container runner and gives a task or a review to Codex.
2. The design says that Codex then runs its `external-sandbox` mode, because its own sandbox cannot
   start inside a container of standard hardening (`design/20_design_safety_and_permissions.md:3`,
   `design/21_design_versioned_scope.md:23`, `design/26_design_merge_queue_protocol.md:482`).
3. The adapter picks the mode from the profile alone (`src/agent/codex.rs:291`): `workspace-write`
   or `read-only`, under either runner. Nothing under `src/` names `external-sandbox`.
4. So Codex tries to start the sandbox that the design expects to fail there.

## What is known

- **Read:** the adapter and the three design passages, at `0018e604`.
- **Not measured on codex-cli 0.177.1:** what Codex does in the container with these modes. The
  design's measurement is of 2026-08-11 and an older version.
- `codex exec --help` of 0.177.1 gives `read-only`, `workspace-write` and `danger-full-access` for
  `--sandbox`, and no `external-sandbox`.

## What the change that takes this up should do

Measure Codex in the runner's own container first, for a writer and a reviewer. Then make the
adapter and the three design passages say the same thing, and keep the exception, if it stays, to
the container runner alone.
