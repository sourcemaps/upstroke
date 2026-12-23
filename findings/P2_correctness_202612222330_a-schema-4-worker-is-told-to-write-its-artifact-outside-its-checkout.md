---
id: PR796-ARTIFACT-ORDER-OUTSIDE-THE-CHECKOUT
severity: P2
disposition: deferred
category: correctness
pr: 796
reviewed_sha: a67772e4fddcc6577dcdc06b3338a21317240540
location: src/engine/attempt.rs:622
provenance: pre_existing
first_bad:
guard: a change of its own to where a schema-4 worker leaves an output artifact
---

# A schema-4 worker is told to write its output artifact outside its checkout

## Failure sequence

1. A plan has a task with `out=`, or declares no artifact at all and has a design task: the first
   design task then gets the artifact `conventions-brief`.
2. A schema-4 run gives the task's worker a checkout of its own. The prompt tells the worker to
   write the artifact to a path under the run's `.upstroke` folder, which is outside that checkout.
3. An Antigravity worker that follows the order has the write denied, and a denied action fails the
   attempt. The next attempt gets the same order. This was measured on Linux with `agy` 1.6.2 and
   1.6.3. For the other agents it was only read, not measured: Claude Code's settings deny every
   write to an `.upstroke` folder, so there the order contradicts the settings as well.
4. If a worker leaves the artifact out, a later task that needs it is told that the earlier task did
   not leave one.

## What the change that takes this up should do

Tell the worker to leave the artifact in its checkout, and have the engine take it out when it
captures the change, as it does with `.upstroke-resolved`. The worker then needs no write outside
its checkout under any agent.

Until then a schema-4 run and `upstroke validate` refuse a plan in which an Antigravity worker could
get such a task (`check_worker_artifacts` in `src/validate/checks.rs`), and a merge repair of such a
task does not offer Antigravity (`offered_agents` in `src/engine/topology/repair.rs`). That change
removes both parts, and with them:

- in `design/09_design_plan_ingestion.md`, the sentence that begins with "One refusal depends on the
  agent";
- in `design/16_design_agent_adapters.md`, the paragraph that begins with "This also reaches output
  artifacts";
- in `README.md`, the sentence that begins with "A run is refused if an Antigravity worker could get
  a task".
