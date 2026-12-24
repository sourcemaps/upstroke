---
id: CODEX-AND-COPILOT-WORKERS-CANNOT-WRITE-AN-ORDERED-ARTIFACT
severity: P2
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 284e16c3097c0600016f62ccc133fdd98c89284c
location: src/engine/attempt.rs:622
provenance: pre_existing
first_bad: fffa73faebb0e63b4eb3e6e14c8008ccaf498346
guard: the change that gives a worker a place for its artifacts that it may write under every agent and both runners
---

# A Codex or Copilot worker cannot write the artifact its task orders

## Failure sequence

1. A plan has a task with `out=`, or names no artifact and has a design task, which then gets
   `conventions-brief`.
2. The prompt orders the worker to write the artifact below `.upstroke/runs/<run id>/artifacts/` in
   the user's repository. Since `first_bad`, `upstroke run` gives each task a worktree of its own, so
   that folder lies outside the worker's checkout.
3. Codex's `workspace-write` sandbox, or the Copilot CLI, refuses the write.
4. The task can still pass. A later task that needs the artifact is told that the earlier task did
   not leave one.

## What is known

Measured on Linux, without a network, against a local stand-in for the model service, with the
arguments upstroke gives a worker that may edit:

| CLI | Ways tried | In the checkout | The ordered artifact |
|---|---|---|---|
| `codex-cli` 0.177.1 | patch tool, shell command | written | refused |
| Copilot CLI 1.0.129 | `create`, `apply_patch`, a gate command with `>` | written | refused |

Read, not measured: the container runner withholds the run's folder from every worker
(`src/runner/container/exec.rs`), so no agent can leave an artifact there. macOS and Windows were
not measured.

## What the change that takes this up should do

- Give the worker a place it may write under every agent and both runners.
- Keep the artifact out of the captured change. Keep other tasks' artifacts, the run's log and the
  user's own checkout closed to the worker.
- Read an artifact only if it is a plain file.
- Repeat the table with the arguments the adapters have then, and test that an artifact reaches the
  next task's prompt.
