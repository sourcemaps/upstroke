use super::*;
use crate::engine::topology::identity::ReservationKind;
use crate::engine::topology::scaffold::{ALPHA, BETA, Run, VerifyReview};
use crate::topology::effects::{EffectSiteId, HookPhase, ObjectSite, WorktreeSite};
use crate::topology::events::{
    GenerationId, RejectionDisposition, TopologyEvent, VerificationVerdict,
};
use crate::topology::fold::{TaskState, TopologyFold};
use crate::workspace_manager::fixture::git;

fn count_objects(run: &Run) -> u64 {
    let listing = git(&run.fixture.base, &["count-objects", "-v"]);
    listing
        .lines()
        .filter_map(|line| line.split_once(": "))
        .filter(|(name, _)| *name == "count" || *name == "in-pack")
        .map(|(_, value)| value.trim().parse::<u64>().expect("a count"))
        .sum()
}

fn integrate_through(run: &mut Run, candidate: &CandidateRef) -> Result<Terminal, UpstrokeError> {
    let request =
        IntegrationRequest::from_log(run.emitter.fold(), &run.emitter.durable_events(), candidate)?;
    run.reservations
        .take(candidate.key, ReservationKind::Integration)?;
    let manager = run.fixture.manager.clone();
    let outcome = integrate(run, &manager, &request);
    if outcome.is_err() && !run.reservations.is_empty() {
        run.reservations
            .cancel(candidate.key, ReservationKind::Integration)?;
    }
    outcome
}

#[track_caller]
fn published(terminal: Terminal) -> Published {
    match terminal {
        Terminal::Merged(published) => published,
        other => panic!("expected a publication, reached {other:?}"),
    }
}

fn merge_prepared_of_sequence(run: &Run, sequence: SequenceId) -> MergePrepared {
    run.emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergePrepared { data } if data.sequence == sequence => Some(*data),
            _ => None,
        })
        .expect("a durable merge_prepared for the sequence")
}

fn merge_prepared_of(run: &Run) -> MergePrepared {
    run.emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergePrepared { data } => Some(*data),
            _ => None,
        })
        .expect("a durable merge_prepared")
}

#[test]
fn fast_path_publishes_exact_candidate_without_staging_or_proposal_object() {
    let mut run = Run::started("fast-path");
    let candidate = run.queue_candidate(ALPHA);
    assert_eq!(run.head().as_deref(), Some(run.base().as_str()));
    let objects_before = count_objects(&run);
    let kinds_before = run.emitter.durable_kinds();
    let mark = run.mark();

    run.harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .begin_fast_sequence("s0");
    let published =
        published(integrate_through(&mut run, &candidate).expect("the fast path publishes"));
    run.harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .end_fast_sequence();

    assert_eq!(published.sequence, SequenceId(0));
    assert_eq!(published.merged_sha, candidate.commit_sha);
    assert_eq!(published.satisfies, vec![ALPHA]);

    assert_eq!(run.head().as_deref(), Some(candidate.commit_sha.as_str()));
    assert_eq!(
        count_objects(&run),
        objects_before,
        "a fast publication creates no object: nothing was cherry-picked, snapshotted or pinned"
    );

    let mut expected = kinds_before;
    expected.push("merge_prepared");
    expected.push("task_merged");
    assert_eq!(run.emitter.durable_kinds(), expected);

    let prepared = merge_prepared_of(&run);
    assert_eq!(prepared.disposition, PreparedDisposition::Fast);
    assert_eq!(prepared.expected_head, run.base());
    assert_eq!(prepared.proposed_sha, candidate.commit_sha);
    assert_eq!(prepared.candidate_sha, candidate.commit_sha);
    assert_eq!(prepared.prepared_ref, None);
    assert_eq!(prepared.verification, None);
    assert_eq!(
        prepared.verification_source,
        VerificationSource::CandidatePrepared {
            key: ALPHA,
            generation: GenerationId(0)
        }
    );

    {
        let harness = run
            .harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sequence = harness
            .fast_sequence("s0")
            .expect("the suite began the sequence");
        for site in [
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            EffectSiteId::Worktree(WorktreeSite::AddStaging),
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            EffectSiteId::Ref(RefSite::PinPrepared),
        ] {
            assert!(
                !sequence.ran(site),
                "`{site}` executed inside the fast sequence"
            );
        }
        assert!(
            sequence.ran(EffectSiteId::Ref(RefSite::CompareAndSwapIntegration)),
            "the sequence never swapped the ref"
        );
    }
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Staging { .. })),
        "a `merge/s<seq>` intent was written for a fast sequence"
    );

    let prepared_at = run.order_after(
        mark,
        EffectSiteId::Event(crate::topology::effects::EventSite::Append),
        HookPhase::After,
    );
    let swapped_at = run.order_after(
        mark,
        EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
        HookPhase::Before,
    );
    let merged_at = run.order_after(
        swapped_at,
        EffectSiteId::Event(crate::topology::effects::EventSite::Append),
        HookPhase::Before,
    );
    assert!(
        prepared_at < swapped_at && swapped_at < merged_at,
        "the order was prepared {prepared_at}, swap {swapped_at}, merged {merged_at}"
    );

    assert_eq!(run.task_state(ALPHA), TaskState::Merged);
    assert!(run.emitter.fold().transaction().is_none());
    assert!(run.emitter.fold().queue().expect("started").is_empty());
    assert_eq!(run.emitter.fold().pipeline_held(), 0);
    assert!(run.reservations.balances());
    assert!(
        !run.emitter
            .fold()
            .leases()
            .expect("started")
            .any_candidate_or_lineage(),
        "the candidate lease was released at task_merged"
    );
    run.replay_twice_equal();
}

fn passing_reviewer() -> crate::engine::topology::attempt::ReviewerPlan {
    crate::engine::topology::attempt::ReviewerPlan {
        agent: crate::runner::AgentId::new(crate::engine::topology::scaffold::REVIEW_AGENT),
        profile: crate::review::profile_for(
            crate::engine::topology::scaffold::REVIEW_AGENT,
            "review-model",
            "review",
            crate::ir::Effort::High,
        ),
        lens: crate::review::Lens::Acceptance,
        preflight_cli_version: None,
        timeout: std::time::Duration::from_secs(120),
    }
}

#[derive(Debug, Clone, Copy)]
enum Shape {
    Fast,
    StaleClean,
    AlreadyPresent,
    Conflict,
    CodeRejected,
    Deferred,
    Parked,
}

const EVERY_INTEGRATE_SHAPE: [Shape; 7] = [
    Shape::Fast,
    Shape::StaleClean,
    Shape::AlreadyPresent,
    Shape::Conflict,
    Shape::CodeRejected,
    Shape::Deferred,
    Shape::Parked,
];

#[test]
fn terminal_shape_coverage_table_drives_every_shape_and_each_converges_on_replay() {
    for shape in EVERY_INTEGRATE_SHAPE {
        let tag = format!("table-{}", format!("{shape:?}").to_lowercase());
        let mut run = match shape {
            Shape::Deferred => Run::started_with_max_defers(&tag, 2),
            _ => Run::started(&tag),
        };
        match shape {
            Shape::Fast | Shape::Conflict => {}
            Shape::StaleClean | Shape::AlreadyPresent => {
                run.verify_gates.push(passing_gate());
                run.verify_reviewers.push(passing_reviewer());
            }
            Shape::CodeRejected => {
                run.verify_gates.push(passing_gate());
                run.verify_reviewers.push(passing_reviewer());
                run.verify_review = VerifyReview::NeedsChanges;
            }
            Shape::Parked => {
                run.verify_gates.push(passing_gate());
                run.verify_reviewers.push(passing_reviewer());
                run.verify_review = VerifyReview::NeedsHuman;
            }
            Shape::Deferred => {
                run.verify_gates.push(passing_gate());
                run.verify_reviewers.push(passing_reviewer());
                run.verify_review =
                    VerifyReview::Unavailable(crate::ir::OutcomeStatus::RateLimited);
            }
        }

        let terminal = if let Shape::Fast = shape {
            let candidate = run.queue_candidate(ALPHA);
            integrate_through(&mut run, &candidate).expect("fast is exact-base")
        } else {
            let (a_path, b_path, a_body, b_body) = match shape {
                Shape::AlreadyPresent => (
                    "shared.txt",
                    "shared.txt",
                    "the shared change
",
                    "the shared change
",
                ),
                Shape::Conflict => (
                    "shared.txt",
                    "shared.txt",
                    "alpha's line
",
                    "beta's line
",
                ),
                _ => (
                    "a.txt", "b.txt", "alpha
", "beta
",
                ),
            };
            let first = run.queue_candidate_editing(ALPHA, a_path, a_body);
            let second = run.queue_candidate_editing(BETA, b_path, b_body);
            published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
            integrate_through(&mut run, &second).expect("beta reaches its terminal")
        };

        match shape {
            Shape::Fast => {
                published(terminal);
                assert_eq!(
                    merge_prepared_of_sequence(&run, SequenceId(0)).disposition,
                    PreparedDisposition::Fast,
                    "fast"
                );
            }
            Shape::StaleClean => {
                published(terminal);
                assert_eq!(
                    merge_prepared_of_sequence(&run, SequenceId(1)).disposition,
                    PreparedDisposition::StaleClean,
                    "stale_clean"
                );
            }
            Shape::AlreadyPresent => {
                published(terminal);
                assert_eq!(
                    merge_prepared_of_sequence(&run, SequenceId(1)).disposition,
                    PreparedDisposition::AlreadyPresent,
                    "already_present"
                );
            }
            Shape::Conflict => {
                assert!(
                    matches!(terminal, Terminal::Rejected { .. }),
                    "conflict rejects"
                );
                assert!(
                    matches!(
                        rejected_of(&run).disposition,
                        crate::topology::events::RejectionDisposition::Conflict { .. }
                    ),
                    "the rejection is a conflict"
                );
            }
            Shape::CodeRejected => {
                assert!(
                    matches!(terminal, Terminal::Rejected { .. }),
                    "code rejection rejects"
                );
                assert!(
                    matches!(
                        rejected_of(&run).disposition,
                        crate::topology::events::RejectionDisposition::CodeRejected { .. }
                    ),
                    "the rejection is code-attributed"
                );
            }
            Shape::Deferred => {
                assert!(
                    matches!(terminal, Terminal::Unavailable { parked: false, .. }),
                    "an infrastructure outage inside the allowance defers"
                );
                assert!(matches!(
                    unavailable_of(&run).outcome,
                    crate::topology::events::UnavailableOutcome::Deferred { .. }
                ));
            }
            Shape::Parked => {
                assert!(
                    matches!(terminal, Terminal::Unavailable { parked: true, .. }),
                    "a human-required verdict parks"
                );
                assert!(matches!(
                    unavailable_of(&run).outcome,
                    crate::topology::events::UnavailableOutcome::Parked { .. }
                ));
            }
        }
        if matches!(shape, Shape::Conflict | Shape::CodeRejected) {
            let rejected = rejected_of(&run);
            let target = run
                .fixture
                .manager
                .direct_ref_target(rejected.candidate.candidate_ref.as_str())
                .expect("the rejected candidate's candidates ref is readable");
            assert_eq!(
                target.as_deref(),
                Some(rejected.candidate.commit_sha.as_str()),
                "{shape:?}: after `merge_rejected` the rejected candidate's candidates ref \
                 still names the candidate"
            );
            assert!(
                run.fixture
                    .manager
                    .object_exists(rejected.candidate.commit_sha.as_str())
                    .expect("the object store is readable"),
                "{shape:?}: the rejected candidate's commit object is still in the store"
            );
        }
        if !matches!(shape, Shape::Fast | Shape::Conflict) {
            let started = run
                .emitter
                .durable_events()
                .into_iter()
                .find_map(|event| match event.body {
                    TopologyEventBody::MergeVerificationStarted { data }
                        if data.sequence == SequenceId(1) =>
                    {
                        Some(data)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{shape:?}: no verification started"));
            assert_eq!(
                gate_heads(&run),
                vec![started.proposed_sha.0.clone()],
                "{shape:?}: the gate judged the recorded proposal"
            );
            assert_ne!(
                started.proposed_sha, started.candidate.commit_sha,
                "{shape:?}: a verified sequence never proposes the candidate commit itself"
            );
            let reviews = review_runs(&run);
            assert_eq!(reviews.len(), 1, "{shape:?}: one reviewer ran");
            assert_eq!(
                reviews[0].head_at_spawn.as_deref(),
                Some(started.proposed_sha.as_str()),
                "{shape:?}: the reviewer judged the recorded proposal"
            );
            assert_eq!(
                reviews[0].workspace,
                review_snapshot_path(&run, 1, 0),
                "{shape:?}: the reviewer's checkout is its own exact snapshot"
            );
            assert_ne!(
                reviews[0].workspace,
                gate_workspace(&run),
                "{shape:?}: the reviewer shared the gate's snapshot"
            );
            let staging_path = run.fixture.manager.slot_path(&staging_slot(SequenceId(1)));
            assert!(
                run.runner
                    .ran()
                    .iter()
                    .all(|ran| ran.workspace != staging_path),
                "{shape:?}: a process ran in the staging worktree"
            );
        }
        run.replay_twice_equal();
    }
}

#[test]
fn a_conflicting_candidate_is_rejected_with_an_atomic_repair_before_any_repair_effect() {
    let mut run = Run::started("conflict");
    let first = run.queue_candidate_editing(ALPHA, "shared.txt", "alpha's line\n");
    let second = run.queue_candidate_editing(BETA, "shared.txt", "beta's line\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    let head = run.head().expect("head moved");

    let kinds_before = run.emitter.durable_kinds();
    let mark = run.mark();
    let terminal = integrate_through(&mut run, &second).expect("beta conflicts");
    let Terminal::Rejected { sequence, key } = terminal else {
        panic!("a conflict must reject, reached {terminal:?}");
    };
    assert_eq!((sequence, key), (SequenceId(1), BETA));

    assert_eq!(run.task_state(BETA), TaskState::AwaitingRepair);
    let repair = TaskKey(
        u32::try_from(run.emitter.fold().registry().expect("registry").len() - 1)
            .expect("a small fixture registry"),
    );
    assert_eq!(run.task_state(repair), TaskState::Pending);
    let rejected = run
        .emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergeRejected { data } => Some(*data),
            _ => None,
        })
        .expect("a durable merge_rejected");
    assert!(matches!(
        rejected.disposition,
        crate::topology::events::RejectionDisposition::Conflict { .. }
    ));
    assert_eq!(rejected.rejecting_head.0, head);
    assert_eq!(
        rejected.repair.entry.origin,
        crate::topology::registry::Origin::MergeRepair
    );
    assert_eq!(
        rejected.repair.entry.lineage,
        Some(crate::topology::registry::Lineage {
            root: BETA,
            parent: BETA,
            index: 0
        })
    );
    assert!(
        matches!(
            rejected.repair.admission,
            crate::topology::events::SpawnAdmission::Runnable
        ),
        "the first repair of a run with automatic repairs is runnable"
    );

    let mut expected_kinds = kinds_before;
    expected_kinds.push("merge_rejected");
    assert_eq!(
        run.emitter.durable_kinds(),
        expected_kinds,
        "the rejection is the only append of the sequence"
    );
    for site in [
        EffectSiteId::Worktree(WorktreeSite::WriteIntent),
        EffectSiteId::Worktree(WorktreeSite::Add),
    ] {
        assert_eq!(
            run.count_after(mark, site, HookPhase::Before),
            0,
            "`{site}` executed after the rejection: a repair effect before dispatch"
        );
    }
    let repair_slot = crate::engine::topology::dispatch::task_slot(repair, GenerationId(0));
    assert!(
        !run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .any(|slot| matches!(slot, crate::workspace_manager::Slot::Task { .. }))
            && !run.fixture.manager.slot_path(&repair_slot).exists(),
        "the registered repair has no worktree and no intent"
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Staging { .. })),
        "the staging worktree survived the rejection"
    );
    run.replay_twice_equal();
}

#[test]
fn infrastructure_failure_defers_then_parks_at_max_defers() {
    let mut run = Run::started_with_max_defers("infra-defer", 2);
    run.verify_reviewers.push(passing_reviewer());
    run.verify_review = VerifyReview::Unavailable(crate::ir::OutcomeStatus::RateLimited);
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));

    let terminal = integrate_through(&mut run, &second).expect("beta defers");
    assert!(matches!(
        terminal,
        Terminal::Unavailable { parked: false, .. }
    ));
    let unavailable = unavailable_of(&run);
    assert!(matches!(
        unavailable.outcome,
        crate::topology::events::UnavailableOutcome::Deferred { defers: 1 }
    ));
    assert_eq!(
        run.task_state(BETA),
        TaskState::AwaitingMerge,
        "a deferred task stays awaiting merge"
    );
    assert!(
        !run.emitter.fold().integration_admissible(),
        "a deferred candidate is not eligible until the wake"
    );

    run.wake_deferred();
    assert!(
        run.emitter.fold().integration_admissible(),
        "the wake re-enabled the candidate"
    );
    let terminal = integrate_through(&mut run, &second).expect("beta parks at the limit");
    assert!(matches!(
        terminal,
        Terminal::Unavailable { parked: true, .. }
    ));
    let unavailable = run
        .emitter
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::MergeVerificationUnavailable { data } => Some(data),
            _ => None,
        })
        .next_back()
        .expect("the second unavailable");
    assert!(matches!(
        unavailable.outcome,
        crate::topology::events::UnavailableOutcome::Parked { .. }
    ));
    assert_eq!(run.task_state(BETA), TaskState::AwaitingInput);
    run.replay_twice_equal();
}

fn review_runs(run: &Run) -> Vec<crate::engine::topology::scaffold::Ran> {
    run.runner
        .ran()
        .into_iter()
        .filter(|ran| ran.role == crate::runner::ExecutionRole::Review)
        .collect()
}

fn gate_workspace(run: &Run) -> std::path::PathBuf {
    run.runner
        .ran()
        .into_iter()
        .find(|ran| ran.role == crate::runner::ExecutionRole::Gate)
        .map(|ran| ran.workspace)
        .expect("the gate ran")
}

fn review_snapshot_path(run: &Run, sequence: u64, pass: u32) -> std::path::PathBuf {
    run.fixture
        .manager
        .slot_path(&crate::workspace_manager::Slot::Snapshot {
            name: crate::workspace_manager::SnapshotName::integration_review(sequence, pass),
        })
}

fn gate_heads(run: &Run) -> Vec<String> {
    run.runner
        .ran()
        .into_iter()
        .filter(|ran| ran.role == crate::runner::ExecutionRole::Gate)
        .map(|ran| {
            ran.head_at_spawn
                .unwrap_or_else(|| panic!("gate `{}` ran outside a checkout", ran.invocation))
        })
        .collect()
}

fn passing_gate() -> crate::engine::topology::attempt::GatePlan {
    crate::engine::topology::attempt::GatePlan {
        name: "scaffold-gate".to_owned(),
        command: crate::runner::CommandSpec::new("gate").arg("--check"),
        timeout: std::time::Duration::from_secs(60),
    }
}

fn rejected_of(run: &Run) -> crate::topology::events::MergeRejected {
    run.emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergeRejected { data } => Some(*data),
            _ => None,
        })
        .expect("a durable merge_rejected")
}

fn unavailable_of(run: &Run) -> crate::topology::events::MergeVerificationUnavailable {
    run.emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergeVerificationUnavailable { data } => Some(data),
            _ => None,
        })
        .expect("a durable merge_verification_unavailable")
}

#[cfg(test)]
mod publish_guards;
#[cfg(test)]
mod verification_and_head;
