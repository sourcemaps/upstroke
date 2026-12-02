---
id: PR472-LEGACY-RESUME-IGNORES-BUDGET-FLAG
severity: P2
disposition: deferred
category: correctness
pr: 472
reviewed_sha: d24a9067c2bbd5160960e2ff9304d58f4f343e0e
location: src/engine/resume.rs:121
provenance: pre_existing
first_bad:
guard: an engine test that resumes a legacy run stopped at its configured run ceiling with a higher budget flag, asserting that the run continues past the configured ceiling or that the resume refuses the flag
---

## Failure sequence

A legacy run (log schema 1 to 3) stops at its run ceiling, and its run-end report gives `upstroke resume <id> --budget <usd>`. The legacy resume builds the run's options from its own (`src/engine/resume.rs:121`): it copies the config path, the pools path and the other options, and not the budget, so the `--budget` it is given is never read. With `[budgets] run_usd` configured, the resume stops again at once at the configured ceiling: both of #472's reviewers showed this on #472's head and on its base, with `resuming_with_a_higher_ceiling_continues_the_run_the_budget_stopped` changed to configure `run_usd` (`BudgetExceeded` where `Complete` was wanted). With no `run_usd` configured, the resume runs under no run ceiling at all: that is read from the code, and the same test passes with its `--budget 10` unread. This is the base's behaviour; #472 prints no note on a legacy run because of it.

## What the change that takes this up should do

Make a legacy resume read its own `--budget` as a schema-4 resume does, or refuse the flag on a legacy run and change the advice a legacy run-ceiling stop is given. Add the guard this file names. Then delete this file.
