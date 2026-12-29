---
id: PR851-HARD-BLOCK-SKIPS-QUESTIONS
severity: P2
disposition: deferred
category: liveness
pr: 851
reviewed_sha: fe1408d305224e45367cde1289efd0bd9184210b
location: src/engine/topology/run/questions.rs:85
provenance: introduced_by_feature
first_bad: a90b242eecd3bd04d9d057066606550f5bf97d17
guard: the change that lets a hard block go on past a refused answer, with a test in which polling finds neither answer
---

# A refused answer ends a hard block before later questions are asked

## Failure sequence

1. A run has no other work left, and two questions are open, A before B. Polling has found no answer
   to either, so the hard block waits for A.
2. A person picks a Codex model for A that the CLI's list doesn't support, at the terminal or by a
   published answer.
3. `answer_for` returns the refusal as an error, and `hard_block` in
   `src/engine/topology/run/operator.rs` ends the command.
4. B is not asked in this command, even if its answer is published by then.

## What is known

- Nothing is lost. No event is written, both questions stay open, and a published answer stays on
  disk. The next resume polls first, so it records B's published answer.
- A refusal that polling has seen is no problem: `TopologyRun::admitted` puts its question last.
- Without a model check at the answer, as before pull request 851, the command would have recorded
  the answer and gone on.

## What the change that takes this up should do

Keep the first refusal in the hard block, ask the remaining questions, and return the refusal only
when no other answer can be recorded. Correct the sentence on this in design 17.
