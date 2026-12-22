#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn plant_a_budget_stopped_run_whose_finalization_pruned_the_root(
    tag: &str,
) -> (Fixture, crate::topology::events::CandidateRef) {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        tag,
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Retry,
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ],
            ..Damage::default()
        },
    );
    let beta = plant_queued_beta(&fixture);
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    assert!(
        ref_target(&fixture, names.prepared_ref.as_str()).is_some(),
        "{tag}: beta's candidate-prepared pin stands before the budget stop"
    );
    let stopped = drive(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(0.000_001),
            ..DriveSeams::default()
        },
        2,
    );
    let shapes: Vec<String> = stopped.progress.iter().map(progress_shape).collect();
    assert!(
        matches!(
            stopped.progress.get(1),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::BudgetExceeded,
                execution_root_removed: true,
                ..
            }))
        ),
        "{tag}: the run ends BudgetExceeded and finalization removes the execution root: {shapes:?}"
    );
    assert!(
        !fixture.manager().execution_root().exists(),
        "{tag}: the durable state the next resume starts from has no execution root"
    );
    assert_eq!(
        ref_target(&fixture, names.prepared_ref.as_str()),
        None,
        "{tag}: finalization pruned beta's candidate-prepared pin (R23)"
    );
    assert_eq!(
        ref_target(&fixture, beta.candidate_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the authoritative candidates ref stands (R11)"
    );
    (fixture, beta)
}

#[track_caller]
fn assert_the_resume_integrates_the_queued_candidate(
    fixture: &Fixture,
    beta: &crate::topology::events::CandidateRef,
    resumed: &Driven,
    tag: &str,
) {
    let shapes: Vec<String> = resumed.progress.iter().map(progress_shape).collect();
    assert!(
        resumed
            .progress
            .iter()
            .any(|step| matches!(step, Ok(Progress::Integrated { key, .. }) if *key == BETA)),
        "{tag}: the resume publishes the queued candidate without its pruned pin: {shapes:?}"
    );
    assert_eq!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(beta.commit_sha.as_str()),
        "{tag}: the integration ref is at beta's candidate commit"
    );
    let (once, events) = replayed_with_events(fixture);
    let twice = TopologyFold::replay(fixture.inputs(), &events).expect("replays again");
    assert_eq!(once.state(), twice.state(), "{tag}: replay twice equal");
}

pub(in super::super) fn run_a_resume_after_finalization_pruned_the_execution_root_and_the_pins_recreates_the_root_and_integrates_the_queued_candidate()
 {
    let tag = "pruned-root-and-pins";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    for phase in [HookPhase::Before, HookPhase::After] {
        assert!(
            observed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(create_root, phase),
            "{tag}: the resume recreates the pruned root through `{create_root}` ({phase})"
        );
    }
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

pub(in super::super) fn run_a_fault_after_the_execution_root_is_recreated_leaves_the_root_and_the_next_resume_adopts_it()
 {
    let tag = "root-recreated-then-faulted";
    let (fixture, beta) = plant_a_budget_stopped_run_whose_finalization_pruned_the_root(tag);
    let create_root = EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot);
    let before = fixture.log_bytes();

    let faulted = harness();
    let mut armed = ArmedFinalization::new(&faulted, (create_root, HookPhase::After));
    let error = message(
        &resume_with_real_refs_hooked(&fixture, &mut armed)
            .expect_err("the fault after the root's creation ends the resume"),
    );
    drop(armed);
    assert!(
        error.contains(&format!("{create_root}")) && error.contains("after"),
        "{tag}: the injected error is the one returned: {error}"
    );
    assert!(
        faulted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(create_root, HookPhase::After),
        "{tag}: the armed coordinate was reached"
    );
    assert!(
        fixture.manager().execution_root().is_dir(),
        "{tag}: the root the funnel created stands (R18)"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "{tag}: nothing was appended before the fault"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let resumed = drive_hooked(
        &fixture,
        &DriveSeams {
            run_ceiling_usd: Some(10.0),
            ..DriveSeams::default()
        },
        6,
        &mut hooks,
    );
    drop(hooks);
    assert_eq!(
        observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(create_root, HookPhase::Before),
        0,
        "{tag}: the next resume adopts the root the faulted one created and does not create it \
         again"
    );
    assert_the_resume_integrates_the_queued_candidate(&fixture, &beta, &resumed, tag);
}

/// A lineage member's prepared candidate: it widens its lineage by the region
/// its diff touched and takes no lease of its own.
fn lineage_candidate_prepared(
    fixture: &Fixture,
    key: TaskKey,
    root: TaskKey,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
    paths: &[&str],
) -> TopologyEventBody {
    let first = paths.first().expect("a candidate touches a path");
    let TopologyEventBody::CandidatePrepared { mut data } =
        candidate_prepared_for(fixture, key, commit, tree, names, first)
    else {
        panic!("candidate_prepared_for builds a candidate_prepared")
    };
    let region = PathSet::Prefixes {
        paths: paths
            .iter()
            .map(|path| GitPath((*path).to_owned()))
            .collect(),
    };
    data.actual_paths = region.clone();
    data.lease_effect = crate::topology::events::CandidateLeaseEffect::WidensLineage {
        root,
        paths: region,
    };
    TopologyEventBody::CandidatePrepared { data }
}

/// A commit on `parent` editing several files: `commit_on` for more than one.
fn commit_editing(
    fixture: &Fixture,
    parent: &str,
    files: &[(&str, &str)],
    message: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    for (file, content) in files {
        write_file(&repo.join(file), content.as_bytes());
        git(repo, &["add", "--", file]);
    }
    let tree = git(repo, &["write-tree"]);
    let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
    for (file, _) in files {
        git(repo, &["rm", "-q", "-f", "--", file]);
    }
    CommitSha(commit)
}

/// Two lineages at runtime, overlapping on one path: the younger lineage's
/// repair has already queued its candidate when the older lineage's repair has
/// not started. The loop dispatches the older repair first (the younger
/// candidate is queued but ineligible behind the older lineage it overlaps),
/// publishes the older lineage, and only then the younger — lineage order,
/// not queue position.
pub(in super::super) fn run_two_lineages_publish_in_lineage_order_and_the_younger_candidate_waits_behind_the_older()
 {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::two_tasks("two-lineages");
    let alpha = plant_queued_candidate(&fixture);
    let beta = plant_queued_beta(&fixture);
    let base = fixture.base_sha.clone();

    let reject =
        |candidate: &crate::topology::events::CandidateRef, sequence: u32, contended: &[&str]| {
            let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
            let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
            let paths = PathSet::Prefixes {
                paths: contended
                    .iter()
                    .map(|path| GitPath((*path).to_owned()))
                    .collect(),
            };
            let rejection = crate::engine::topology::repair::merge_rejected(
                &fold,
                &FixedIds,
                candidate,
                base.clone(),
                crate::topology::events::SequenceId(sequence),
                crate::topology::events::RejectionDisposition::Conflict {
                    paths: paths.clone(),
                },
                paths,
            )
            .expect("the conflict registers a repair");
            assert!(
                matches!(
                    rejection.repair.admission,
                    crate::topology::events::SpawnAdmission::Runnable
                ),
                "sequence {sequence}: the first repair of a lineage is runnable"
            );
            append_events(
                &fixture,
                &[TopologyEventBody::MergeRejected {
                    data: Box::new(rejection.clone()),
                }],
            );
            rejection
        };
    // Both conflicts contend `shared.txt`, so the two lineage regions overlap
    // and the younger lineage's candidate, which touches it, queues behind the
    // older lineage.
    let rejection_a = reject(&alpha.candidate, 0, &["candidate.txt", "shared.txt"]);
    let repair_a = rejection_a.repair.key;
    let rejection_b = reject(&beta, 1, &["other.txt", "shared.txt"]);
    let repair_b = rejection_b.repair.key;
    assert!(
        repair_a < repair_b,
        "the older lineage's repair registered first"
    );

    // The younger lineage's repair already ran to a candidate.
    let repaired_b = commit_editing(
        &fixture,
        base.as_str(),
        &[
            ("other.txt", "another task, repaired\n"),
            ("shared.txt", "the younger lineage's resolution\n"),
        ],
        "upstroke: task 3 attempt 1",
    );
    let tree_b = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{repaired_b}^{{tree}}")],
    ));
    let names_b = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, repair_b, GEN);
    for refname in [&names_b.prepared_ref, &names_b.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), repaired_b.as_str()],
        );
    }
    let candidate_b = crate::topology::events::CandidateRef {
        key: repair_b,
        generation: GEN,
        commit_sha: repaired_b.clone(),
        candidate_ref: names_b.candidate_ref.clone(),
    };
    append_events(
        &fixture,
        &[
            repair_dispatched_in(&rejection_b, repair_b, GEN, BETA),
            repair_attempt_started(repair_b, 1),
            lineage_candidate_prepared(
                &fixture,
                repair_b,
                BETA,
                &repaired_b,
                &tree_b,
                &names_b,
                &["other.txt", "shared.txt"],
            ),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate_b,
                },
            },
        ],
    );
    let before = replayed(&fixture);
    assert!(
        before
            .queue()
            .expect("started")
            .get(repair_b, GEN)
            .is_some(),
        "the younger lineage's candidate is queued"
    );
    assert!(
        before.eligible_integration_candidate().is_none(),
        "and ineligible: it overlaps the older lineage's region, and that lineage has no \
         candidate yet"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 3);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair_a
        ),
        "step 1 dispatches the older lineage's repair rather than integrating the younger's \
         queued candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair_a
        ),
        "step 2 publishes the older lineage: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(3),
                ..
            })) if *key == repair_b
        ),
        "step 3 publishes the younger, re-verified onto the head the older left: {:?}",
        driven.progress
    );
    let merged: Vec<(
        u32,
        Vec<TaskKey>,
        crate::topology::events::MergeLeaseRelease,
    )> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some((
                data.sequence.0,
                data.satisfies.clone(),
                data.lease_release.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        merged,
        vec![
            (
                2,
                vec![ALPHA, repair_a],
                crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
            ),
            (
                3,
                vec![BETA, repair_b],
                crate::topology::events::MergeLeaseRelease::Lineage { root: BETA },
            ),
        ],
        "each publication satisfies its lineage's closure and releases its lineage lease, \
         in lineage order"
    );
    let fold = replayed(&fixture);
    for key in [ALPHA, BETA, repair_a, repair_b] {
        assert_eq!(fold.task_state(key), Some(TaskState::Merged), "task {key}");
    }
    assert!(!fold.leases().expect("started").any_candidate_or_lineage());
    assert!(fold.queue().expect("started").is_empty());
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
}

/// `ST-11` for a repair: a fresh incarnation closes the retained generation
/// with `LineageHeld` (the lineage keeps its region; the generation held no
/// lease of its own) and the loop opens the next generation, which is
/// materialized again from the same recorded source.
pub(in super::super) fn run_a_fresh_incarnation_closes_a_retained_repair_generation_lineage_held_and_the_next_materializes_again()
 {
    let fixture = Fixture::build(
        "retained-repair",
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let retained_worktree =
        plant_repair_worktree(&fixture, repair, rejection.rejecting_head.as_str());
    let retained_slot = crate::engine::topology::dispatch::task_slot(repair, GEN);
    append_events(
        &fixture,
        &[
            repair_dispatched(&rejection, repair, GEN),
            repair_attempt_started(repair, 1),
            for_task(
                repair,
                "repair",
                attempt_finished(1, retained_by_the_creator("the-repairs-session")),
            ),
        ],
    );
    assert!(
        replayed(&fixture).ready_retry(repair),
        "the retained repair generation is retryable by its own incarnation, or the close \
         below closes nothing"
    );
    assert!(
        retained_worktree.exists()
            && fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "the dead incarnation left the retained generation's worktree and intent, or the \
         reclaim below reclaims nothing"
    );

    let harness = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let (recovered, handle) =
        resume_as(&fixture, RESUMER, &runtime_holding_the_record(), &mut hooks)
            .expect("a run with a retained repair session resumes");
    assert_eq!(
        recovered.retained_closed, 1,
        "(e) closes the retained repair generation"
    );
    assert!(
        !retained_worktree.exists(),
        "PR #249's crash review, finding 2: a generation (e) closes owns nothing (R9), so \
         its worktree is reclaimed with the close rather than kept for the life of the run"
    );
    assert!(
        !fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&retained_slot),
        "and its durable intent with it"
    );
    let closed = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::GenerationClosed { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's generation is closed");
    assert_eq!(
        closed.reason,
        crate::topology::events::GenerationCloseReason::ResumeDiscardsRetainedSession
    );
    assert_eq!(
        closed.lease,
        crate::topology::events::LeaseDisposition::LineageHeld,
        "a lineage member's generation closes with the lineage still holding its region"
    );
    assert!(
        !replayed(&fixture).ready_retry(repair),
        "the retained session is gone with the incarnation that held it"
    );

    let seams = DriveSeams::default();
    let runner = driven_runner(&seams);
    let driven = drive_handle(&fixture, handle, &seams, 2, &runner, &mut hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "the next generation of the repair runs to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Integrated { key, .. })) if *key == repair
        ),
        "and merges: {:?}",
        driven.progress
    );
    let dispatches = repair_dispatches(&driven.log, repair);
    assert_eq!(
        dispatches
            .iter()
            .map(|dispatched| dispatched.generation)
            .collect::<Vec<_>>(),
        vec![GEN, GenerationId(1)],
        "a closed generation is never recreated; the repair opens its next one"
    );
    for dispatched in &dispatches {
        assert_eq!(
            dispatched.source_candidate.as_ref(),
            Some(&rejection.candidate),
            "every generation of the repair is materialized from the rejected candidate"
        );
        assert_eq!(
            dispatched.lease,
            LeaseGrant::InheritedLineage { root: ALPHA }
        );
    }
    let starts = attempt_starts_of(&driven.log, repair);
    assert_eq!(
        starts.len(),
        2,
        "the planted attempt and the fresh generation's"
    );
    let fresh = starts[1];
    assert_eq!(fresh.generation, GenerationId(1));
    assert_eq!(fresh.attempt, AttemptNumber(1));
    assert_eq!(
        fresh.resume_session, None,
        "a fresh generation resumes no session: the retained one died with its incarnation"
    );
    assert_eq!(
        fresh.materialization_observed,
        Some(crate::topology::events::Materialization::Clean),
        "and it is materialized again, observing the pick onto its base"
    );
    assert_eq!(
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(REPAIR_MATERIALIZE, HookPhase::Before),
        1,
        "the closed generation is never re-materialized; the fresh one is, once"
    );
    let worker = runner
        .runs()
        .into_iter()
        .find(|run| run.role == crate::runner::ExecutionRole::Implement)
        .expect("the fresh generation's worker was invoked");
    assert_eq!(
        worker.checkout.get("candidate.txt").map(String::as_str),
        Some("the candidate edit\n"),
        "the fresh generation hands its worker the protected source's bytes: {:?}",
        worker.checkout
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(driven.invocations_balance);
    assert_eq!(driven.entitlements_held, 0);
    {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let report =
            crate::engine::topology::report::TopologyReport::derive(RUN_ID, &fold, &events)
                .expect("derives");
        let projected = report
            .tasks
            .iter()
            .find(|task| task.key == repair.0)
            .expect("the repair is projected");
        assert_eq!(projected.origin, "merge_repair");
        let registered = rejection
            .repair
            .entry
            .lineage
            .expect("a repair descends from its root");
        assert_eq!(
            (registered.root, registered.parent, registered.index),
            (ALPHA, ALPHA, 0)
        );
        assert_eq!(
            projected.lineage,
            Some(crate::engine::topology::report::TaskLineage {
                root: registered.root.0,
                parent: registered.parent.0,
                index: registered.index,
            })
        );
        assert_eq!(projected.lineage_root, Some(ALPHA.0));
        let original = report
            .tasks
            .iter()
            .find(|task| task.key == ALPHA.0)
            .expect("the original is projected");
        assert_eq!(original.origin, "original");
        assert!(original.lineage.is_none());
    }
    let (again, _handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("another complete resume after the replacement generation merged");
    assert_eq!(
        again.retained_closed, 0,
        "the prior generation is already closed in the log"
    );
    assert!(
        !retained_worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "the closed generation stays reclaimed across a later resume"
    );
    assert_replays_twice_equal(&fixture, "retained-repair");
}
