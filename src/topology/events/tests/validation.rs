use super::*;

#[cfg(test)]
mod event_schema;
#[cfg(test)]
mod mount_encoding;
#[cfg(test)]
mod publication;
#[cfg(test)]
mod questions_and_parking;
#[cfg(test)]
mod run_outcomes;
#[cfg(test)]
mod runners;

#[test]
fn a_credential_volume_name_is_compared_byte_for_byte_at_a_fixed_key() {
    runners::run_a_credential_volume_name_is_compared_byte_for_byte_at_a_fixed_key();
}

fn windows_identity(
    kind: MountSourceKind,
    volume_serial: u64,
    file_id: &str,
) -> MountSourceIdentity {
    MountSourceIdentity::Windows {
        kind,
        volume_serial,
        file_id: file_id.to_owned(),
    }
}

const FILE_ID: &str = "00112233445566778899aabbccddeeff";

const OTHER_FILE_ID: &str = "ffeeddccbbaa99887766554433221100";

fn windows_mounted_runner() -> RunnerPolicy {
    let mut policy = container_runner();
    policy.mounts = vec![
        recorded_mount(
            r"C:\Users\Operator\Shared Cache\Ünicode",
            "/cache",
            true,
            windows_identity(MountSourceKind::Directory, 0x1234_5678_9abc_def0, FILE_ID),
        ),
        recorded_mount(
            r"D:\tools\cc.exe",
            "/opt/cc",
            false,
            windows_identity(MountSourceKind::File, u64::MAX, OTHER_FILE_ID),
        ),
    ];
    policy
}

#[test]
fn a_mount_list_round_trips_with_every_field_and_refuses_anything_else() {
    mount_encoding::run_a_mount_list_round_trips_with_every_field_and_refuses_anything_else();
}

#[test]
fn a_reader_from_before_mounts_refuses_a_mount_list_and_reads_every_record_without_one() {
    mount_encoding::run_a_reader_from_before_mounts_refuses_a_mount_list_and_reads_every_record_without_one();
}

#[test]
fn a_mount_list_differs_in_any_field_of_any_mount_and_in_its_length() {
    runners::run_a_mount_list_differs_in_any_field_of_any_mount_and_in_its_length();
}

#[test]
fn a_mount_record_is_complete_only_when_its_paths_and_identity_are_spelled_exactly() {
    runners::run_a_mount_record_is_complete_only_when_its_paths_and_identity_are_spelled_exactly();
}

#[test]
fn the_vocabulary_and_its_transaction_class_match_a_test_owned_frozen_table() {
    event_schema::run_the_vocabulary_and_its_transaction_class_match_a_test_owned_frozen_table();
}

#[test]
fn the_run_started_this_module_writes_is_the_header_the_probe_reads() {
    event_schema::run_the_run_started_this_module_writes_is_the_header_the_probe_reads();
}

#[test]
fn the_run_header_records_each_resource_identity_in_its_own_slot() {
    event_schema::run_the_run_header_records_each_resource_identity_in_its_own_slot();
}

#[test]
fn a_halt_is_attributed_to_the_key_its_carrier_names() {
    run_outcomes::run_a_halt_is_attributed_to_the_key_its_carrier_names();
}

#[test]
fn a_budget_stop_is_scoped_to_the_exact_epoch_that_hit_the_ceiling() {
    run_outcomes::run_a_budget_stop_is_scoped_to_the_exact_epoch_that_hit_the_ceiling();
}

#[test]
fn a_topology_schema_is_exactly_four_and_nothing_near_it() {
    event_schema::run_a_topology_schema_is_exactly_four_and_nothing_near_it();
}

#[test]
fn the_commit_corpus_shares_no_run_a_comparison_could_key_on() {
    publication::run_the_commit_corpus_shares_no_run_a_comparison_could_key_on();
}

#[test]
fn merge_prepared_self_consistency_over_the_crossed_disposition_grid() {
    publication::run_merge_prepared_self_consistency_over_the_crossed_disposition_grid();
}

#[test]
fn a_fast_publication_publishes_the_commit_that_was_judged() {
    publication::run_a_fast_publication_publishes_the_commit_that_was_judged();
}

#[test]
fn a_fast_publication_carrying_a_verification_record_is_refused() {
    publication::run_a_fast_publication_carrying_a_verification_record_is_refused();
}

#[test]
fn a_candidate_commit_is_parented_on_the_base_its_worktree_used() {
    publication::run_a_candidate_commit_is_parented_on_the_base_its_worktree_used();
}

fn answered_with(answer: Answer4) -> TopologyEventBody {
    TopologyEventBody::QuestionAnswered {
        data: QuestionAnswered4 {
            key: task_key(3),
            question: QuestionId::from("q-park-0007"),
            answer,
            via: "terminal".to_owned(),
            text: None,
        },
    }
}

#[test]
fn exactly_two_carriers_can_halt_a_run_and_only_when_their_policy_says_so() {
    run_outcomes::run_exactly_two_carriers_can_halt_a_run_and_only_when_their_policy_says_so();
}

#[test]
fn a_settlement_retains_a_session_only_when_it_retained_the_generation() {
    run_outcomes::run_a_settlement_retains_a_session_only_when_it_retained_the_generation();
}

#[test]
fn an_answer_and_its_override_must_name_the_same_question_task_and_option() {
    questions_and_parking::run_an_answer_and_its_override_must_name_the_same_question_task_and_option();
}

#[test]
fn a_question_is_complete_only_when_it_can_actually_be_answered() {
    questions_and_parking::run_a_question_is_complete_only_when_it_can_actually_be_answered();
}

#[test]
fn a_human_finding_always_parks_and_a_park_always_carries_an_answerable_question() {
    questions_and_parking::run_a_human_finding_always_parks_and_a_park_always_carries_an_answerable_question();
}

#[test]
fn every_infrastructure_kind_is_distinguishable_on_the_wire() {
    questions_and_parking::run_every_infrastructure_kind_is_distinguishable_on_the_wire();
}
