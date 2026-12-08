---
id: R163-EXPORT-WARNING-LINE-RAW
severity: P3
disposition: deferred
category: correctness
pr: 460
reviewed_sha: 800be136cc664d80937c9b796f6ff2146154e508
location: src/main.rs:417
provenance: pre_existing
first_bad:
guard: a fix of its own that prints each warning through the same escaping as the error line
---

# The export's warning line prints a path raw

## Failure sequence

1. The repository's path holds a control character, and a run's log has a torn tail.
2. `upstroke export-decisions <run-id>` collects a warning that names the log by
   `events_path.display()`.
3. The command prints it as `warning: {warning}` with no escaping, so the character reaches the
   terminal raw; at `ee38957d` the `error:` line escapes the same path, while at `800be136` it
   printed the error raw as well (`src/main.rs:251` there).

Recorded by ruling r163's continuation 1
(`~/selfhost-rulings-20261113/r163-terminal-controls-fix-approach/decision-c1.md`, under "Cost and
risk": "The `warning:` line stays raw: one more row for the fifth findings pull request."), which
took the line out of #460, cut from `800be136`. Read, not run.

## On master

At `ee38957d`, `src/main.rs:431` prints `eprintln!("warning: {warning}")`. The schema-4 warning
names `events_path.display()` (`src/export.rs:331-336`); the schema-3 torn-tail warning is built by
`torn_tail_warning` (`src/events/log.rs:653`) and collected at `src/export.rs:147`. The `error:`
line goes through `error_text`, which escapes each line.

## What the change that takes this up should do

Print each warning through the same per-line escaping as the error line, with a test of a warning
whose path holds a control character.
