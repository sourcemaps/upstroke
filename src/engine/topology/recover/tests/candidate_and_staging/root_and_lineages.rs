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
