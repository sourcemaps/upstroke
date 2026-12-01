---
id: PR466-AMENDED-CRITERIA-RAW-IN-ANSWER-PROMPT
severity: P2
disposition: deferred
category: correctness
pr: 466
reviewed_sha: d9153fa193dd0eeec6d368f97e4361404e1a75c1
location: src/interaction.rs:216
provenance: pre_existing
first_bad:
guard: the change that takes up PR466-AMENDED-TITLE-RAW-IN-NOTIFICATION and prints every displayed line of a question's context through util::terminal::one_line
---

## Failure sequence

A task's acceptance criterion holds a control character, a tab for one. The criterion is in the plan the run started from, or in an edit file applied with `upstroke resume --amend`. The task's failure parks the run on a question, whose context lists each criterion as it is (`src/engine/coordinator.rs:1415`). `upstroke answer <question>` prints that context to stderr before it reads the answer (`src/main.rs:526`), through `src/interaction.rs:216`, so the character reaches the terminal. Master `ee38957d` does this for a criterion from the plan: its own binary printed `- align`, a raw tab, then `columns`. The edit file is a second entrance of the same kind, and the same text reaches another of master's sinks than the one PR466-AMENDED-TITLE-RAW-IN-NOTIFICATION records.

## What the change that takes this up should do

Print what `upstroke answer` displays of a question's context through `util::terminal::one_line`, line by line, in the same change that takes up PR466-AMENDED-TITLE-RAW-IN-NOTIFICATION, with a test that a control character in a criterion is shown as text by the answer prompt. Then delete this file.
