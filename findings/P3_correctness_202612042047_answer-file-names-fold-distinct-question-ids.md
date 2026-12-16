---
id: ANSWER-FILE-NAMES-FOLD-DISTINCT-IDS
severity: P3
disposition: deferred
category: correctness
pr: 435
reviewed_sha: d62550f1f7779ac683594f003b1b9d931f1d82bc
location: src/interaction.rs:138
provenance: pre_existing
first_bad:
guard: an interaction test with questions q:blue and q-blue, asserting that an answer to one is not read as the other's
---

# Answer file names fold distinct question ids

## Failure sequence

1. A run has two questions whose ids differ only in characters outside letters, digits, `.`, `-`
   and `_` (`q:blue` and `q-blue`), or agree in their first 64 characters.
2. `answer_path` names an answer's file `<filename_component(id)>.json`
   (`src/interaction.rs:137-139`).
3. `util::filename_component` maps every such character to `-` and truncates the result to 64
   characters (`src/util.rs:55-71`).
4. Both ids name `q-blue.json`: an answer published for `q:blue` reads as `q-blue`'s, and an
   answer to `q-blue` finds its file taken.

## What the code does

- `src/util.rs:55-71`: each character outside `[A-Za-z0-9._-]` becomes `-` (`:58-64`), the result
  is cut at 64 (`:66`), and a name that is empty once `.` and `-` are trimmed becomes `x`
  (`:67-69`).
- `src/interaction.rs:137-139`: `answer_path` joins `<filename_component(id)>.json` onto the
  directory.
- `src/interaction.rs:128-135`: `write_question` names the question's own payload by the same
  function, so the question files fold the same way (read, not exercised).

## Where it was seen

#435 (`upstroke decide`, closed unmerged on 2026-11-29), round four, frontier pass at its head
`4ab46b80`, witness `r435_identity_answer_names`: an answer published for `q:blue` through
`upstroke answer`; `decide q-blue` then refused as already answered, before any reviewer request
(`~/selfhost-d1-20261125/evidence/review-frontier-4ab46b8.md:86`). #435's triage named it
`PR435-ANSWER-LOOKUP-NAME-COLLISION` and graded it P2 as that pull request's reader, noting that
the file-name mapping predates the pull request, per the frontier
(`~/selfhost-d1-20261125/evidence/round4-triage.json`, `distinct[8]`, SHA-256
`3cb3366dd866bd56fa8506d9065efc13a6cb688f7f2ba5ba7601eec119a6530f`). Ruling r182's design note
lists it among master's own, filed and not fixed
(`~/selfhost-rulings-20261113/r182-research-agents-design-note/decision.md:198`); its records
worker wrote it up on master `a35414ea`, and every line cited here is the same at `d62550f1`.

## What is established, and what is not

- Established on master `d62550f1`: `q:blue` and `q-blue` map to one answer file name
  (the lines above).
- Established on #435's head: an answer to `q:blue` was read as `q-blue`'s.
- Not established: a route on master that puts two such ids in one run.
  *Inferred, not established:* the engine mints question ids only as `q-` and a ULID
  (`src/interaction.rs:124-126`), so it needs a log with hand-written ids.
- Graded P3 here. The note leaves master's grade to the findings pull request; #435's P2 graded
  that feature's reader, and no route on master to two such ids is established.
- `SWEEP-CONFIG-PARSE-011`
  (`findings/P3_correctness_202609042354_gate-log-name-folds-distinct-names.md`) records the same
  fold for gate log names through the same function. The question resolver's case fold,
  `QUESTION-RESOLVER-FOLDS-CASE-AND-KEEPS-THE-LAST-MATCH`, is the other side of the same identity.

## What the change that takes this up should do

Name an answer file by an encoding that keeps distinct ids distinct, or refuse a run whose question
ids collide under `filename_component` before any answer is written; say which in
`docs/internals/interaction.md`, with a test that holds questions `q:blue` and `q-blue` and asserts
that an answer to one is not read as the other's.
