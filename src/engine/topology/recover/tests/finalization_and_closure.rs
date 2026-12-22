#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod closure_tests;
#[cfg(test)]
mod finalization_faults;
#[cfg(test)]
mod finalization_kills;
#[cfg(test)]
mod hooks;
#[cfg(test)]
mod live_runs_and_objects;
#[cfg(test)]
mod planting;

pub(super) use self::closure_tests::{
    run_a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends,
    run_append_error_inside_closure_ends_command_and_resume_completes_closure,
    run_closure_kill_child, run_kill_inside_closure_recovers,
};
pub(super) use self::finalization_faults::{
    assert_finalized, assert_objects_kept, candidates_refs_of,
    fault_at_a_finalization_cell_and_converge, fault_at_every_finalization_cell,
    finalization_effects, pins_of,
};
pub(super) use self::finalization_kills::{
    kill_at_a_finalization_cell_and_converge, kill_at_every_finalization_cell,
    kill_inside_finalization, resume_in_a_fresh_process, run_finalization_kill_child,
    run_finalization_resume_child, run_kill_after_run_finished_before_report,
};
pub(super) use self::hooks::{ArmedFinalization, ArmedSite, OrderedHooks};
pub(super) use self::live_runs_and_objects::{
    closed_generations, files_ending_with, files_under, finished_events, parked_settlement,
    plant_unreachable_object, referenced_objects, slots_present, store_objects, with_live_run,
    with_live_run_hooked, with_live_run_hooked_runner,
};
pub(super) use self::planting::{
    AlphaEnd, FinishedPlanting, FinishedResidue, PARKED_QUESTION, PlantedAnswerFiles,
    candidate_pins_on_disk, outcome_short, plant_finished_run, plant_finished_run_with,
    publish_alpha, publish_answer_file, report_of, with_a_candidate_pin_no_crash_leaves,
};

fn plant_report_leftover(fixture: &Fixture) -> PathBuf {
    rundir::plant_report_staging_of_a_dead_writer(&fixture.public(), &fixture.private())
}

pub(super) struct FinalizationEffect {
    pub(super) sites: Vec<EffectSiteId>,
    pub(super) label: &'static str,
    pub(super) done: fn(&FinishedPlanting) -> bool,
    planted: fn(&FinishedPlanting) -> bool,
}

fn finalization_sites(outcome: &RunOutcome) -> Vec<(EffectSiteId, HookPhase)> {
    finalization_effects(outcome)
        .iter()
        .flat_map(|effect| {
            effect
                .sites
                .iter()
                .flat_map(|site| [(*site, HookPhase::Before), (*site, HookPhase::After)])
                .collect::<Vec<_>>()
        })
        .collect()
}

#[track_caller]
fn assert_finalization_order(
    planted: &FinishedPlanting,
    faulted_harness: &Arc<Mutex<HookHarness>>,
    outcome: &RunOutcome,
    cell: (EffectSiteId, HookPhase),
    tag: &str,
) {
    use crate::topology::effects::LockSite;
    let effects = finalization_effects(outcome);
    let faulted = effects
        .iter()
        .position(|effect| effect.sites.contains(&cell.0))
        .expect("the cell names an effect of this outcome");
    let release = EffectSiteId::Lock(LockSite::Release);
    let survivable = cell.0 == release;
    for (index, effect) in effects.iter().enumerate() {
        if !(effect.planted)(planted) {
            assert!(
                index != faulted && (effect.done)(planted),
                "{tag}: `{}` has no residue in this plant, so no fault lands in it and it \
                 stays done",
                effect.label
            );
            continue;
        }
        let releases = effect.sites.contains(&release);
        let expected = (survivable && !releases)
            || index < faulted
            || (index == faulted && cell.1 == HookPhase::After);
        let done = if releases {
            faulted_harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(release, HookPhase::After)
        } else {
            (effect.done)(planted)
        };
        assert_eq!(
            done,
            expected,
            "{tag}: after the fault, `{}` ({}) should {}be done — the cleanup order is \
             `CleanupStep::ORDER` and the fault stops it where it fires",
            effect
                .sites
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("+"),
            effect.label,
            if expected { "" } else { "not " }
        );
    }
    assert!(
        !rundir::is_running(&planted.fixture.public()),
        "{tag}: the faulted resume's guard released the run lock file"
    );
}
