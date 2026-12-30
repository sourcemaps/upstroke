# upstroke — Design Document v2.1

> **Name:** `upstroke` — the conductor's preparatory lift: the rising beat that cues the performers and sounds no note itself, which is the engine's relation to the agents it dispatches. AnthusAI/Upstroke, an alpha Lua DSL for agent orchestration, has the same name; that was judged tolerable, and we differentiate hard rather than share ground by accident.

**Status:** v2.1. It added late binding to the design: connect your plans; tiers bind to concrete models and pools at attempt time. §10 and §21 say how much of that is built. The research reports behind it are kept in the strategy record outside this repository.
**Language:** Rust · **License:** Apache-2.0, relicensed from AGPL-3.0-only on 2026-09-01 · **Form factor:** single static binary, Windows first-class

---

This file is the index. The design lives in `design/`, one numbered section per
file, and **it is the only living authority for product design.** Section
numbers are the API: code, reviews, and the standards cite `DESIGN.md §N`, so a
number is never reassigned. New sections append; a retired section keeps its
number and says so. When a decision changes the design, the section changes in
the same pull request — there is no separate record to keep in step.

| § | Section | File |
|---|---|---|
| 1 | Summary | [design/01_design_summary.md](design/01_design_summary.md) |
| 2 | The nine pillars | [design/02_design_pillars.md](design/02_design_pillars.md) |
| 3 | Goals and non-goals | [design/03_design_goals_and_non_goals.md](design/03_design_goals_and_non_goals.md) |
| 4 | Invariants | [design/04_design_invariants.md](design/04_design_invariants.md) |
| 5 | The work unit: a two-phase lifecycle (P7) | [design/05_design_work_unit_lifecycle.md](design/05_design_work_unit_lifecycle.md) |
| 6 | Architecture | [design/06_design_architecture.md](design/06_design_architecture.md) |
| 7 | Core data model | [design/07_design_core_data_model.md](design/07_design_core_data_model.md) |
| 8 | Trait surface | [design/08_design_trait_surface.md](design/08_design_trait_surface.md) |
| 9 | Plan ingestion (P1) | [design/09_design_plan_ingestion.md](design/09_design_plan_ingestion.md) |
| 10 | Routing (P3) — three sources, then capacity and affinity | [design/10_design_routing.md](design/10_design_routing.md) |
| 11 | Verification ladder (P4) | [design/11_design_verification_ladder.md](design/11_design_verification_ladder.md) |
| 12 | Interaction model (P8) | [design/12_design_interaction_model.md](design/12_design_interaction_model.md) |
| 13 | Capacity engine (P9) | [design/13_design_capacity_engine.md](design/13_design_capacity_engine.md) |
| 14 | Execution engine | [design/14_design_execution_engine.md](design/14_design_execution_engine.md) |
| 15 | Event log, resume, run layout (P6) | [design/15_design_event_log_resume_run_layout.md](design/15_design_event_log_resume_run_layout.md) |
| 16 | Agent adapters (P2) | [design/16_design_agent_adapters.md](design/16_design_agent_adapters.md) |
| 17 | Configuration reference | [design/17_design_configuration_reference.md](design/17_design_configuration_reference.md) |
| 18 | CLI surface | [design/18_design_cli_surface.md](design/18_design_cli_surface.md) |
| 19 | Failure handling | [design/19_design_failure_handling.md](design/19_design_failure_handling.md) |
| 20 | Safety and permissions | [design/20_design_safety_and_permissions.md](design/20_design_safety_and_permissions.md) |
| 21 | Versioned scope | [design/21_design_versioned_scope.md](design/21_design_versioned_scope.md) |
| 22 | Adopted from the field (with credit) | [design/22_design_adopted_from_the_field.md](design/22_design_adopted_from_the_field.md) |
| 23 | Risks and kill criteria | [design/23_design_risks.md](design/23_design_risks.md) |
| 24 | References | [design/24_design_references.md](design/24_design_references.md) |
| 25 | Export schema (`export-decisions`) | [design/25_design_export_decisions_schema.md](design/25_design_export_decisions_schema.md) |
| 26 | Merge queue and execution topology protocol | [design/26_design_merge_queue_protocol.md](design/26_design_merge_queue_protocol.md) |
| 27 | The capacity handler's protocol | [design/27_design_capacity_protocol.md](design/27_design_capacity_protocol.md) |
| 28 | Agent roles within one run | [design/28_design_agent_roles.md](design/28_design_agent_roles.md) |
| 29 | The overview | [design/29_design_overview.md](design/29_design_overview.md) |

Read §4 in full before touching the engine, the event log, or anything that
handles capacity or questions. §21 is the build order, and it is deliberate.

## Line citations

Comments in `src/` cite the pre-split document by line, as `DESIGN.md:<line>`.
Those lines refer to the single-file `DESIGN.md` as it stood at master
`cfec136` on 2026-09-03, the last commit before the split; the file is
unchanged in that history. This table resolves a line to its section, which is
where its substance now lives. New citations use `§N`.

| Lines | § | Lines | § | Lines | § |
|---|---|---|---|---|---|
| 1–9 | preamble (this file) | 268–287 | 9 | 550–567 | 18 |
| 10–17 | 1 | 288–303 | 10 | 568–584 | 19 |
| 18–33 | 2 | 304–315 | 11 | 585–591 | 20 |
| 34–51 | 3 | 316–325 | 12 | 592–629 | 21 |
| 52–61 | 4 | 326–353 | 13 | 630–637 | 22 |
| 62–76 | 5 | 354–372 | 14 | 638–688 | 23 |
| 77–123 | 6 | 373–441 | 15 | 689–693 | 24 |
| 124–201 | 7 | 442–457 | 16 | | |
| 202–267 | 8 | 458–549 | 17 | | |

## Retired records

Until 2026-09-03 the repository also carried `decisions/`, `proposals/` and
`acceptance/`. They were retired so that the design is the one place a rule
lives; every conclusion they reached that still binds is in the sections above,
in `CODING_STANDARDS.md`, `MAINTAINING.md`, `CONTRIBUTING.md`, or where the
table below points. The full texts remain in the repository history before that
date and in the private companion repository.
Strategy, proposals and operator tooling live there too; the v0.5 portfolio
proposal is outside the engine's contract.
This table is not complete: it lists the records a reader may still look for. The
others are in the Git history.

| Record | Substance now in |
|---|---|
| 2026-08-11 design council | §21 (learned routing parked) |
| 2026-08-11 self-hosting v0.2 | `upstroke.toml` (self-hosting config for this repository); §23.1 (audit record) |
| 2026-08-11 gate config across a resume | §15 (gates are taken from the record, warning on drift) |
| 2026-08-20 review invalidation scope; 2026-08-23 retire App attestation | `MAINTAINING.md` |
| 2026-08-25 `CommandSpec.program` stays `String` | `standards/08_standards_filesystems_persistence_paths.md` (the field carries a bare CLI name as a `String`; that standard governs it the moment a path-valued input exists) |
| 2026-08-26 durable retry feedback | `src/events/records.rs`, `src/engine/classify.rs`, `src/engine/topology/run/types.rs` (`FailureRecord.detail` carries retry feedback on the durable record) |
| 2026-08-30 readiness lint placement | `standards/02_standards_automated_baseline.md` (a per-site `#[expect]` of a governed lint may stand below module level only when `effects/allowlist.toml` records the lint and exact count) |
| 2026-08-30 test scratch-tree ownership | §15 (test-only scratch-tree ownership token) and `standards/08_standards_filesystems_persistence_paths.md` (run-scoped recursive deletion is token-carried: `rundir::PrivateHalfProof` and the `cfg(test)`-only scratch-tree token) |
