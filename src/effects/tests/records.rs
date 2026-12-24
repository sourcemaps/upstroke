#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::Deserialize;

use super::super::{
    ALLOWLIST_TOML, CLIPPY_TOML, USED_GOVERNED_LINTS, WRAPPERS_TOML, governed_allows,
};

pub(super) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub(super) fn scanned_sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, into: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.map(|e| e.expect("entry").path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }
    let root = repo_root();
    let mut files = Vec::new();
    walk(&root.join("src"), &mut files);
    walk(&root.join("examples"), &mut files);
    assert!(files.len() > 30, "the walk found the tree: {}", files.len());
    files
        .into_iter()
        .map(|path| {
            let relative = path
                .strip_prefix(&root)
                .expect("under the manifest")
                .to_string_lossy()
                .replace('\\', "/");
            (relative, fs::read_to_string(&path).expect("read source"))
        })
        .collect()
}

pub(crate) static WHOLE_FILE_TEST_MODULES: LazyLock<Vec<PathBuf>> = LazyLock::new(|| {
    let written = [
        "agent/adapter/built_program_tests.rs",
        "agent/adapter/probe_identity_tests.rs",
        "agent/adapter/tests.rs",
        "agent/adapter/tests/rate_limits.rs",
        "agent/antigravity/tests.rs",
        "agent/proc/test_support/readiness.rs",
        "agent/proc/tests.rs",
        "agent/proc/tests/container_reaper.rs",
        "agent/proc/tests/darwin_group_decision.rs",
        "agent/proc/tests/readiness_protocol.rs",
        "agent/proc/tests/supervision.rs",
        "agent/proc/tests/termination_seccomp.rs",
        "agent/proc/tests/termination_unit.rs",
        "amend/tests.rs",
        "amend/tests/dry_run.rs",
        "amend/tests/file_problems.rs",
        "amend/tests/offer.rs",
        "capacity/calibrate/tests.rs",
        "capacity/calibrate/tests/bounds.rs",
        "capacity/calibrate/tests/estimates.rs",
        "capacity/calibrate/tests/pooled.rs",
        "capacity/calibrate/tests/pricing.rs",
        "capacity/calibrate/tests/production_guard.rs",
        "capacity/calibrate/tests/sampling.rs",
        "capacity/calibrate/tests/snapshots.rs",
        "capacity/calibrate/tests/standings.rs",
        "capacity/evidence/tests.rs",
        "capacity/handler/tests.rs",
        "capacity/handler/tests/close_sessions.rs",
        "capacity/handler/tests/closes_and_bounds.rs",
        "capacity/handler/tests/grants_and_protocol.rs",
        "capacity/handler/tests/holds.rs",
        "capacity/handler/tests/multi_candidate.rs",
        "capacity/handler/tests/replay_and_apply.rs",
        "capacity/handler/tests/sessions.rs",
        "capacity/machine/tests.rs",
        "capacity/protocol/tests.rs",
        "capacity/protocol/tests/close.rs",
        "capacity/protocol/tests/fixtures.rs",
        "capacity/protocol/tests/framing.rs",
        "capacity/protocol/tests/requests.rs",
        "capacity/protocol/tests/roundtrip.rs",
        "capacity/protocol/tests/values_and_answers.rs",
        "capacity/tests.rs",
        "capacity/tests/estimation.rs",
        "capacity/tests/fixtures.rs",
        "capacity/tests/gathering.rs",
        "capacity/tests/machine_scope.rs",
        "capacity/tests/report_settings.rs",
        "capacity/tests/signals.rs",
        "capacity/tests/usage_keys.rs",
        "config/read/tests.rs",
        "config/tests/engine_and_runner.rs",
        "config/tests/layers.rs",
        "config/tests/pools_and_gates.rs",
        "config/tests/routing.rs",
        "effects/tests.rs",
        "effects/tests/source_oracles/above_the_cut.rs",
        "effects/tests/source_oracles/configured_items.rs",
        "effects/tests/source_oracles/module_domains.rs",
        "effects/tests/source_oracles/reachability.rs",
        "effects/tests/source_oracles/row_mappings.rs",
        "engine/report/tests.rs",
        "engine/tests.rs",
        "engine/tests/acceptance.rs",
        "engine/tests/acceptance/container_fixture.rs",
        "engine/tests/acceptance/container_inspect.rs",
        "engine/tests/acceptance/container_record.rs",
        "engine/tests/acceptance/container_run.rs",
        "engine/tests/acceptance/container_witness.rs",
        "engine/tests/acceptance/host.rs",
        "engine/tests/amendments_and_mounts.rs",
        "engine/tests/amendments_and_mounts/amendment_lifecycle.rs",
        "engine/tests/amendments_and_mounts/amendment_validation.rs",
        "engine/tests/amendments_and_mounts/held_offers.rs",
        "engine/tests/amendments_and_mounts/mounts_and_prompts.rs",
        "engine/tests/amendments_and_mounts/offer_recomposition.rs",
        "engine/tests/facade_and_probes.rs",
        "engine/tests/facade_and_probes/facade_and_containment.rs",
        "engine/tests/facade_and_probes/gate_worktree_probe.rs",
        "engine/tests/facade_and_probes/replacement_witnesses.rs",
        "engine/tests/facade_and_probes/role_probe.rs",
        "engine/tests/facade_and_probes/runner_routing.rs",
        "engine/tests/facade_and_probes/witness_fixtures_and_shapes.rs",
        "engine/tests/kept_pin_capture.rs",
        "engine/tests/kept_pin_capture/capture_hooks.rs",
        "engine/tests/kept_pin_capture/capture_refusals.rs",
        "engine/tests/kept_pin_capture/pin_helpers.rs",
        "engine/tests/kept_pin_capture/restore_and_naming.rs",
        "engine/tests/kept_pin_capture/shapes_and_children.rs",
        "engine/tests/kept_pin_capture/shim_evidence.rs",
        "engine/tests/kept_pin_capture/shim_evidence_tests.rs",
        "engine/tests/kept_pin_recovery.rs",
        "engine/tests/kept_pin_recovery/branch_and_head.rs",
        "engine/tests/kept_pin_recovery/bundle_copies.rs",
        "engine/tests/kept_pin_recovery/capture_and_settlement.rs",
        "engine/tests/kept_pin_recovery/checkout_and_discard.rs",
        "engine/tests/kept_pin_recovery/config_and_index.rs",
        "engine/tests/kept_pin_recovery/filters.rs",
        "engine/tests/kept_pin_recovery/inherited_git.rs",
        "engine/tests/kept_pin_recovery/store_faults_and_crashes.rs",
        "engine/tests/legacy_budgets.rs",
        "engine/tests/legacy_budgets/ceilings_and_resume.rs",
        "engine/tests/legacy_budgets/cleanup_and_recovery.rs",
        "engine/tests/legacy_budgets/deferral_signals.rs",
        "engine/tests/legacy_budgets/pool_attribution_and_signals.rs",
        "engine/tests/legacy_budgets/rate_limit_reset_parsing.rs",
        "engine/tests/legacy_budgets/spend_approvals_and_reports.rs",
        "engine/tests/legacy_execution.rs",
        "engine/tests/legacy_execution/execution_and_gates.rs",
        "engine/tests/legacy_execution/preflight_and_leases.rs",
        "engine/tests/legacy_execution/prompts_and_retries.rs",
        "engine/tests/legacy_execution/resume_policies.rs",
        "engine/tests/legacy_execution/review_policy_and_verdicts.rs",
        "engine/tests/legacy_execution/review_routing.rs",
        "engine/tests/legacy_execution/schema_upgrades.rs",
        "engine/tests/legacy_interaction.rs",
        "engine/tests/legacy_interaction/deferrals_and_parking.rs",
        "engine/tests/legacy_interaction/design_defects_and_declines.rs",
        "engine/tests/legacy_interaction/feedback_and_records.rs",
        "engine/tests/legacy_interaction/question_markers_and_classification.rs",
        "engine/tests/legacy_interaction/replacement_witnesses.rs",
        "engine/tests/legacy_interaction/replay_and_crash_recovery.rs",
        "engine/tests/legacy_resume.rs",
        "engine/tests/legacy_resume/prepared_commits.rs",
        "engine/tests/legacy_resume/questions_and_answers.rs",
        "engine/tests/legacy_resume/recorded_gates.rs",
        "engine/tests/legacy_resume/resume_refusals.rs",
        "engine/tests/legacy_resume/run_directories.rs",
        "engine/tests/legacy_resume/status_and_follow.rs",
        "engine/tests/topology_profiles.rs",
        "engine/tests/topology_profiles/credential_profiles.rs",
        "engine/tests/topology_profiles/integration_and_export.rs",
        "engine/tests/topology_profiles/private_roots.rs",
        "engine/tests/topology_profiles/resume_and_approvals.rs",
        "engine/tests/topology_profiles/reviewer_probes.rs",
        "engine/tests/topology_profiles/roster_upgrades.rs",
        "engine/tests/topology_public.rs",
        "engine/tests/topology_public/entry_and_records.rs",
        "engine/tests/topology_public/git_env_and_object_graph.rs",
        "engine/tests/topology_public/parallel_slots_and_announcements.rs",
        "engine/tests/topology_public/recorded_shell.rs",
        "engine/tests/topology_public/resume_refusals_and_proofs.rs",
        "engine/tests/topology_public/signal_recovery.rs",
        "engine/tests/topology_status.rs",
        "engine/tests/topology_status/checkout_and_lease.rs",
        "engine/tests/topology_status/common_dir_resume.rs",
        "engine/tests/topology_status/projections_and_budgets.rs",
        "engine/tests/topology_status/question_prefixes.rs",
        "engine/tests/topology_status/resume_ceilings.rs",
        "engine/tests/topology_status/retained_husks.rs",
        "engine/tests/topology_status/status_and_questions.rs",
        "engine/tests/topology_status/unread_log_resume.rs",
        "engine/topology/attempt/tests.rs",
        "engine/topology/attempt/tests/conflict_resolution.rs",
        "engine/topology/attempt/tests/conflicts.rs",
        "engine/topology/attempt/tests/harness.rs",
        "engine/topology/attempt/tests/kills.rs",
        "engine/topology/attempt/tests/lifecycle.rs",
        "engine/topology/attempt/tests/manifests.rs",
        "engine/topology/attempt/tests/residue_sampling.rs",
        "engine/topology/attempt/tests/subprocesses_and_seams.rs",
        "engine/topology/candidate/tests.rs",
        "engine/topology/candidate/tests/kill_convergence.rs",
        "engine/topology/candidate/tests/promotion_and_residue.rs",
        "engine/topology/candidate/tests/ref_validation.rs",
        "engine/topology/coordinator/tests.rs",
        "engine/topology/coordinator/tests/boundaries.rs",
        "engine/topology/coordinator/tests/budget_halt.rs",
        "engine/topology/coordinator/tests/budget_halt/budget_stop_and_drain.rs",
        "engine/topology/coordinator/tests/budget_halt/concurrency_invariants.rs",
        "engine/topology/coordinator/tests/budget_halt/halt_and_lineage_cancellation.rs",
        "engine/topology/coordinator/tests/budget_halt/pipeline_faults.rs",
        "engine/topology/coordinator/tests/budget_halt/run_finished_outcomes.rs",
        "engine/topology/coordinator/tests/budget_halt/seeded_projections.rs",
        "engine/topology/coordinator/tests/closures.rs",
        "engine/topology/coordinator/tests/closures/append_and_kill_recovery.rs",
        "engine/topology/coordinator/tests/closures/coordinator_waits_and_timers.rs",
        "engine/topology/coordinator/tests/closures/registry_pause_witnesses.rs",
        "engine/topology/coordinator/tests/closures/run_end_completion.rs",
        "engine/topology/coordinator/tests/closures/shutdown_waits.rs",
        "engine/topology/coordinator/tests/closures/verification_snapshots.rs",
        "engine/topology/coordinator/tests/closures/width_one_and_continued.rs",
        "engine/topology/coordinator/tests/containers.rs",
        "engine/topology/coordinator/tests/hosted.rs",
        "engine/topology/coordinator/tests/interleaving.rs",
        "engine/topology/coordinator/tests/interleaving/aliasing_and_duplicates.rs",
        "engine/topology/coordinator/tests/interleaving/deadlock_freedom.rs",
        "engine/topology/coordinator/tests/interleaving/provisional_and_projections.rs",
        "engine/topology/coordinator/tests/interleaving/runtime_pools_and_containers.rs",
        "engine/topology/coordinator/tests/interleaving/termination_and_finalization.rs",
        "engine/topology/coordinator/tests/interleaving/tracing.rs",
        "engine/topology/coordinator/tests/reaper.rs",
        "engine/topology/coordinator/tests/recovery.rs",
        "engine/topology/coordinator/tests/recovery/arrival_and_intake.rs",
        "engine/topology/coordinator/tests/recovery/cancellation_settlement.rs",
        "engine/topology/coordinator/tests/recovery/kill_and_terminal_resume.rs",
        "engine/topology/coordinator/tests/recovery/reconciliation_grants.rs",
        "engine/topology/coordinator/tests/recovery/shutdown_and_stop_resume.rs",
        "engine/topology/coordinator/tests/registry_tears.rs",
        "engine/topology/coordinator/tests/reviews.rs",
        "engine/topology/coordinator/tests/reviews/attempt_charges.rs",
        "engine/topology/coordinator/tests/reviews/halts_declines_and_arrivals.rs",
        "engine/topology/coordinator/tests/reviews/registry_refusals.rs",
        "engine/topology/coordinator/tests/reviews/retry_wait_shutdowns.rs",
        "engine/topology/coordinator/tests/reviews/width_one_and_resume.rs",
        "engine/topology/coordinator/tests/reviews/width_three_faults_and_kills.rs",
        "engine/topology/coordinator/tests/scheduling.rs",
        "engine/topology/coordinator/tests/scheduling/completions.rs",
        "engine/topology/coordinator/tests/scheduling/dispatch_and_halt.rs",
        "engine/topology/coordinator/tests/scheduling/shutdown.rs",
        "engine/topology/coordinator/tests/scheduling/torn_dispatch_and_probers.rs",
        "engine/topology/coordinator/tests/scheduling/torn_repair_and_stale_integration.rs",
        "engine/topology/coordinator/tests/scheduling/torn_settlement_and_scrub.rs",
        "engine/topology/coordinator/tests/staging.rs",
        "engine/topology/coordinator/tests/staging/attempt_slots.rs",
        "engine/topology/coordinator/tests/staging/classification_and_review_input.rs",
        "engine/topology/coordinator/tests/staging/gate_and_review_verdicts.rs",
        "engine/topology/coordinator/tests/staging/gate_launches.rs",
        "engine/topology/coordinator/tests/staging/retained_and_open.rs",
        "engine/topology/coordinator/tests/staging_harness.rs",
        "engine/topology/coordinator/tests/subprocesses.rs",
        "engine/topology/coordinator/tests/verification_harness.rs",
        "engine/topology/coverage/tests.rs",
        "engine/topology/coverage/tests/adapter_exclusions.rs",
        "engine/topology/coverage/tests/export_and_records.rs",
        "engine/topology/coverage/tests/funnel_witnesses.rs",
        "engine/topology/coverage/tests/process_witnesses.rs",
        "engine/topology/coverage/tests/registry_and_claims.rs",
        "engine/topology/coverage/tests/residue_sampling.rs",
        "engine/topology/create/tests.rs",
        "engine/topology/create/tests/append.rs",
        "engine/topology/create/tests/containers.rs",
        "engine/topology/create/tests/errors.rs",
        "engine/topology/create/tests/fixture.rs",
        "engine/topology/create/tests/hooks.rs",
        "engine/topology/create/tests/kill_harness.rs",
        "engine/topology/create/tests/probe_doubles.rs",
        "engine/topology/create/tests/probes.rs",
        "engine/topology/create/tests/reaper.rs",
        "engine/topology/create/tests/retention.rs",
        "engine/topology/create/tests/roots.rs",
        "engine/topology/dispatch/tests.rs",
        "engine/topology/dispatch/tests/open_generations.rs",
        "engine/topology/dispatch/tests/repair_materialization.rs",
        "engine/topology/dispatch/tests/worktree_and_closure.rs",
        "engine/topology/emit/tests.rs",
        "engine/topology/emit/tests/durability.rs",
        "engine/topology/emit/tests/kills.rs",
        "engine/topology/emit/tests/protocol.rs",
        "engine/topology/emit/tests/scratch_guard.rs",
        "engine/topology/entry/tests.rs",
        "engine/topology/identity/tests.rs",
        "engine/topology/integrate/tests.rs",
        "engine/topology/integrate/tests/publish_guards.rs",
        "engine/topology/integrate/tests/verification_and_head.rs",
        "engine/topology/ledger/tests.rs",
        "engine/topology/ledger/tests/equations.rs",
        "engine/topology/ledger/tests/late_instances.rs",
        "engine/topology/permits/tests.rs",
        "engine/topology/preflight/tests.rs",
        "engine/topology/preflight/tests/limits.rs",
        "engine/topology/preflight/tests/probes.rs",
        "engine/topology/preflight/tests/profiles.rs",
        "engine/topology/preflight/tests/sign_in.rs",
        "engine/topology/prelock/tests.rs",
        "engine/topology/recover/tests.rs",
        "engine/topology/recover/tests/builders.rs",
        "engine/topology/recover/tests/candidate_and_staging.rs",
        "engine/topology/recover/tests/candidate_and_staging/candidate_kills.rs",
        "engine/topology/recover/tests/candidate_and_staging/checkout_barriers.rs",
        "engine/topology/recover/tests/candidate_and_staging/helpers.rs",
        "engine/topology/recover/tests/candidate_and_staging/root_and_lineages.rs",
        "engine/topology/recover/tests/candidate_and_staging/staging_recovery.rs",
        "engine/topology/recover/tests/crash_and_answers.rs",
        "engine/topology/recover/tests/drive_and_verification.rs",
        "engine/topology/recover/tests/fault_matrix.rs",
        "engine/topology/recover/tests/finalization.rs",
        "engine/topology/recover/tests/finalization/ledger_balance.rs",
        "engine/topology/recover/tests/finalization/live_runs_and_projections.rs",
        "engine/topology/recover/tests/finalization/recorded_mounts.rs",
        "engine/topology/recover/tests/finalization/reports_and_answers.rs",
        "engine/topology/recover/tests/finalization/slot_preservation.rs",
        "engine/topology/recover/tests/finalization/torn_registrations.rs",
        "engine/topology/recover/tests/finalization_and_closure.rs",
        "engine/topology/recover/tests/finalization_and_closure/closure_tests.rs",
        "engine/topology/recover/tests/finalization_and_closure/finalization_faults.rs",
        "engine/topology/recover/tests/finalization_and_closure/finalization_kills.rs",
        "engine/topology/recover/tests/finalization_and_closure/hooks.rs",
        "engine/topology/recover/tests/finalization_and_closure/live_runs_and_objects.rs",
        "engine/topology/recover/tests/finalization_and_closure/planting.rs",
        "engine/topology/recover/tests/fixture.rs",
        "engine/topology/recover/tests/handoff.rs",
        "engine/topology/recover/tests/handoff/barrier_and_order.rs",
        "engine/topology/recover/tests/handoff/driver_execution.rs",
        "engine/topology/recover/tests/handoff/escalation_and_briefs.rs",
        "engine/topology/recover/tests/handoff/profiles_and_plans.rs",
        "engine/topology/recover/tests/handoff/settlement_and_refusals.rs",
        "engine/topology/recover/tests/harness.rs",
        "engine/topology/recover/tests/kills_and_closure.rs",
        "engine/topology/recover/tests/kills_and_closure/closure_outcomes.rs",
        "engine/topology/recover/tests/kills_and_closure/closure_scrub_and_faults.rs",
        "engine/topology/recover/tests/kills_and_closure/deferred_closure.rs",
        "engine/topology/recover/tests/kills_and_closure/lease_holds.rs",
        "engine/topology/recover/tests/kills_and_closure/mount_and_staging_kills.rs",
        "engine/topology/recover/tests/plants.rs",
        "engine/topology/recover/tests/process_and_lease_faults.rs",
        "engine/topology/recover/tests/publication.rs",
        "engine/topology/recover/tests/repairs.rs",
        "engine/topology/recover/tests/report_barriers.rs",
        "engine/topology/recover/tests/resume_core.rs",
        "engine/topology/recover/tests/resume_core/census_and_finalization.rs",
        "engine/topology/recover/tests/resume_core/generations_and_reclaim.rs",
        "engine/topology/recover/tests/resume_core/integration_refs.rs",
        "engine/topology/recover/tests/resume_core/records_and_barrier.rs",
        "engine/topology/recover/tests/resume_core/runner_and_preflight.rs",
        "engine/topology/recover/tests/verification.rs",
        "engine/topology/recover/tests/verification/outages_and_entitlements.rs",
        "engine/topology/recover/tests/verification/proposal_verification.rs",
        "engine/topology/recover/tests/verification/repair_admission_and_answers.rs",
        "engine/topology/recover/tests/verification/residue_and_ref_locks.rs",
        "engine/topology/recover/tests/verification/resume_bounds_and_census.rs",
        "engine/topology/recover/tests/verification/review_spend_and_parking.rs",
        "engine/topology/repair/tests.rs",
        "engine/topology/run/tests.rs",
        "engine/topology/run/tests/driver.rs",
        "engine/topology/run/tests/failover.rs",
        "engine/topology/run/tests/resets.rs",
        "engine/topology/scaffold.rs",
        "engine/topology/scaffold/container.rs",
        "engine/topology/scaffold/recording.rs",
        "engine/topology/scaffold/run.rs",
        "engine/topology/scaffold/wide.rs",
        "engine/topology/select/tests.rs",
        "engine/topology/select/tests/budgets.rs",
        "engine/topology/select/tests/guards.rs",
        "engine/topology/select/tests/ordering.rs",
        "engine/topology/select/tests/verification.rs",
        "engine/topology/settle/tests.rs",
        "engine/topology/settle/tests/defer_and_backoff.rs",
        "engine/topology/settle/tests/outcomes.rs",
        "engine/topology/settle/tests/retained_generations.rs",
        "engine/topology/startup/tests.rs",
        "engine/topology/startup/tests/execution_roots.rs",
        "engine/topology/startup/tests/faults_and_order.rs",
        "engine/topology/startup/tests/reclaim_and_retain.rs",
        "events/log/premove.rs",
        "events/log/tests.rs",
        "events/log/tests/append_and_poison.rs",
        "events/log/tests/barrier.rs",
        "events/log/tests/censuses.rs",
        "events/log/tests/fixtures.rs",
        "events/log/tests/sites_and_legacy.rs",
        "events/tests.rs",
        "events/tests/attribution.rs",
        "events/tests/replay_and_state.rs",
        "events/tests/schema.rs",
        "events/tests/wire_and_snapshots.rs",
        "main_tests.rs",
        "main_tests/dispatch_and_containment.rs",
        "main_tests/formatting_and_output.rs",
        "main_tests/help_and_parsing.rs",
        "main_tests/source_guards.rs",
        "review/tests.rs",
        "review/tests/ask_loop.rs",
        "review/tests/cross_adapter.rs",
        "review/tests/efforts.rs",
        "review/tests/planning.rs",
        "review/tests/verdicts_and_prompts.rs",
        "rundir/scratch_tree.rs",
        "rundir/tests.rs",
        "rundir/tests/classification.rs",
        "rundir/tests/locks_and_scratch.rs",
        "rundir/tests/ownership_and_husks.rs",
        "rundir/tests/parked_fork_faults.rs",
        "rundir/tests/publication_and_records.rs",
        "rundir/tests/scenario_harness.rs",
        "runner/container/census/tests.rs",
        "runner/container/census/tests/evidence_and_reachability.rs",
        "runner/container/census/tests/helpers.rs",
        "runner/container/census/tests/ownership_and_barrier.rs",
        "runner/container/census/tests/path_labels.rs",
        "runner/container/census/tests/token_census.rs",
        "runner/container/exec/tests.rs",
        "runner/container/exec/tests/confinement_and_env.rs",
        "runner/container/exec/tests/covered_launch_and_reaper_censuses.rs",
        "runner/container/exec/tests/helpers.rs",
        "runner/container/exec/tests/proc_children.rs",
        "runner/container/exec/tests/proc_stat.rs",
        "runner/container/exec/tests/pure_builders.rs",
        "runner/container/exec/tests/resource_and_gate_censuses.rs",
        "runner/container/exec/tests/source_scan.rs",
        "runner/container/exec/tests/subprocess_guards.rs",
        "runner/container/fake.rs",
        "runner/container/resolve/tests.rs",
        "runner/container/resolve/tests/censuses.rs",
        "runner/container/resolve/tests/helpers.rs",
        "runner/container/resolve/tests/rebuild.rs",
        "runner/container/resolve/tests/resolution.rs",
        "runner/container/tests.rs",
        "runner/container/tests/capabilities.rs",
        "runner/container/tests/capability_codec.rs",
        "runner/container/tests/capability_protocol.rs",
        "runner/container/tests/censuses.rs",
        "runner/container/tests/client.rs",
        "runner/container/tests/fake_runtime.rs",
        "runner/container/tests/funnel_and_intents.rs",
        "runner/container/tests/racing_and_helpers.rs",
        "runner/container/tests/reclaim.rs",
        "runner/contract/tests.rs",
        "runner/contract/tests/censuses.rs",
        "runner/contract/tests/spec.rs",
        "runner/host/tests.rs",
        "runner/host/tests/ambient_job.rs",
        "runner/host/tests/cancellation_and_concurrency.rs",
        "runner/host/tests/containment_points.rs",
        "runner/host/tests/credentials.rs",
        "runner/host/tests/environment_composition.rs",
        "runner/host/tests/probes_and_resolution.rs",
        "runner/host/tests/recorded_graph_and_context.rs",
        "topology/census/tests.rs",
        "topology/census/tests/amendments.rs",
        "topology/census/tests/events.rs",
        "topology/census/tests/exploration.rs",
        "topology/census/tests/family.rs",
        "topology/census/tests/fixtures.rs",
        "topology/census/tests/invariants.rs",
        "topology/census/tests/mutations.rs",
        "topology/census/tests/offers.rs",
        "topology/effects/tests.rs",
        "topology/effects/tests/bijection.rs",
        "topology/effects/tests/inventory.rs",
        "topology/effects/tests/registry.rs",
        "topology/effects/tests/registry/authority.rs",
        "topology/effects/tests/registry/format.rs",
        "topology/effects/tests/registry/oracles.rs",
        "topology/effects/tests/registry/semantics.rs",
        "topology/effects/tests/self_test.rs",
        "topology/events/tests.rs",
        "topology/events/tests/compatibility.rs",
        "topology/events/tests/round_trip.rs",
        "topology/events/tests/validation.rs",
        "topology/events/tests/validation/event_schema.rs",
        "topology/events/tests/validation/mount_encoding.rs",
        "topology/events/tests/validation/publication.rs",
        "topology/events/tests/validation/questions_and_parking.rs",
        "topology/events/tests/validation/run_outcomes.rs",
        "topology/events/tests/validation/runners.rs",
        "topology/fold/tests.rs",
        "topology/fold/tests/amend.rs",
        "topology/fold/tests/attempts.rs",
        "topology/fold/tests/attempts/attempt_starts.rs",
        "topology/fold/tests/attempts/binding_overrides.rs",
        "topology/fold/tests/attempts/candidate_records.rs",
        "topology/fold/tests/attempts/charges.rs",
        "topology/fold/tests/attempts/preparation_and_promotion.rs",
        "topology/fold/tests/attempts/settlements_and_closes.rs",
        "topology/fold/tests/decisions.rs",
        "topology/fold/tests/decisions/answers.rs",
        "topology/fold/tests/decisions/eligibility.rs",
        "topology/fold/tests/decisions/merge_rejections.rs",
        "topology/fold/tests/decisions/question_parking.rs",
        "topology/fold/tests/decisions/repair_admission.rs",
        "topology/fold/tests/decisions/run_stops.rs",
        "topology/fold/tests/integration.rs",
        "topology/fold/tests/lineages.rs",
        "topology/fold/tests/lineages/age_ordering.rs",
        "topology/fold/tests/lineages/failures_and_release.rs",
        "topology/fold/tests/lineages/member_answers.rs",
        "topology/fold/tests/lineages/pipeline_and_outcomes.rs",
        "topology/fold/tests/lineages/regions_and_leases.rs",
        "topology/fold/tests/outcome.rs",
        "topology/fold/tests/predicates.rs",
        "topology/fold/tests/questions.rs",
        "topology/fold/tests/replay.rs",
        "topology/fold/tests/replay/hostile_replay.rs",
        "topology/fold/tests/replay/log_round_trip.rs",
        "topology/fold/tests/replay/outcomes.rs",
        "topology/fold/tests/replay/repair_registration.rs",
        "topology/fold/tests/replay/transitions.rs",
        "topology/fold/tests/selection.rs",
        "topology/fold/tests/startup.rs",
        "topology/registry/tests.rs",
        "topology/registry/tests/construction.rs",
        "topology/registry/tests/digest.rs",
        "topology/registry/tests/projections.rs",
        "topology/registry/tests/refusals.rs",
        "topology/registry/tests/reviews.rs",
        "tracker/windows/antigravity/tests.rs",
        "tracker/windows/antigravity/tests/envelopes.rs",
        "tracker/windows/antigravity/tests/fractions_and_resets.rs",
        "tracker/windows/antigravity/tests/gemini_group.rs",
        "tracker/windows/antigravity/tests/third_party_errors.rs",
        "tracker/windows/antigravity/tests/third_party_parsing.rs",
        "tracker/windows/tests.rs",
        "tracker/windows/tests/antigravity_fates_and_windows.rs",
        "tracker/windows/tests/antigravity_requests.rs",
        "tracker/windows/tests/claude_accounts.rs",
        "tracker/windows/tests/claude_requests_and_fates.rs",
        "tracker/windows/tests/codex_requests.rs",
        "tracker/windows/tests/document.rs",
        "tracker/windows/tests/harness.rs",
        "workspace/tests.rs",
        "workspace/tests/commits_and_durability.rs",
        "workspace/tests/filters_and_snapshots.rs",
        "workspace/tests/registry_tears.rs",
        "workspace/tests/replacements_and_census.rs",
        "workspace/tests/selection_scope.rs",
        "workspace_manager/fixture.rs",
        "workspace_manager/fixture/observations.rs",
        "workspace_manager/fixture/parked_protocol.rs",
        "workspace_manager/fixture/paths.rs",
        "workspace_manager/fixture/replacement.rs",
        "workspace_manager/fixture/sampling.rs",
        "workspace_manager/tests.rs",
        "workspace_manager/tests/containment_and_replay.rs",
        "workspace_manager/tests/discovery_and_substitution.rs",
        "workspace_manager/tests/hooks_and_worktree_helpers.rs",
        "workspace_manager/tests/incarnations_and_scrub_helpers.rs",
        "workspace_manager/tests/pinned_store_and_context.rs",
        "workspace_manager/tests/refs_and_intents.rs",
        "workspace_manager/tests/refs_and_intents/intent_durability.rs",
        "workspace_manager/tests/refs_and_intents/ref_updates.rs",
        "workspace_manager/tests/refs_and_intents/root_and_slot_guards.rs",
        "workspace_manager/tests/refs_and_intents/wait_hooks.rs",
        "workspace_manager/tests/refs_and_intents/worktree_repair.rs",
        "workspace_manager/tests/registry_access_and_deadlines.rs",
        "workspace_manager/tests/registry_cycles.rs",
        "workspace_manager/tests/replacement_and_probes.rs",
        "workspace_manager/tests/residue_and_locks.rs",
        "workspace_manager/tests/sampling_commands_and_budgets.rs",
        "workspace_manager/tests/sampling_rungs_and_reports.rs",
        "workspace_manager/tests/snapshots_and_diffs.rs",
        "workspace_manager/tests/staging_and_scrub.rs",
        "workspace_manager/tests/staging_and_scrub/git_environment.rs",
        "workspace_manager/tests/staging_and_scrub/incarnation_recovery.rs",
        "workspace_manager/tests/staging_and_scrub/registry_guards.rs",
        "workspace_manager/tests/staging_and_scrub/repository_paths.rs",
        "workspace_manager/tests/staging_and_scrub/slot_scrub.rs",
        "workspace_manager/tests/staging_and_scrub/staging_and_materialization.rs",
    ];
    let out_of_order = written.windows(2).find(|pair| pair[0] >= pair[1]);
    assert!(
        out_of_order.is_none(),
        "`WHOLE_FILE_TEST_MODULES` is not sorted as written, at {out_of_order:?}. Every \
         comparison against this list sorts what it reads, so an entry appended at the end -- or \
         written twice -- passes all of them, and the argument that slices in different \
         directories insert far apart stops being true without anything failing"
    );
    written.into_iter().map(PathBuf::from).collect()
});

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Allowlist {
    #[serde(default)]
    pub(super) funnel: Vec<AllowlistEntry>,
    #[serde(default)]
    pub(super) legacy: Vec<AllowlistEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AllowlistEntry {
    pub(super) path: String,
    #[serde(default)]
    pub(super) allows: Vec<String>,
    #[serde(default)]
    pub(super) expect_sites: usize,
    #[serde(default)]
    pub(super) absent: bool,
    pub(super) packet: String,
    #[serde(default)]
    pub(super) review: String,
    #[serde(default)]
    pub(super) legacy_effect: String,
    #[serde(default)]
    pub(super) shrinks_when: String,
}

pub(super) fn allowlist() -> Allowlist {
    let text =
        fs::read_to_string(repo_root().join(ALLOWLIST_TOML)).expect("effects/allowlist.toml");
    toml::from_str(&text).expect("the allowlist parses")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClippyToml {
    #[serde(default, rename = "disallowed-methods")]
    pub(super) disallowed_methods: Vec<DeniedPath>,
    #[serde(default, rename = "disallowed-types")]
    pub(super) disallowed_types: Vec<DeniedPath>,
    #[serde(default, rename = "disallowed-macros")]
    pub(super) disallowed_macros: Vec<DeniedPath>,
    #[serde(default, rename = "allow-expect-in-tests")]
    pub(super) allow_expect_in_tests: bool,
    #[serde(default, rename = "allow-panic-in-tests")]
    pub(super) allow_panic_in_tests: bool,
    #[serde(default, rename = "allow-print-in-tests")]
    pub(super) allow_print_in_tests: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeniedPath {
    pub(super) path: String,
    pub(super) reason: String,
    #[serde(default, rename = "allow-invalid")]
    pub(super) allow_invalid: bool,
}

impl ClippyToml {
    pub(super) fn all(&self) -> impl Iterator<Item = &DeniedPath> {
        self.disallowed_methods
            .iter()
            .chain(&self.disallowed_types)
            .chain(&self.disallowed_macros)
    }

    pub(super) fn paths(&self) -> BTreeSet<&str> {
        self.all().map(|entry| entry.path.as_str()).collect()
    }
}

pub(super) fn denylist() -> ClippyToml {
    let text = fs::read_to_string(repo_root().join(CLIPPY_TOML)).expect("clippy.toml");
    denylist_from(&text)
}

pub(super) fn denylist_from(text: &str) -> ClippyToml {
    toml::from_str(text).expect("clippy.toml parses")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Wrappers {
    pub(super) module: Vec<ModuleClassification>,
    pub(super) libc: LibcClassification,
    /// The `[windows_sys]` table. The field cannot bear the crate's name: the
    /// reader of `windows_sys` paths reads this file too, and refuses the
    /// crate's name where no `::` follows it.
    #[serde(rename = "windows_sys")]
    pub(super) windows: WindowsSysClassification,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleClassification {
    pub(super) path: String,
    pub(super) crate_path: String,
    #[serde(default)]
    pub(super) funnel: Vec<String>,
    #[serde(default)]
    pub(super) effectful: Vec<String>,
    #[serde(default)]
    pub(super) effectful_unnameable: Vec<String>,
    #[serde(default)]
    pub(super) effect_free: Vec<String>,
    #[serde(default)]
    pub(super) shared: BTreeMap<String, usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LibcClassification {
    pub(super) effect: Vec<String>,
    pub(super) not_an_effect: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WindowsSysClassification {
    pub(super) effect: Vec<WindowsSysEffect>,
    pub(super) undenied_effect: Vec<WindowsSysUndeniedEffect>,
    pub(super) not_an_effect: Vec<String>,
}

/// A Win32 function that is an effect and is denied, and the source files that
/// may name it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WindowsSysEffect {
    /// The path below the crate.
    pub(super) path: String,
    /// Relative to the repository root, with `/` between the parts. Empty when
    /// no file may name the function.
    pub(super) files: Vec<String>,
}

/// A Win32 function that is an effect and is not denied, the source files that
/// may name it, and the reason there is no denial.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WindowsSysUndeniedEffect {
    /// The path below the crate.
    pub(super) path: String,
    /// Relative to the repository root, with `/` between the parts. At least
    /// one: these rows are for functions the tree calls.
    pub(super) files: Vec<String>,
    /// One sentence, not blank.
    pub(super) why_not_denied: String,
}

pub(super) fn wrappers() -> Wrappers {
    let text = fs::read_to_string(repo_root().join(WRAPPERS_TOML)).expect("effects/wrappers.toml");
    wrappers_from(&text)
}

pub(super) fn wrappers_from(text: &str) -> Wrappers {
    toml::from_str(text).expect("the wrapper classification parses")
}

pub(super) fn clippy_toml_turns_the_allowances_on_and_gives_unwrap_none() {
    let clippy = denylist();
    assert!(
        clippy.allow_expect_in_tests,
        "§7 allows .expect( with a message in tests"
    );
    assert!(
        clippy.allow_panic_in_tests,
        "§7 allows panic! in a test's own assertion helpers"
    );
    assert!(clippy.allow_print_in_tests, "§7 allows printing from tests");
    let text = fs::read_to_string(repo_root().join(CLIPPY_TOML)).expect("clippy.toml");
    assert!(
        !text.contains("allow-unwrap-in-tests"),
        "§7: .unwrap() has no allowance -- it is denied everywhere, tests included"
    );
}

pub(super) fn the_readiness_expectations_are_per_site_and_both_records_say_so() {
    const READINESS: &str = "src/agent/proc/test_support/readiness.rs";
    const LINT: &str = "clippy::disallowed_methods";
    const SITES: usize = 6;
    const DECISION: &str = "standards/02_standards_automated_baseline.md";
    const SPELLED: [&str; 8] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight",
    ];
    let sites_in_words = SPELLED[SITES - 1];

    let source = fs::read_to_string(repo_root().join(READINESS)).expect("the readiness module");

    for lint in USED_GOVERNED_LINTS {
        let level = if *lint == LINT { "deny" } else { "forbid" };
        assert_eq!(
            crate::effects::lint_levels::file_level_lint_state(&source, lint),
            Some(level),
            "{READINESS} must {level} `{lint}` at file-module level: `deny` for the one lint its \
             per-site expectations narrow, where `forbid` is E0453 at each of them, and `forbid` \
             for every other, which nothing in the file lowers"
        );
    }

    let found = governed_allows(&source);
    let per_site: Vec<&crate::effects::GovernedAllow> =
        found.iter().filter(|allow| !allow.module_level).collect();
    assert_eq!(
        per_site.len(),
        SITES,
        "{READINESS} carries {} per-site governed attributes: {per_site:#?}",
        per_site.len()
    );
    assert!(
        found.len() == SITES,
        "a governed attribute at module level is a file-scope allowance and {READINESS} has \
         none: {found:#?}"
    );
    for allow in &per_site {
        assert_eq!(allow.keywords, ["expect"], "{READINESS}:{}", allow.line);
        assert_eq!(allow.written, [LINT], "{READINESS}:{}", allow.line);
        assert!(allow.reasoned, "{READINESS}:{} has no reason", allow.line);
    }
    let indices: BTreeSet<usize> = (1..=SITES)
        .filter(|index| source.contains(&format!("site {index} of {SITES}")))
        .collect();
    assert_eq!(
        indices,
        (1..=SITES).collect::<BTreeSet<usize>>(),
        "each expectation's reason names which of the {SITES} sites it is"
    );

    let list = allowlist();
    let row = list
        .funnel
        .iter()
        .find(|entry| entry.path == READINESS)
        .expect("the readiness row is in the funnel section");
    assert_eq!(row.allows, vec![LINT.to_owned()]);
    assert_eq!(row.expect_sites, SITES);

    let phrase = format!("five distinct denied paths across {sites_in_words} sites");
    let shouted = phrase.to_uppercase();
    let allowlist_text =
        fs::read_to_string(repo_root().join(ALLOWLIST_TOML)).expect("the allowlist");
    for (record, text, needle) in [
        (READINESS, source.as_str(), phrase.as_str()),
        (ALLOWLIST_TOML, allowlist_text.as_str(), shouted.as_str()),
    ] {
        for spelling in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert!(
                spelling.lines().any(|line| line.contains(needle)),
                "{record} no longer states `{needle}` on a line of its own"
            );
        }
        assert!(
            text.contains(DECISION),
            "{record} does not cite `{DECISION}`, which is what admits the placement"
        );
    }

    assert!(
        repo_root().join(DECISION).is_file(),
        "`{DECISION}` is cited by both records and is not in the tree"
    );
}
