## 7. Core data model

The types are `Plan`, `Task`, `WorkerProfile`, `Outcome`, `Question` and `Verdict` in `src/ir.rs`. What they promise:

- A **plan** records its source: the adapter's id and the hash of the original text. It carries its tasks and the artifacts that pass between them, such as the conventions brief, the decisions record and contracts.
- A **task** has an id, a kind (design, implement, fix, refactor, test, docs or chore), a title, a body, dependencies, acceptance criteria and path hints. Path hints are globs, for blast-radius routing and to predict overlap. The designer's suggested tier is advisory; the minimum tier (`min_tier`) clips the chain start (binding).
- A **worker profile** is an optional pin. Tiers bind late by default; a pin forces one agent, model and pool for a tier. Its permissions are `Edit` or `ReadOnly`. Effort comes from the role policy, then the pin, then the tier's default, and every built-in adapter states it explicitly.
- An **outcome** ends as `Completed`, `AgentError`, `Timeout` or `RateLimited`. The engine captures the diff itself. Cost is API-equivalent, as the agent reported it.
- A **question** is `Unblock`, `ApproveSpend`, `Continue` or `Clarify`. Exactly the tasks it names park.
- A **verdict** passes or fails with its reasons and the changes it requires, and can say that a person is needed.

### Task state machine

```
Pending ─► Ready ─► Running(attempt n, rung r) ─► Gating ─► Reviewing ─► Done
              ▲            ▲                         │           │
              │            │        feedback         │           │
              │            └──(retry same rung ──────┴───────────┘
              │            │   or escalate rung+1)
              │            ▼
              │      AwaitingInput ◄─── question raised (parks THIS task only)
              │            │ answer event
              │            ▼
              └──────── Ready (re-enters queue)

   chain exhausted ─► escalate to HUMAN (a question) ─► answered ─► retry
                                                     └─ declined ─► Failed ─► dependents Blocked
```

v0.2 replaces the terminal edge with `Reviewing ─► AwaitingMerge(candidate) ─► Merged | AwaitingRepair(fix task)`. There is no pre-merge `Done`: **dependency readiness is `Merged`** — a dependent's worktree must branch from an integration head that already contains its dependencies' code. `Ready`, the attempt phases, and `MergeVerifying` are derived views; the durable fold stores candidates, repair lineage, and the one prepared merge transaction (decided 2026-08-12; the shipped protocol is in §15).
