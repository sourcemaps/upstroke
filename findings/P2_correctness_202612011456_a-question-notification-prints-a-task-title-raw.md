---
id: PR466-AMENDED-TITLE-RAW-IN-NOTIFICATION
severity: P2
disposition: deferred
category: correctness
pr: 466
reviewed_sha: 8e52645aeed6e30f53fdb5e6c695a381e2929450
location: src/interaction.rs:247
provenance: pre_existing
first_bad:
guard: the change that prints a notifier's lines through util::terminal::one_line
---

## Failure sequence

A task's title holds a control character, a tab for one. The title is in the plan the run started from, or in an edit file applied with `upstroke resume --amend`. A later question for that task takes the title into the first line of its context (`src/engine/coordinator.rs:1368`), and the command-line notifier writes that line to stderr as it is (`src/interaction.rs:247`), so the character reaches the terminal. Master `5bd9f5dd` does this for a title from the plan. The edit file is a second entrance of the same kind.

## What the change that takes this up should do

Print the notifier's lines through `util::terminal::one_line`, with a test that a control character in a title is shown as text. First list every other place a question's context reaches a terminal (what `upstroke answer` displays, `status`, the run-end report) and say of each whether it is clean. One that is not goes into the same change or gets a finding of its own.
