---
id: PR699-UNKNOWN-SPEND-BUDGET-ROUTES-UNBOUNDED
severity: P2
disposition: deferred
category: correctness
pr: 699
reviewed_sha: 63bd3056cd21c51e19686e81bcc1e348b832c983
location: src/capacity/handler.rs:1197
provenance: introduced_by_feature
first_bad: ea3265185c60b40545ea288305a35a1d82911b42
guard: PR 5b, before any production caller passes standings to the capacity ledger
---

## Failure sequence

A `Credits` or `ApiKey` pool has a numeric `monthly_allowance`, no priced local draw and no provider spend report, and is not held -> the capacity report gives its `PoolSpec` a `monthly_allowance_micros` and `monthly_spent_micros: None` -> `pool_standing` builds its `(Month, Budget)` bucket with no reading -> `PoolStanding::from_calibrated` skips that bucket and returns policy `Budgeted` with `StandingReading::Unavailable` -> `route_fit` finds no fresh bucket and returns rank 2, and `decide_session` grants a bound session, because both read the allowance and the unsettled draw only through a fresh bucket -> five requests expecting 2.00 USD each are all granted against a 0.40 USD allowance, where the same pool with spend known to be 0 grants the first and denies the second `pools-exhausted`. Slot holds, ranking and the 4,096-open-grant limit still apply. The pooled report classes the same pool as missing coverage.

Not executed: the review gave this sequence from the source, and no test runs it. At the reviewed head only tests pass standings. `capacity serve` calls `Ledger::decide` with none, so the listener cannot reach this state.

## What the change that takes this up should do

Land before, or with, the first production caller of `Ledger::decide_with_standings`. Decide in §13 and §27 first what a budgeted pool with unknown spend is worth to admission: blocked, or bounded by its allowance less the ledger's own unsettled draw, in ordinary and session placement alike, and consistent with the pooled report. Add tests for a budgeted pool with `monthly_spent_micros: None` in both placements. Remove the §13 sentence that names this id, and delete this file.
