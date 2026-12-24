#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(test)]
mod attempt_starts;
#[cfg(test)]
mod binding_overrides;
#[cfg(test)]
mod candidate_records;
#[cfg(test)]
mod charges;
#[cfg(test)]
mod preparation_and_promotion;
#[cfg(test)]
mod settlements_and_closes;

#[track_caller]
pub(super) fn attempt_finished_mut(event: &mut TopologyEvent) -> &mut AttemptFinished4 {
    match &mut event.body {
        TopologyEventBody::AttemptFinished { data } => data,
        other => panic!(
            "the fixture builds an `attempt_finished`, and this is a `{}`",
            other.kind()
        ),
    }
}

#[track_caller]
pub(super) fn candidate_prepared_mut(event: &mut TopologyEvent) -> &mut CandidatePrepared {
    match &mut event.body {
        TopologyEventBody::CandidatePrepared { data } => data,
        other => panic!(
            "the fixture builds a `candidate_prepared`, and this is a `{}`",
            other.kind()
        ),
    }
}

pub(super) fn review_pass(pass: &str, outcome: ReviewPassOutcome) -> ReviewRecord {
    ReviewRecord {
        pass: pass.to_owned(),
        agent: "copilot".to_owned(),
        model: "gpt-5.6".to_owned(),
        adapter: Some("copilot".to_owned()),
        preflight_cli_version: Some("0.9.3".to_owned()),
        effort: Some(Effort::Medium),
        pool: Some("copilot-business".to_owned()),
        cost_usd: None,
        outcome,
    }
}

fn attempt_record_for(key: TaskKey, attempt: u32) -> AttemptRecord {
    let mut record = attempt_record(attempt);
    let plan = review_plan(key.0 as usize + 1);
    if plan
        .second_opinion
        .get(key.0 as usize)
        .is_some_and(Option::is_some)
    {
        record
            .reviews
            .push(review_pass("second-opinion", ReviewPassOutcome::Passed));
    }
    record
}

pub(super) fn attempt_record(attempt: u32) -> AttemptRecord {
    AttemptRecord {
        attempt,
        tier: "mid".to_owned(),
        model: "zeta-mid-model".to_owned(),
        pool: Some("codex-plus".to_owned()),
        resumed: false,
        duration: Duration::from_millis(123_456),
        cost_usd: Some(1.25),
        reviews: vec![review_pass("review", ReviewPassOutcome::Passed)],
        session_id: Some("sess-ÜNI-0042".to_owned()),
        usage: Some(Usage {
            input_tokens: Some(9_001),
            output_tokens: Some(313),
            cache_creation_input_tokens: Some(17),
            cache_read_input_tokens: Some(4_096),
            num_turns: Some(6),
            reasoning_output_tokens: Some(101),
        }),
        failure: None,
    }
}

pub(super) fn frozen_binding(fold: &TopologyFold, key: TaskKey, rung: usize) -> RungBinding {
    fold.frozen_rung_binding(key, u32::try_from(rung).expect("a small fixture rung"))
        .expect("the run has started and the fixture task has this rung")
}

pub(super) fn attempt_started(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
    rung: u32,
) -> TopologyEvent {
    ev(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            rung,
            binding: frozen_binding(fold, key, rung as usize),
            pool: Some("codex-plus".to_owned()),
            resume_session: None,
            materialization_observed: None,
        },
    })
}

pub(super) fn attempt_started_resuming(
    fold: &TopologyFold,
    key: TaskKey,
    generation: u32,
    attempt: u32,
    rung: u32,
    session: &str,
) -> TopologyEvent {
    let mut event = attempt_started(fold, key, generation, attempt, rung);
    if let TopologyEventBody::AttemptStarted { data } = &mut event.body {
        data.resume_session = Some(SessionId(session.to_owned()));
    }
    event
}

pub(super) fn settle(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    settlement: AttemptSettlement,
) -> TopologyEvent {
    let mut record = attempt_record(attempt);
    record.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's judged failure".to_owned(),
        detail: None,
    });
    if let AttemptSettlement::Retained {
        retained_session, ..
    } = &settlement
    {
        record.session_id = Some(retained_session.0.clone());
    }
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    })
}

pub(super) fn settle_failing(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    kind: crate::ladder::FailureKind,
    settlement: AttemptSettlement,
) -> TopologyEvent {
    let mut record = attempt_record(attempt);
    record.failure = Some(crate::events::FailureRecord {
        kind,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "the fixture's failure".to_owned(),
        detail: None,
    });
    ev(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key,
            generation: GenerationId(generation),
            attempt: AttemptNumber(attempt),
            record: Box::new(record),
            settlement,
        }),
    })
}

pub(super) fn candidate_of(key: TaskKey, generation: u32) -> CandidateRef {
    CandidateRef {
        key,
        generation: GenerationId(generation),
        commit_sha: sha(&format!("commit-{}-{generation}", key.0)),
        candidate_ref: git_ref(&format!("candidates/{}/{generation}", key.0)),
    }
}

pub(super) fn candidate_prepared(key: TaskKey, generation: u32, base: &CommitSha) -> TopologyEvent {
    candidate_prepared_at(key, generation, 1, base)
}

pub(super) fn candidate_prepared_at(
    key: TaskKey,
    generation: u32,
    attempt: u32,
    base: &CommitSha,
) -> TopologyEvent {
    ev(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key,
            generation: GenerationId(generation),
            attempt: Box::new(attempt_record_for(key, attempt)),
            base_sha: base.clone(),
            parent_sha: base.clone(),
            tree_sha: sha(&format!("tree-{}-{generation}", key.0)),
            commit_sha: sha(&format!("commit-{}-{generation}", key.0)),
            message: format!("  {} candidate  ", key.0),
            prepared_ref: git_ref(&format!("candidate-prepared/{}/{generation}", key.0)),
            candidate_ref: git_ref(&format!("candidates/{}/{generation}", key.0)),
            actual_paths: region(key),
            lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region(key) },
        }),
    })
}

pub(super) fn candidate_created(key: TaskKey, generation: u32) -> TopologyEvent {
    ev(TopologyEventBody::TaskCandidateCreated {
        data: TaskCandidateCreated {
            candidate: candidate_of(key, generation),
        },
    })
}

#[test]
fn an_attempt_starts_in_the_open_generation_at_the_next_number() {
    attempt_starts::run_an_attempt_starts_in_the_open_generation_at_the_next_number();
}

#[test]
fn a_retained_session_belongs_to_the_incarnation_that_retained_it() {
    attempt_starts::run_a_retained_session_belongs_to_the_incarnation_that_retained_it();
}

#[test]
fn an_attempt_runs_the_frozen_binding_or_the_validated_override() {
    attempt_starts::run_an_attempt_runs_the_frozen_binding_or_the_validated_override();
}

#[test]
fn an_override_is_the_binding_the_frozen_admission_authorized_and_no_other() {
    binding_overrides::run_an_override_is_the_binding_the_frozen_admission_authorized_and_no_other(
    );
}

#[test]
fn an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for() {
    binding_overrides::run_an_answer_may_not_take_an_option_its_admission_authorized_no_binding_for(
    );
}

#[test]
fn an_interruption_closes_its_generation_and_returns_its_task_to_pending() {
    settlements_and_closes::run_an_interruption_closes_its_generation_and_returns_its_task_to_pending();
}

#[test]
fn an_override_replaces_the_frozen_binding_for_every_later_attempt() {
    binding_overrides::run_an_override_replaces_the_frozen_binding_for_every_later_attempt();
}

#[test]
fn a_settlement_records_the_disposition_its_holding_admits() {
    settlements_and_closes::run_a_settlement_records_the_disposition_its_holding_admits();
}

#[test]
fn a_settlement_applies_only_to_the_attempt_that_is_running() {
    settlements_and_closes::run_a_settlement_applies_only_to_the_attempt_that_is_running();
}

#[test]
fn a_generation_is_closed_only_from_an_open_class_with_no_attempt() {
    settlements_and_closes::run_a_generation_is_closed_only_from_an_open_class_with_no_attempt();
}

#[test]
fn a_candidate_prepared_whose_record_failed_is_refused() {
    candidate_records::run_a_candidate_prepared_whose_record_failed_is_refused();
}

#[test]
fn a_candidate_prepared_whose_review_did_not_pass_is_refused() {
    candidate_records::run_a_candidate_prepared_whose_review_did_not_pass_is_refused();
}

#[test]
fn candidate_success_is_judged_against_the_tasks_frozen_review_plan() {
    candidate_records::run_candidate_success_is_judged_against_the_tasks_frozen_review_plan();
}

#[test]
fn a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved() {
    candidate_records::run_a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved();
}

#[test]
fn the_door_accepts_exactly_the_passes_the_frozen_entry_obliges() {
    candidate_records::run_the_door_accepts_exactly_the_passes_the_frozen_entry_obliges();
}

#[test]
fn an_attempt_finished_whose_record_says_success_is_refused() {
    settlements_and_closes::run_an_attempt_finished_whose_record_says_success_is_refused();
}

#[test]
fn an_attempt_finished_whose_record_names_another_attempt_is_refused() {
    settlements_and_closes::run_an_attempt_finished_whose_record_names_another_attempt_is_refused();
}

#[test]
fn a_successful_attempt_charges_its_rung_live_and_on_replay() {
    settlements_and_closes::run_a_successful_attempt_charges_its_rung_live_and_on_replay();
}

#[test]
fn a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight() {
    preparation_and_promotion::run_a_candidate_is_prepared_by_the_generation_whose_attempt_is_in_flight();
}

#[test]
fn a_candidate_names_the_attempt_that_produced_it_live_and_on_replay() {
    preparation_and_promotion::run_a_candidate_names_the_attempt_that_produced_it_live_and_on_replay();
}

#[test]
fn a_promotion_names_the_candidate_that_was_prepared() {
    preparation_and_promotion::run_a_promotion_names_the_candidate_that_was_prepared();
}
