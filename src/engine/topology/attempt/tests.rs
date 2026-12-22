#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::PathBuf;

use super::*;
use crate::engine::topology::identity::{
    ReservationKind, Reservations, SequenceIdentities, SlotPair, is_slotted,
};
use crate::engine::topology::scaffold::{
    AGENT, ALPHA, RETAINED_SESSION, Run, kill_child_and_adopt,
    kill_child_and_adopt_in_a_scratch_tree, kill_dir,
};
use crate::engine::topology::settle::{self, RetryOutcome};
use crate::runner::AgentId;
use crate::topology::effects::{
    EffectSiteId, HookPhase, InjectionMode, ObjectSite, ResidueElement, SubEffectPoint,
};
use crate::topology::events::{GenerationCloseReason, GenerationId, SessionId};
use crate::topology::fold::{GenerationClass, TaskState};
use crate::workspace_manager::fixture::{git, remove_dir, remove_file, write_file};
use crate::workspace_manager::{
    NoHooks, SnapshotInput, SnapshotName, VerifyFailure, unreachable_objects,
};

macro_rules! context {
    ($run:expr, $process:expr) => {
        AttemptContext {
            manager: &$run.fixture.manager,
            hooks: &mut $run.hooks,
            emitter: &mut $run.emitter,
            runner: &$run.runner,
            ledger: &mut $process.ledger,
            adapters: &crate::engine::topology::scaffold::ScaffoldAdapters::new(),
            paths: &$run.paths,
            reviews: &crate::engine::attempt::LegacyReviewPasses,
            input_policy: &crate::engine::attempt::LegacyReviewInputPolicy,
        }
    };
}

#[cfg(test)]
mod conflict_resolution;
#[cfg(test)]
mod conflicts;
#[cfg(test)]
mod harness;
#[cfg(test)]
mod kills;
#[cfg(test)]
mod lifecycle;
#[cfg(test)]
mod manifests;
#[cfg(test)]
mod residue_sampling;
#[cfg(test)]
mod subprocesses_and_seams;

use self::harness::*;

#[test]
#[ignore = "spawned as a subprocess by the T-ATTEMPT kill tests"]
fn attempt_kill_child() {
    subprocesses_and_seams::run_attempt_kill_child();
}

#[test]
fn kill_after_the_snapshot_intent_before_its_worktree_is_reclaimed_by_the_settlement() {
    subprocesses_and_seams::run_kill_after_the_snapshot_intent_before_its_worktree_is_reclaimed_by_the_settlement();
}

#[test]
fn halt_cancels_in_flight_attempt() {
    subprocesses_and_seams::run_halt_cancels_in_flight_attempt();
}

#[test]
fn synthetic_git_add_residue_unreferenced_objects_and_index_lock_then_forced_scrub_converges() {
    residue_sampling::run_synthetic_git_add_residue_unreferenced_objects_and_index_lock_then_forced_scrub_converges();
}

#[test]
fn sampled_git_add_and_write_tree_child_kills_every_residue_classified_and_recovered() {
    residue_sampling::run_sampled_git_add_and_write_tree_child_kills_every_residue_classified_and_recovered();
}

#[test]
fn an_unresolved_conflict_fails_the_capture_before_any_gate_and_a_declared_one_is_staged_by_the_engine()
 {
    conflict_resolution::run_an_unresolved_conflict_fails_the_capture_before_any_gate_and_a_declared_one_is_staged_by_the_engine();
}

#[test]
fn a_retained_retry_reads_the_manifest_while_the_index_holds_what_a_capture_resolved() {
    conflict_resolution::run_a_retained_retry_reads_the_manifest_while_the_index_holds_what_a_capture_resolved();
}

#[test]
fn a_declaration_in_another_case_is_refused_and_the_checkout_says_whether_it_named_the_file() {
    conflict_resolution::run_a_declaration_in_another_case_is_refused_and_the_checkout_says_whether_it_named_the_file();
}

#[test]
fn a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction() {
    conflict_resolution::run_a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction();
}

#[test]
fn the_registration_notes_keep_an_invocation_whose_process_is_unresolved() {
    subprocesses_and_seams::run_the_registration_notes_keep_an_invocation_whose_process_is_unresolved();
}

#[cfg(unix)]
#[test]
fn the_review_input_seams_methods_read_a_slot_as_a_slot_and_the_checkout_as_the_checkout() {
    subprocesses_and_seams::run_the_review_input_seams_methods_read_a_slot_as_a_slot_and_the_checkout_as_the_checkout();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn review_seam_rows_helper() {
    subprocesses_and_seams::run_review_seam_rows_helper();
}
