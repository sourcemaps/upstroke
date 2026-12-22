#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod git_environment;
#[cfg(test)]
mod incarnation_recovery;
#[cfg(test)]
mod registry_guards;
#[cfg(test)]
mod repository_paths;
#[cfg(test)]
mod slot_scrub;
#[cfg(test)]
mod staging_and_materialization;

/// R-O1, the replacement for `finalize.rs:421-422`'s first history: the task
/// scrub, then the snapshot scrub, with no injection, on the frozen fixture
/// and on its second-incarnation twin.
#[test]
fn r_o1_a_cross_kind_scrub_leaves_no_instance_of_either_slot_registered() {
    slot_scrub::run_r_o1_a_cross_kind_scrub_leaves_no_instance_of_either_slot_registered();
}

/// R-O2 on the frozen `CrossKind` fixture: one instance of alpha, its own.
#[test]
fn r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_one_instance_of_alpha()
 {
    slot_scrub::run_r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_one_instance_of_alpha();
}

/// R-O2 on the second fixture: an earlier incarnation's instance of alpha too.
#[test]
fn r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_an_earlier_incarnations_instance()
 {
    slot_scrub::run_r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_an_earlier_incarnations_instance();
}

/// R-O3, the replacement for `finalize.rs:456`
/// (`scrub_slots_converges_past_a_torn_registration_of_the_kind_it_reclaims`):
/// alpha's and bravo's task `g1`, bravo's torn and sorting second; the task
/// scrub returns 2, Git lists no instance of either, and alpha's own
/// administrative directory, captured before the scrub, is gone — which the
/// frozen test does not assert, and which its suffix predicate cannot see
/// under per-incarnation names.
#[test]
fn r_o3_a_task_scrub_past_a_torn_registration_leaves_no_instance_registered() {
    slot_scrub::run_r_o3_a_task_scrub_past_a_torn_registration_leaves_no_instance_registered();
}

/// `T-DISPATCH`'s recreate on resume, through the production path
/// (`verify_or_recreate`): the dispatching incarnation leaves its open
/// generation with its intent and its instance, and three fresh incarnations
/// resume it in turn. Each finds no instance of its own, recreates the
/// generation as its own, and leaves exactly one intent of it in the intents
/// directory, its own: every earlier incarnation's intent is reclaimed before
/// the replacement is created (erratum E-FUC-3's item 3; the follow-up C record,
/// `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`, §4.5).
/// At `83516466` the recreate removed the earlier instances' checkouts and
/// registrations and kept their intents, so the counts were 2, 3 and 4 (the
/// follow-up C record, §6.10).
#[test]
fn every_resume_that_recreates_an_open_generation_leaves_one_intent_its_own() {
    incarnation_recovery::run_every_resume_that_recreates_an_open_generation_leaves_one_intent_its_own();
}

/// T-RR1 (follow-up C record, `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`,
/// §5.2, FUC-D4-RERERE): with rerere enabled, a recorded resolution
/// and auto-update, the repair materialization's pick reads `Conflict` with
/// Git's markers in the file, `rr-cache` is the same names, sizes and bytes
/// before and after, and no `MERGE_RR` exists in the slot's git dir: the pick
/// neither read nor wrote the repository's shared rerere state.
#[test]
fn t_rr1_the_repair_pick_neither_replays_nor_records_a_rerere_resolution() {
    staging_and_materialization::run_t_rr1_the_repair_pick_neither_replays_nor_records_a_rerere_resolution();
}

/// T-RR2: the same for the proposal pick and the state it leaves.
#[test]
fn t_rr2_the_proposal_pick_neither_replays_nor_records_a_rerere_resolution() {
    staging_and_materialization::run_t_rr2_the_proposal_pick_neither_replays_nor_records_a_rerere_resolution();
}

/// The plan of a torn registration's repair reads every instance of every
/// slot: an earlier incarnation's add killed while it wrote `commondir` left
/// its registration torn, so Git's enumeration dies on it, and another slot's
/// intent removal — whose revalidation runs that enumeration — repairs it
/// through the torn slot's own removal and then succeeds. A plan that read
/// only this incarnation's instance of each slot found nothing to repair, and
/// the removal refused on every attempt.
#[test]
fn a_torn_registration_an_earlier_incarnation_left_is_repaired_with_its_slot() {
    incarnation_recovery::run_a_torn_registration_an_earlier_incarnation_left_is_repaired_with_its_slot();
}

/// The torn-registration repair removes only the instance its plan proved
/// torn. The successor runs `alpha` and has written its paid edits there; a
/// dead incarnation's late add recreates its own instance of `alpha`, with no
/// intent, beside it. Then the successor retires the unrelated slot `beta`,
/// and its intent removal revalidates through Git's enumeration.
///
/// - **Whole**, the control, first: the late add's registration is whole,
///   nothing is repaired, and the retirement of `beta` touches no instance of
///   `alpha`.
/// - **Torn**: the late add's registration is left as a kill leaves it, so
///   the enumeration dies on it and the repair runs. It removes the dead
///   instance's checkout and registration and nothing else: the successor's
///   checkout, its registration, its intent and its paid edits stay, its
///   instance still verifies, and Git enumerates again. A repair that removed
///   every instance of the torn instance's slot deleted the successor's live
///   worktree (executed at `83516466`, the follow-up C record, §6.10).
#[test]
fn a_torn_earlier_instances_repair_leaves_the_successors_live_instance_of_its_slot() {
    incarnation_recovery::run_a_torn_earlier_instances_repair_leaves_the_successors_live_instance_of_its_slot();
}

/// P-2 (§4.6): child processes, each a dead incarnation of the run under its
/// own fixed incarnation id, are killed inside the add in turn — before Git
/// ran and after it finished — and the parent then resumes as a further
/// incarnation. After its walk the census lists only the parent's own
/// instances; after finalization it lists none, and the root is removed.
#[test]
fn p2_instances_of_killed_incarnations_in_other_processes_are_reclaimed_by_the_resume() {
    incarnation_recovery::run_p2_instances_of_killed_incarnations_in_other_processes_are_reclaimed_by_the_resume();
}

/// P-3 (§4.3, through the production funnels): a dead incarnation's add is
/// held before its Git runs, in a process of its own. The successor's walk
/// reclaims the slot (the dead intent; nothing else exists yet), adds its own
/// instance and writes the paid edits; the add is released and its Git
/// recreates the dead instance — checkout and registration, no intent. The
/// successor's instance is untouched; `intents()` reaches the late instance;
/// the final sweep removes it and keeps the successor's, whose checkout keeps
/// the root.
#[cfg(unix)]
#[test]
fn p3_a_late_add_released_after_the_successors_walk_is_found_and_removed() {
    incarnation_recovery::run_p3_a_late_add_released_after_the_successors_walk_is_found_and_removed(
    );
}

/// FUC-D5-WINPATHBYTES, natively: under a private root whose name carries
/// two `é`, a task instance whose `$GIT_DIR` Git for Windows would be handed
/// is 221 UTF-8 bytes — 217 ASCII characters and the two `é`, 219 characters
/// — is refused at once, before any registry access: no destination is
/// made and nothing is registered. One byte less, 220, is added.
#[cfg(windows)]
#[test]
fn a_git_dir_over_the_byte_budget_is_refused_before_any_registry_access_on_windows() {
    registry_guards::run_a_git_dir_over_the_byte_budget_is_refused_before_any_registry_access_on_windows();
}

/// T-C1-READERS, the manager's reader: closure 1's predicate (#329's follow-up B record,
/// `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §8.4) over every construction `fixture::registration_constructions` makes —
/// whole; each name of the entry removed, or the first three empty; the `.git`
/// removed, a directory or no pointer; an entry outside the store; `commondir`
/// or `gitdir` naming another repository or checkout; relative pointers; a link
/// in place of `index`. The topology twin is run over the same constructions
/// beside it (`dispatch::tests`).
#[test]
fn closure_one_reader_answers_every_registration_construction_as_the_check_states() {
    registry_guards::run_closure_one_reader_answers_every_registration_construction_as_the_check_states();
}

/// T-C1-CLS-MGR's control: with the registration whole, the same pick is
/// classified as the conflict on `a.txt`, at C and under F.
#[test]
fn a_staging_conflict_in_a_whole_registration_is_classified_as_the_conflict() {
    staging_and_materialization::run_a_staging_conflict_in_a_whole_registration_is_classified_as_the_conflict();
}

/// T-C1-P1-DIFF's control: in a whole registration a diff against a tree that
/// is not an object is the Git error it was, at C and under F.
#[test]
fn a_candidate_diff_failing_in_a_whole_registration_stays_a_git_error() {
    staging_and_materialization::run_a_candidate_diff_failing_in_a_whole_registration_stays_a_git_error();
}

/// T-C1-P1-OWNERR's control: in a whole registration the function's own Git
/// error is returned unrefused, at C and under F.
#[test]
fn a_materializations_own_git_error_in_a_whole_registration_stays_a_git_error() {
    staging_and_materialization::run_a_materializations_own_git_error_in_a_whole_registration_stays_a_git_error();
}

/// T-C1-ANS-MATERIALIZE's controls: with the registration whole the three
/// shapes are observed as they are, at C and under F.
#[test]
fn a_materialization_in_a_whole_registration_observes_conflict_empty_and_clean() {
    staging_and_materialization::run_a_materialization_in_a_whole_registration_observes_conflict_empty_and_clean();
}

/// T-ENV-MGR, the integration correction's manager face (F): a `worktrees`
/// store linked into another repository, under an inherited
/// `GIT_COMMON_DIR` naming the run's common directory (R-C-REGISTRY's part 2),
/// keeps the manager's guarded reads and its kept-instance guard whole. C4's
/// layout inherits the absolute value. C5's inherits a relative one, derived
/// here from the actual paths, with the base as deep below the root as the
/// manager's work trees (PROP:2129), and this test asserts that the value names
/// the run's common directory from the base and from the slot the child adds.
/// The same C4 layout with nothing inherited is refused by the guarded read,
/// the original rule. With nothing inherited `derive` refuses a link already
/// in place (R-C-REGISTRY part 1's start refusal, which
/// [`derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited`]
/// witnesses), so in that sequence the child plants the link itself, once its
/// own `derive` has passed: the link a guarded read meets after the start.
/// This process inherits nothing either, and derives the slot path before it
/// plants any link. Each sequence runs in an isolated child whose
/// environment alone carries the value; the guarded operations are
/// `candidate_stage` (the manifest's read), `candidate_write_tree` (its
/// pre-check) and `kept_instances`.
#[cfg(unix)]
#[test]
fn a_linked_registry_keeps_the_managers_guarded_reads_under_the_inherited_common_dir() {
    registry_guards::run_a_linked_registry_keeps_the_managers_guarded_reads_under_the_inherited_common_dir();
}

/// T-PIN-2 (F-R12-PIN-LOSS-FALLBACK): a removal that bound its registration
/// while the store was the pinned link refuses, before its checkout is
/// touched, when the store is no longer that link resolving to the pinned
/// target: re-pointed to a directory holding a copy of the bound entry,
/// replaced by a plain directory holding one, or removed. Each is made at the
/// removal's `Before` hook, after its scan bound the registration, and the
/// first two before its scan as well. It never falls back to the walk from the
/// common git dir: the checkout, the pinned entry and every copy are
/// untouched, and the refusal names what the store is now. A removed link is
/// not made before the scan, which then finds no store and keeps its own
/// refusal, unchanged.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. Each case's manager is derived, its loss made and its removal run
/// in a [`pinned_store_lost_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_pinned_store_lost_before_its_removal_refuses_before_the_checkout_is_touched() {
    registry_guards::run_a_pinned_store_lost_before_its_removal_refuses_before_the_checkout_is_touched();
}

/// T-PIN-4: the pinned target itself exchanged at the `Before` hook, renamed
/// away and a link to a victim holding a copy of the bound entry planted at
/// its path, leaves a store that no longer resolves to the pinned target. The
/// removal refuses before its checkout is touched, and the victim and the
/// original target, moved aside, are untouched.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. The manager is derived, and the removal run, in a
/// [`pinned_target_exchanged_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_pinned_target_exchanged_for_a_link_at_the_before_hook_refuses_the_removal() {
    registry_guards::run_a_pinned_target_exchanged_for_a_link_at_the_before_hook_refuses_the_removal();
}

/// T-PIN-6 (F-R12-REBOUND-PHASE): under a pinned store, a registration whose
/// identity is rewritten at the `Before` hook is caught where it always was,
/// at the destructive boundary. That comes after the checkout's deletion,
/// which the removal's order makes first, and it keeps `locked` and the
/// entry.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. The manager is derived, and the removal run, in a
/// [`registration_rebound_under_pin_child`] that inherits the run's canonical
/// common directory as an absolute `GIT_COMMON_DIR`: with nothing inherited
/// R5's start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_registration_rebound_under_a_pinned_store_keeps_its_admin_state() {
    registry_guards::run_a_registration_rebound_under_a_pinned_store_keeps_its_admin_state();
}

/// R-C-RELSTORE's rule over each scalar name, at the check itself. This is
/// this head's function, so it is no red/green row: the rows that run red at
/// the bound master are the `derive` and pre-lock witnesses. A relative value
/// and an empty one refuse, naming the variable and saying to export it as an
/// absolute path; an absolute one does not; nothing inherited refuses nothing.
#[test]
fn a_relative_or_empty_repository_wide_path_refuses_naming_itself_and_an_absolute_one_does_not() {
    repository_paths::run_a_relative_or_empty_repository_wide_path_refuses_naming_itself_and_an_absolute_one_does_not();
}

/// The check reads the seven names the owner adopted, and [`COMMON_DIR`] is
/// not among them: option (C) gives a relative `GIT_COMMON_DIR` its meaning at
/// the started checkout, so it is not refused.
#[test]
fn the_relative_name_check_reads_the_seven_adopted_names_and_not_the_common_directory() {
    repository_paths::run_the_relative_name_check_reads_the_seven_adopted_names_and_not_the_common_directory();
}

/// R-C-RELSTORE's list rule at the check itself (this head's function, as
/// above), against Git's own parser as `alternate_entries` cites it: the
/// platform's separator, comments, empty entries, C-style quoting across a
/// separator, the byte Git steps past after a closing quote, broken quoting
/// read as written, the escapes, and a decoded NUL that cannot be classified
/// exactly.
#[test]
fn the_alternates_list_is_split_and_unquoted_exactly_as_git_does() {
    repository_paths::run_the_alternates_list_is_split_and_unquoted_exactly_as_git_does();
}

/// On Unix an entry is the bytes Git decodes, whatever they are: `\057` is the
/// `/` that makes an entry absolute, and an octal escape that decodes to a
/// byte no UTF-8 spells reaches the platform's rule unchanged.
#[cfg(unix)]
#[test]
fn on_unix_an_alternates_entry_is_classified_over_the_exact_bytes_git_decodes() {
    repository_paths::run_on_unix_an_alternates_entry_is_classified_over_the_exact_bytes_git_decodes();
}

/// B-3, the Windows forms, executed on the Windows legs: a drive-relative
/// `C:x`, a bare `C:` and a root-relative `\x` or `/x` refuse, as a value and
/// as an entry of the `;`-separated list, while `C:\x`, `C:/x` and a UNC path
/// do not. Inside C-style quoting a lone backslash is an escape, so `"C:\a"`
/// decodes to `C:` and a BEL, which is not absolute, and `"C:\\a"` to `C:\a`;
/// an entry that is not Unicode once unquoted cannot be classified exactly.
#[cfg(windows)]
#[test]
fn on_windows_a_drive_or_root_relative_value_refuses_and_a_drive_or_unc_path_does_not() {
    repository_paths::run_on_windows_a_drive_or_root_relative_value_refuses_and_a_drive_or_unc_path_does_not();
}

/// R-C-REGISTRY part 1 at `derive`, red at the bound master and green here: a
/// `worktrees` registry linked into another repository, linked through a chain
/// of links, or linked inside the common directory to a parent elsewhere
/// refuses the manager before its registry access, naming the entry and its
/// target, while this process inherits no `GIT_COMMON_DIR`. Each link is a
/// junction on Windows, so B-3's junction row executes there.
#[test]
fn derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited() {
    registry_guards::run_derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited();
}

/// R-C-RELSTORE at the `derive` boundary, red at the bound master and green
/// here, each case in an isolated child whose environment alone carries the
/// name: each of the six scalar names relative and empty, and an alternates
/// list with a relative entry, with the bytes a quoted absolute entry leaves
/// after its closing quote, or with broken quoting. Every case refuses, naming
/// the variable and saying to export it as an absolute path, and leaves no
/// intent and no slot in the execution root, which was made clean.
#[cfg(unix)]
#[test]
fn derive_refuses_each_relative_repository_wide_name_before_any_slot() {
    git_environment::run_derive_refuses_each_relative_repository_wide_name_before_any_slot();
}

/// RS-2, and the accepting halves of RS-3 and RS-4, at the `derive` boundary:
/// green at the bound master and here, each case in an isolated child whose
/// environment alone carries the name. Each of the six scalar names holding an
/// absolute path, and an alternates list that is empty, one quoted absolute
/// entry, or a comment before an absolute entry, is not refused, and leaves no
/// intent and no slot in the execution root.
#[cfg(unix)]
#[test]
fn derive_accepts_each_absolute_repository_wide_name() {
    git_environment::run_derive_accepts_each_absolute_repository_wide_name();
}

/// D7_CONFIG_REPAIR (root's checkpoint-3 disposition). `core_ignorecase` is
/// Git's effective answer, through the manager's builder, at every scope Git
/// reads, and a result Git cannot give cleanly is an error, never a guess.
///
/// Each child runs with every ambient Git control taken away and only its own
/// configuration added (`run_challenged_replacement_witness_child`), so no
/// user's repository or global file is read or written. In the `global`
/// child, the global file is a fixture file named by `GIT_CONFIG_GLOBAL` for
/// that child only. In the `environment` child, the pair is
/// `GIT_CONFIG_COUNT`/`KEY_0`/`VALUE_0`, again for that child only. Each child
/// writes a marker before it asserts, so a child that ran no test cannot pass
/// for one that did.
///
/// The controls are across children: the `neutral` child reads an untouched
/// repository as unset, and its repository-level `false` as false. That is
/// what makes the `global` child's `true` the global file's, and the
/// `environment` child's `true` over a repository-level `false` the
/// environment's.
#[test]
fn core_ignorecase_is_gits_effective_answer_at_every_scope() {
    git_environment::run_core_ignorecase_is_gits_effective_answer_at_every_scope();
}

/// PR271-R4-FIXTURE-TRUNCATES-THROUGH-A-SYMLINK. `neutral_git_config` once
/// wrote its empty file at `upstroke-neutral-gitconfig-<pid>`, directly in the
/// temporary directory, and that write followed a link planted at the name and
/// emptied the link's target. The function caches its file for the life of the
/// process and other tests here call it first, so the link is planted in an
/// isolated child whose temporary directory is a scratch tree of this test's.
#[cfg(unix)]
#[test]
fn the_neutral_git_config_preserves_the_target_of_a_planted_link() {
    git_environment::run_the_neutral_git_config_preserves_the_target_of_a_planted_link();
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn neutral_git_config_planted_link_helper() {
    git_environment::run_neutral_git_config_planted_link_helper();
}
