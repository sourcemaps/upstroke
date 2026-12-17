use crate::topology::effects::{
    AnswerSite, ContainerSite, EffectSiteId, EntryPhase, EventSite, InjectionMode, LockSite,
    ObjectSite, ProcessSite, RefSite, ReportSite, RunDirSite, SnapshotSite, SubEffectPoint,
    WorktreeSite,
};

use super::Claim;

pub const CLAIMS: &[Claim] = &[
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::WriteIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::WriteIntent),
        phase: EntryPhase::After,
        test: "engine::topology::dispatch::tests::kill_after_dispatch_recreates_worktree_without_spend",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Add),
        phase: EntryPhase::Before,
        test: "engine::topology::dispatch::tests::kill_after_dispatch_recreates_worktree_without_spend",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Add),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Verify),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Verify),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_dispatch_recorded_before_this_rule_resumes_at_the_base_it_recorded",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Remove),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::Remove),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_resume_over_a_stale_queued_candidate_with_nothing_staged_takes_the_staging_path_and_publishes_the_proposal",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::AddStaging),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::AddStaging),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
        phase: EntryPhase::After,
        test: "engine::topology::attempt::tests::attempt_kill_child",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::Add),
        phase: EntryPhase::Before,
        test: "engine::topology::attempt::tests::attempt_kill_child",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::Add),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::Remove),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::Remove),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CreateIntegration),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_resume_over_a_creation_that_stopped_after_removing_its_marker_creates_the_integration_ref_once",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CreateIntegration),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_resume_over_a_creation_that_stopped_after_creating_its_integration_ref_adopts_it",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_dependent_task_is_dispatched_into_its_dependencys_merged_work",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_dependent_task_is_dispatched_into_its_dependencys_merged_work",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CreateCandidates),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::CreateCandidates),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::candidate_sequence_kill_child",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeleteCandidatesRef),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::PinCandidatePrepared),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::candidate_sequence_kill_child",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::PinCandidatePrepared),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeleteCandidatePin),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::PinPrepared),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::staging_path_kill_child",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::PinPrepared),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_gate_spawn_failure_during_integration_verification_defers_inside_max_defers",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeletePreparedPin),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Ref(RefSite::DeletePreparedPin),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateStage),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateStage),
        phase: EntryPhase::After,
        test: "engine::topology::attempt::tests::attempt_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateWriteTree),
        phase: EntryPhase::Before,
        test: "engine::topology::attempt::tests::attempt_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateWriteTree),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_budget_stopped_run_with_a_retained_generation_is_closed_run_ending_and_ends",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        phase: EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::attempt::tests::attempt_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_kill_before_the_candidate_commit_is_written_is_settled_interrupted_and_the_next_generation_writes_it",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::candidate_sequence_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        phase: EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::candidate_sequence_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::ProposalCherryPick),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_clean_staging_worktree_left_at_the_integration_head_is_reclaimed_and_the_candidate_integrates",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::ProposalCherryPick),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::staging_path_kill_child",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::RepairMaterialize),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::Object(ObjectSite::RepairMaterialize),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::CreatePublicDir),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageMarker),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageMarker),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishMarker),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishMarker),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_resume_over_a_creation_that_stopped_after_removing_its_marker_creates_the_integration_ref_once",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        phase: EntryPhase::Before,
        test: "engine::topology::startup::tests::a_creation_stopped_before_its_private_half_leaves_a_released_run_lock_the_census_reclaims_public_only",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::CreatePrivateDir),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageOwnerRecord),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageOwnerRecord),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishOwnerRecord),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishOwnerRecord),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::StageCommitRecord),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::PublishCommitRecord),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WritePlan),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WritePlan),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_created_run_hands_itself_to_the_loop",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WriteReport),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WriteReport),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::Report(ReportSite::Write),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_before_the_effect",
    },
    Claim {
        site: EffectSiteId::Report(ReportSite::Write),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_report_before_each_cleanup_step_after_the_effect",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload),
        phase: EntryPhase::Before,
        test: "engine::tests::question_payload_kill_child",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload),
        phase: EntryPhase::After,
        test: "engine::tests::question_payload_kill_child",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        phase: EntryPhase::Before,
        test: "engine::topology::startup::tests::a_husk_whose_private_half_refused_removal_is_reclaimed_by_the_next_census_private_half_first",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_during_recovery_repeats_recovery",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_during_recovery_repeats_recovery",
    },
    Claim {
        site: EffectSiteId::RunDir(RunDirSite::RemovePublicHusk),
        phase: EntryPhase::After,
        test: "engine::topology::startup::tests::a_husk_whose_public_removal_erred_after_completing_is_gone_for_the_next_census",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Create,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::emit::tests::open_log_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Create,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::create::tests::an_error_after_the_log_is_created_refuses_the_run_resumably_and_the_next_creation_opens_it_again",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::TruncateTornTail,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::emit::tests::open_log_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::TruncateTornTail,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::recover::tests::an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::SyncPrefix,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::coverage::tests::event_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::OpenLog),
        phase: EntryPhase::Point {
            point: SubEffectPoint::SyncPrefix,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::recover::tests::barrier_sync_failure_before_cas_issues_no_cas_and_converges_after_loss",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::ProvePrefixStable),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::ProvePrefixStable),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Before,
        test: "engine::topology::attempt::tests::a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::After,
        test: "engine::topology::attempt::tests::a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::create::tests::create_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::coverage::tests::every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Point {
            point: SubEffectPoint::WrittenFull,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::coverage::tests::every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::create::tests::create_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendFirst),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::coverage::tests::every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::kill_after_run_finished_before_report",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::kill_after_run_finished_before_report",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::closure_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::recover::tests::append_error_inside_closure_ends_command_and_resume_completes_closure",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Point {
            point: SubEffectPoint::WrittenFull,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::emit::tests::append_error_with_failed_prefix_sync_reports_undetermined_without_effects",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::settle::tests::settlement_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::Append),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::emit::tests::a_refusal_before_the_append_was_entered_does_not_run_the_protocol",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Before,
        test: "engine::topology::emit::tests::a_kill_before_the_informational_append_leaves_the_prefix_and_the_next_process_appends_the_line",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::After,
        test: "engine::topology::emit::tests::informational_append_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::emit::tests::informational_append_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::emit::tests::a_written_error_at_the_informational_append_is_absent_and_the_next_process_appends_the_line",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Point {
            point: SubEffectPoint::WrittenFull,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::emit::tests::a_written_full_error_at_the_informational_append_is_present_and_the_next_open_proves_it",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::emit::tests::informational_append_kill_child",
    },
    Claim {
        site: EffectSiteId::Event(EventSite::AppendInformational),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::topology::coverage::tests::every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::StageWrite),
        phase: EntryPhase::Before,
        test: "engine::topology::coverage::tests::the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::StageWrite),
        phase: EntryPhase::After,
        test: "engine::topology::coverage::tests::the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::PublishRename),
        phase: EntryPhase::Before,
        test: "engine::topology::coverage::tests::the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::PublishRename),
        phase: EntryPhase::After,
        test: "engine::topology::coverage::tests::the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::Ingest),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_kill_before_an_answer_is_read_leaves_the_question_open_and_the_next_incarnation_ingests_it",
    },
    Claim {
        site: EffectSiteId::Answer(AnswerSite::Ingest),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_kill_after_an_answer_is_read_appends_nothing_and_the_next_incarnation_ingests_it",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::AcquireRun),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::AcquireRun),
        phase: EntryPhase::After,
        test: "engine::topology::startup::tests::a_run_lock_whose_acquisition_erred_after_taking_it_leaves_a_husk_the_census_reclaims_public_only",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::AcquireWorktree),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fault_before_the_worktree_lease_is_taken_ends_the_resume_and_the_next_resume_takes_it",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::AcquireWorktree),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fault_after_the_worktree_lease_is_taken_ends_the_resume_with_it_released_and_the_next_resume_takes_it_again",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::Release),
        phase: EntryPhase::Before,
        test: "engine::topology::create::tests::a_commit_record_stat_that_cannot_answer_retains_both_halves_and_releases_the_lock",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::Release),
        phase: EntryPhase::After,
        test: "engine::topology::create::tests::a_commit_record_stat_that_cannot_answer_retains_both_halves_and_releases_the_lock",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::CreateWorktreeLockFile),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fault_before_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_creates_it",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::CreateWorktreeLockFile),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fault_after_the_worktree_lock_file_is_created_ends_the_resume_and_the_next_resume_adopts_it",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::ObserveCleanupHold),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Lock(LockSite::ObserveCleanupHold),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_binding_answer_naming_no_frozen_option_is_refused_before_any_append",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::an_error_before_the_workers_process_is_spawned_spawns_nothing_and_the_next_step_spawns_it",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Terminate),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_fault_before_the_workers_termination_ends_the_step_and_the_next_resume_converges",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Terminate),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_fault_after_the_workers_termination_ends_the_step_and_the_next_resume_converges",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::AmbientJobJoined,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::AmbientJobJoined,
            mode: InjectionMode::ErrorReturn,
        },
        test: "engine::tests::a_resume_whose_ambient_job_join_errs_runs_nothing_and_the_next_resume_converges",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::CreatedSuspended,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::PrivateJobAssigned,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Resumed,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::ReaperStarted,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::PreExecPgidAndRegister,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Exec,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Process(ProcessSite::Spawn),
        phase: EntryPhase::Point {
            point: SubEffectPoint::Registered,
            mode: InjectionMode::Kill,
        },
        test: "engine::topology::recover::tests::process_spawn_kill_child",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::WriteIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::WriteIntent),
        phase: EntryPhase::After,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Create),
        phase: EntryPhase::Before,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Create),
        phase: EntryPhase::After,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Start),
        phase: EntryPhase::Before,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Start),
        phase: EntryPhase::After,
        test: "engine::topology::coverage::tests::the_container_launch_funnels_execute_both_phases_under_the_production_adapter",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::MountGitView),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::container_mount_kill_child",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::MountGitView),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::container_mount_kill_child",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Stop),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Stop),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Remove),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::Remove),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::UnmountGitView),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::UnmountGitView),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::RemoveIntent),
        phase: EntryPhase::Before,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
    Claim {
        site: EffectSiteId::Container(ContainerSite::RemoveIntent),
        phase: EntryPhase::After,
        test: "engine::topology::recover::tests::a_lost_gate_container_is_reclaimed_by_the_next_resume_before_the_verification_is_settled",
    },
];
