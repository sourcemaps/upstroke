---
id: STATUS-INTERRUPTED-HINT-DROPS-A-COMMAND-LINE-CEILING
severity: P3
disposition: deferred
category: correctness
pr: 472
reviewed_sha: 4c58f99f4fb7a9a78b0289d148a38b05a56cf8e8
location: src/engine/topology/observe.rs:261
provenance: pre_existing
first_bad: cdf87556e20b5e6f511f428b581a59e8f84ef5f0
guard: a status test whose run was resumed with --budget and cut after run_resumed, asserting that the hint keeps that ceiling or says that it is not kept
---

# Status tells an interrupted run's operator to resume without the ceiling the last resume was given

## Failure sequence

1. A run stops, and is resumed with `--budget <usd>`. The resume appends `run_resumed` and is then
   cut off, or refused after its recovery appended it.
2. `upstroke status` reads the run as not running and with no outcome, and prints
   `state: interrupted — this run stopped without finishing. Continue it with:` and the fixed hint
   `upstroke resume <id>` (`src/engine/topology/observe.rs:262-266`).
3. `run_resumed` records no ceiling: `RunResumed4` holds an incarnation, a runner policy, the
   probed agents and a version (`src/topology/events.rs:520-525`), so the hint cannot carry the
   `--budget` the last resume was given.
4. Followed as printed, the resume's run ceiling is `[budgets] run_usd` alone, or none when the
   configuration sets none: `effective_budgets` takes `run_usd: flag.or(configured.run_usd)`
   (`src/engine/preflight.rs:323-335`).

Seen on the real `upstroke resume --amend` run of 2026-12-01, run `01M8SWV96GKAGDYQBXJWH8N9H6`.
The note `~/selfhost-kit/evidence-unfiled/status-interrupted-hint-drops-a-command-line-ceiling.md`
records that after its budget stop a `resume --budget 0.25 --amend <file>` was refused by the
fold after its recovery had appended `run_resumed`
(`~/selfhost-amend-realrun-20261201/evidence/refusals/r3-resume-amend-refuse-merged.txt`). `status`
then printed the interrupted state and `upstroke resume 01M8SWV96GKAGDYQBXJWH8N9H6`, with no
`--budget` (`~/selfhost-amend-realrun-20261201/evidence/before/status-after-r3.txt:25-26`).

The #465 fix lane, #472's, witnessed it with one scratch test on #465's base `830403f5` and on
master `4c58f99f`: a run stopped at `--budget 0.015`, resumed with `--budget 1.0`, its log cut
after `run_resumed`. Both print `state: interrupted` and the hint with no `--budget`
(`~/selfhost-fix465-20261202/witness/w1-base.log:38-42`,
`~/selfhost-fix465-20261202/witness/w1-master.log:51-55`, with `SHA256SUMS` beside them). A resume
interrupted for any other reason after its `run_resumed` reaches the same state, by the note.

## On master

At `d62550f1` the hint is the same fixed line. The note gives `cdf87556` (2026-11-02, S10) as the
commit since which it is unchanged. It is another function and another rule than
`PR465-TASK-STOP-HINT-OVERRIDES-RUN-CEILING`, which was about which flag the advice for a recorded
budget stop names.

## What the change that takes this up should do

Decide first, as the note asks: either the log records the ceiling a resume was given (a new
`run_resumed` field, a schema question), or the hint says that a ceiling given on the command line
is not kept and must be given again. Hold it with a status test whose run was resumed with
`--budget` and cut after `run_resumed`, asserting that the hint keeps that ceiling or says that it
is not kept.
