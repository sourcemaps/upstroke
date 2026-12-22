---
id: PR782-NAMED-SKILL-TEXT-REACHES-THE-PROMPT
severity: P2
disposition: deferred
category: security-trust
pr: 782
reviewed_sha: 0018e60488687d88a821a4541f05f6b4d58e4532
location: src/agent/codex.rs:350
provenance: pre_existing
first_bad: f27020d6102320d82c4673e2bf77da7aae29aafe
guard: the change that gives a Codex attempt no skill of the repository, by a Codex setting that covers a named one or by keeping the name out of the prompt; design section 20's sentence on named skills changes with it
---

# Text in a Codex prompt can bring in a skill of the repository

## Failure sequence

1. A repository, or the change under review, holds a skill for Codex.
2. Text that reaches an attempt's prompt names that skill as `$name`. A reviewer's prompt holds the
   change itself, inside a fence (`src/review/prompt.rs:79-88`). A change can bring the skill and
   name it itself, so no operator has to act.
3. Codex adds the skill's text to its request as a message of its own, beside the engine's prompt.
4. So text of the repository stands outside the fence, where the prompt's sentence that fenced text
   is not an instruction does not reach it.

No program starts, and the sandbox and the approval policy stay as the engine names them.

Every attempt passes `skills.include_instructions=false`, which takes away Codex's list of skills
and the instruction to use one that fits. It does not cover a skill the prompt names.

## Measured

Linux, codex-cli 0.177.1, 2026-12-22, with a stand-in for the model service: a new attempt, a
resumed one, and one whose prompt names the skill, in both sandbox modes. Disabling a skill by its
name or by the path of its file kept its text out; no setting tried covers every skill of a
repository.

Not measured: whether a real model follows such a text, macOS, Windows, other Codex versions.

## Why it is open

Rulings r438 and r439 deferred it, as an exception to step 5 of `MAINTAINING.md`, under the owner's
words of 2026-12-22T00:21:08Z: "for all decisions use opus on max, or astra on max". The owner did
not accept it personally. The reason: Codex 0.177.1 has no setting that covers a skill the prompt
names, and pull request 782 did not cause the point. To undo the deferral, make this the next fix
of the Codex adapter.

## What the change that takes this up should do

Keep a repository's skill out of the request whatever the prompt says, for writers and reviewers,
new and resumed. Show it on the requests Codex sends, not only on the argument list. If a list of
the repository's skills is how it is done, say what happens to a skill the attempt itself adds.
