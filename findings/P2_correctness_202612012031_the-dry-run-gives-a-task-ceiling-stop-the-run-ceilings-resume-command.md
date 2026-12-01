---
id: PR465-TASK-STOP-HINT-OVERRIDES-RUN-CEILING
severity: P2
disposition: deferred
category: correctness
pr: 465
reviewed_sha: afe16804d4f6620802082d36d1d2660aeca59677
location: src/amend.rs:98
provenance: introduced_by_feature
first_bad: db03428fc012046fac2a18127d4252be08ce2dbe
guard: the change that names --budget in the dry run's advice only for a stop at the run ceiling, with a test that gives the dry run a stop at a task ceiling
---

# The dry run gives a stop at a task ceiling the run ceiling's resume command

## Failure sequence

1. A run stops at its task ceiling (`[budgets] task_usd`).
2. `upstroke amend <run> <file> --dry-run` names `upstroke resume <id> --budget <usd>` as the way to
   continue, the command the run-end report names for every budget stop.
3. `--budget` replaces the run ceiling only.
4. Followed with `task_usd` raised and the new task ceiling given as `<usd>`, the resume stops at a
   run ceiling of $0.015, where #465's base, whose dry run named the plain `upstroke resume <id>`,
   completes the run.

Reproduced by #465's lane on its head `afe16804`: the regression lens's edit of
`a_task_budget_stop_projects_the_task_it_names` follows the printed command; it passes on the base
`830403f5` and fails on the head, exit 101, with
`BudgetExceeded { budget: Run, limit_usd: 0.015, spent_usd: 0.03, task: "" }`
(`~/selfhost-amend-fixes-20261201/evidence/triage-2/task-stop/`, with `SHA256SUMS`). Raised by
#465's second review pair, `https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301007`
(frontier) and `https://github.com/sourcemaps/upstroke/pull/465#issuecomment-7311301729` (regression
lens); #465's ledger, merged with it as `5bd9f5dd`, carries it `deferred`.

## On master

`src/amend.rs` is the same at `ee38957d` as at `afe16804`. Its lines 97 to 103 choose the advice:
`RunOutcome::BudgetExceeded` gives `RunReport::budget_resume_command(&id)`, which formats
`upstroke resume {run_id} --budget <usd>` (`src/engine/report.rs:876-878`), whichever budget stopped
the run. Master's own part: the run-end report's arm for a budget stop prints the same command after
"raise the ceiling and continue with:" (`src/engine/report.rs:1055-1061`) for every budget kind.

## What the change that takes this up should do

Name `--budget <usd>` only for a stop at the run ceiling, read from the stop's recorded budget kind,
and give a stop at a task ceiling advice that does not replace the run ceiling, in the dry run and
in the run-end report alike; with a test that gives the dry run a stop at a task ceiling and follows
the command it prints.
