#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(test)]
mod authority;
#[cfg(test)]
mod format;
#[cfg(test)]
mod oracles;
#[cfg(test)]
mod semantics;

// -----------------------------------------------------------------------
// The registry format
// -----------------------------------------------------------------------

#[test]
fn a_residue_class_entry_with_an_executed_hook_claim_is_refused() {
    format::a_residue_class_entry_with_an_executed_hook_claim_is_refused();
}

#[test]
fn the_format_admits_exactly_one_evidence_shape_and_label_per_phase_kind() {
    format::the_format_admits_exactly_one_evidence_shape_and_label_per_phase_kind();
}

#[test]
fn the_format_refuses_an_entry_that_disagrees_with_the_site_it_names() {
    format::the_format_refuses_an_entry_that_disagrees_with_the_site_it_names();
}

#[test]
fn the_format_refuses_an_incomplete_or_invented_synthetic_record() {
    format::the_format_refuses_an_incomplete_or_invented_synthetic_record();
}

#[test]
fn the_expected_residue_of_a_phase_is_the_sites_own_semantics() {
    semantics::the_expected_residue_of_a_phase_is_the_sites_own_semantics();
}

#[test]
fn the_format_refuses_residue_and_resume_semantics_the_site_does_not_have() {
    semantics::the_format_refuses_residue_and_resume_semantics_the_site_does_not_have();
}

#[test]
fn a_pruning_sites_after_phase_records_the_objects_it_released() {
    semantics::a_pruning_sites_after_phase_records_the_objects_it_released();
}

#[test]
fn both_commit_tree_sites_leave_an_unrecorded_id_at_r27() {
    semantics::both_commit_tree_sites_leave_an_unrecorded_id_at_r27();
}

#[test]
fn the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says() {
    authority::the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says();
}

#[test]
fn the_format_reads_the_detail_and_the_action_of_every_claimed_coordinate() {
    semantics::the_format_reads_the_detail_and_the_action_of_every_claimed_coordinate();
}

#[test]
fn the_bijection_refuses_a_hand_edited_slice_that_keys_one_coordinate_twice() {
    format::the_bijection_refuses_a_hand_edited_slice_that_keys_one_coordinate_twice();
}

#[test]
fn the_sampling_histogram_totals_its_three_counts_and_saturates() {
    format::the_sampling_histogram_totals_its_three_counts_and_saturates();
}

#[test]
fn the_format_refuses_an_unnamed_test_and_a_duplicate_key() {
    format::the_format_refuses_an_unnamed_test_and_a_duplicate_key();
}
