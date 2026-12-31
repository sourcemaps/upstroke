## 23. Risks and kill criteria

- **Competitive risks, kill criteria, and positioning** are maintained in the strategy record outside this repository (moved 2026-08-22); the engineering risks stay here.
- **Estimator fragility:** provider usage endpoints break silently; hence signals-first trust order, read-only capacity in v0.1, and log-parse fallbacks.
- **Catalog staleness:** model rosters churn monthly; unknown models are never auto-selected, the catalog ships with releases, and pricing-derived priors bridge gaps.
- **Adapter churn:** Copilot's CLI has removed flags without deprecation; probing at pre-flight and per-version pinning are load-bearing, not nice-to-haves.

### 23.1 Deployment model and the enterprise path (recorded 2026-08-10)

The model itself is in the strategy record outside this repository. These are the engineering
consequences that other documents rely on:

- **Per-seat deployment.** upstroke runs on a developer's own machine, subprocessing a CLI
  signed in as *that developer* — through corporate SSO where there is one. There is no
  service account and no shared credential; a fleet of shared runners under a service
  account is not built without written terms saying it may be.
- **An org-shared pool cannot be estimated from one seat.** Every §13 source except provider
  endpoints is local to the seat, so against an org-level pool each instance estimates a
  shared resource from a fraction of the evidence. `Remaining::AtMost` stays correct but
  degrades toward vacuous; the planned answer, not built yet, is a pool flag — an org-shared
  pool returns `Unknown` with a note naming why — not a better estimator. Provider endpoints
  are the only org-level signal and remain a hint, never a floor.
- **Two features already serve a team without being built for it.** Repo-level
  `upstroke.toml` is policy distribution (a required second opinion on `src/auth/**` is
  committed to git and reviewable in a PR), and `reserve` reads as headroom for colleagues
  exactly as it reads as headroom for one's own interactive work.
- **The engine's record is the auditable account of what agents did**: engine-owned
  commits, the append-only event log, the engine-captured diff as ground truth, the
  reviewer's model family recorded per attempt, narrow permissions, and per-pool cost
  attribution — on any host, pre-commit. This is what the self-hosting record's "pen"
  refers to.
- **A refined story maps onto the IR nearly 1:1** (key → `id`, story → `implement`, bug →
  `fix`, spike → `design`, acceptance criteria → `acceptance`, component → `path_hints`,
  blocked-by → `depends_on`), so backlog import is translation, not authoring: an importer
  under §9's posture, never HTTP of our own. Writeback is a `Notifier` over the event log.
  Refinement is to be measured by two numbers. **Question volume** counts the questions a
  run opened per story: a badly refined story parks on a recorded question naming what
  refinement failed to settle. **Conviction rate** is the share of those questions ruled
  `design_defect`, each citing the checklist item or precedent refinement skipped (§5). None
  of this is built: not the import, not the writeback, not the two numbers. A discovery is
  not a demerit (`48f2af7a:reviews/2026-09-14-o3-attribution-record.md`), so the rate cannot
  be gamed by punishing it.
- **Sequencing.** Prove the loop unattended (§21's acceptance run), use it on real work
  until it would survive a stranger's scrutiny, then build what real teams ask for. One
  cheap early check: confirm against real enterprise terms whether agent CLIs may run under
  anything other than a named seat.

### 23.2 What the first real runs measured (recorded 2026-08-10)

- **An attempt that passes its gates pays for review, so attempt count dominates cost — and §13's `conserve` framing names the wrong lever.** Measured on one task, same base commit and same reviewer, with only `attempts_per` differing: escalating on the first failure cost **$2.73** over two attempts, while retrying on the cheap rung cost **$3.21** over three, although that arm used the cheaper worker throughout. No review starts once the worker or a gate fails; when review runs, a frontier review costs the same whatever rung it judges, and it was 44–77% of spend across four runs, so one extra reviewed attempt costs more than one cheaper worker saves. What reduces spend is **fewer attempts**, which often means starting *higher*.
  - The cheap rung does recover: same-rung retry (§21(b)) succeeded on the third attempt in these cost runs, separate from §21's acceptance run. This is an argument about price, not capability.
  - The shape the data points at cannot be configured today: `attempts_per` is one number per kind, not per rung, so "one shot on the cheapest rung, a retry higher up" is a config change still to make.
  - **When cost has to come down _while the implementer is cheap_, the lever is the reviewer, not the worker**: a cheaper judge on early rungs. Make that trade deliberately: the reviewer rejected an emission that built clean and passed all 722 tests but was not a compile-time constant, and so would have failed CS0133 in a consumer's build. No gate configured here caught it.
  - Every run behind these numbers started at `small`, and the ones that succeeded landed at `small` or `mid`. Nothing here measures a frontier *implementer*. Review is a roughly fixed cost per reviewed attempt, while implementation grows with the tier and the work, so there the ratio must invert and implementation is the larger part. This project has no numbers for that yet. Review's share is a fact about cheap workers, not a law.
  - `AttemptRecord.usage` carries the tokens a CLI reports even when it reports no dollars, because a run that did not record its usage can never be re-measured.
- **The routing dataset is good, and the prize is smaller than it sounds.** In its favour: **escalation yields paired observations**. In these measured runs, `small failed → mid ok` put two models on an identical task, free as a side effect of the ladder, and its label meant passing every gate and an independent frontier reviewer. In general, review can be off or set to another tier, and the export marks an attempt `passed` whenever nothing failed. Only one direction is censored: when the cheap rung succeeds, nothing learns whether the expensive one would have, and buying those cells means running twice on purpose. Against it: **a perfect oracle is worth only the attempts it would have skipped, measured at 15–25% of spend**, and the doubt is about *features*, not sample count, since the task that defeated both cheap attempts read as trivial from its text and was hard because of the codebase's semantics.
- **The cheap test comes before building anything:** ask a frontier model to predict rung and cost against runs whose outcome is already known. If it is calibrated, ship that as a `--dry-run` step and drop the learned policy entirely.
- **A single-run A/B comparison of agent behaviour is not evidence.** Two runs of an identical configuration on one task produced two *different failure modes*, a review rejection and a parked question. The same reviewer, same model and same effort passed `u8::try_from(v).unwrap_or(100)` on one run ("not the prohibited panicking `unwrap`") and rejected it on another ("still an unwrap-family shortcut") (2026-08-11). So acceptance criteria naming a forbidden *idiom* invite a judgement call, where ones naming a forbidden *behaviour* ("must not panic on any input") can be checked.
