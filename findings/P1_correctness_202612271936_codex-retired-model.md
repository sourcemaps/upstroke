---
id: RETIRED-CODEX-MODEL-BLOCKS-EVERY-CODEX-RUN
severity: P1
disposition: deferred
category: correctness
pr: TBD
reviewed_sha: 01a5d7f54d13370db6ac6e28c799d9173619348d
location: src/agent/codex/probe.rs:269
provenance: pre_existing
first_bad: 9efe71420821f5c838003316c253b6160a88428b
guard: the change that checks the Codex models a run binds, at the effort they run at, in place of every catalogued model, with tests of each role, of a retired model and of a saved run
---

# A model that OpenAI has retired blocks every run that needs Codex

## Failure sequence

1. OpenAI retires a model that Upstroke's catalogue names, and the Codex CLI stops listing it in
   `codex debug models`.
2. `validate_model_efforts` in `src/agent/codex/probe.rs` demands that this list holds every
   catalogued Codex model, each with all five effort levels.
3. The Codex probe fails. A run whose worker or reviewer is Codex can't start, and a saved one can't
   go on, whatever Codex model it uses.
4. In a run of schema 1 to 3, the independent Codex reviewer can be dropped instead, when the missing
   model is one of the two that were known first. The run then reviews with the model that wrote the
   change.

## Evidence

Read in the code at `reviewed_sha`. Codex CLI 0.177.1 lists `gpt-5.6-sol` as hidden, with a
retirement date of 23 December 2026 and a successor. It still listed the model on 26 December. No
list without the model has been seen yet.

## What the change that takes this up should do

Read what the CLI lists, and check only the models that a run binds, each at the effort it runs at:
before a new run is created, before a saved one goes on, and before an answer that picks a new
binding is recorded. Never put another model in place of a retired one. A saved Codex pool must not
be lost because the list has changed.
