#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn seed_candidate_commit(fixture: &Fixture, generation: u32) -> String {
    use crate::workspace_manager::fixture::{git, write_file};

    let repo = &fixture.repo_root;
    write_file(&repo.join("candidate.txt"), b"the worker's edit\n");
    git(repo, &["add", "--", "candidate.txt"]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(
        repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            fixture.base_sha.as_str(),
            "-m",
            "upstroke: alpha attempt 1",
        ],
    );
    git(repo, &["rm", "-q", "-f", "--", "candidate.txt"]);
    let pin = crate::engine::topology::candidate::candidate_pin_ref(
        RUN_ID,
        TaskKey(0),
        GenerationId(generation),
    );
    git(repo, &["update-ref", pin.as_str(), &commit]);
    commit
}

pub(super) struct PlantedTransaction {
    pub(super) candidate: crate::topology::events::CandidateRef,
    pub(super) commit: CommitSha,
    pub(super) tree: CommitSha,
}

pub(super) fn append_events(fixture: &Fixture, bodies: &[TopologyEventBody]) {
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &fixture.log(), &mut warnings)
        .expect("reopen the fixture log");
    for body in bodies {
        let site = crate::events::log::site_for(body);
        let (line, _) =
            TopologyLine::round_trip(&event(body.clone())).expect("a valid later event");
        log.append_topology(site, &line).expect("a later append");
    }
}

pub(super) fn alpha_commit(fixture: &Fixture) -> (CommitSha, CommitSha) {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    write_file(&repo.join("candidate.txt"), b"the candidate edit\n");
    git(repo, &["add", "--", "candidate.txt"]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(
        repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            fixture.base_sha.as_str(),
            "-m",
            "upstroke: alpha attempt 1",
        ],
    );
    git(repo, &["rm", "-q", "-f", "--", "candidate.txt"]);
    (CommitSha(commit), CommitSha(tree))
}

pub(super) fn obliged_reviews_for(
    fixture: &Fixture,
    key: TaskKey,
) -> Vec<crate::events::ReviewRecord> {
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays");
    fold.registry()
        .expect("a registry")
        .get(key)
        .expect("the task is registered")
        .reviews
        .obliged_lenses()
        .into_iter()
        .map(|lens| crate::events::ReviewRecord {
            pass: lens.name().to_owned(),
            agent: AGENT.to_owned(),
            model: "claude-opus-5".to_owned(),
            adapter: None,
            preflight_cli_version: None,
            effort: None,
            pool: None,
            cost_usd: Some(0.1),
            outcome: crate::events::ReviewPassOutcome::Passed,
        })
        .collect()
}

pub(super) fn alpha_candidate_prepared(
    fixture: &Fixture,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
) -> TopologyEventBody {
    candidate_prepared_for(fixture, ALPHA, commit, tree, names, "candidate.txt")
}

pub(super) fn candidate_prepared_for(
    fixture: &Fixture,
    key: TaskKey,
    commit: &CommitSha,
    tree: &CommitSha,
    names: &crate::engine::topology::candidate::CandidateNames,
    path: &str,
) -> TopologyEventBody {
    let paths = PathSet::Prefixes {
        paths: vec![GitPath(path.to_owned())],
    };
    let mut attempt = attempt_record(1);
    attempt.reviews = obliged_reviews_for(fixture, key);
    TopologyEventBody::CandidatePrepared {
        data: Box::new(crate::topology::events::CandidatePrepared {
            key,
            generation: GEN,
            attempt: Box::new(attempt),
            base_sha: fixture.base_sha.clone(),
            parent_sha: fixture.base_sha.clone(),
            tree_sha: tree.clone(),
            commit_sha: commit.clone(),
            message: format!("upstroke: task {} attempt 1", key.0),
            prepared_ref: names.prepared_ref.clone(),
            candidate_ref: names.candidate_ref.clone(),
            actual_paths: paths.clone(),
            lease_effect: crate::topology::events::CandidateLeaseEffect::ReplacesPredicted {
                paths,
            },
        }),
    }
}

pub(super) fn plant_queued_candidate(fixture: &Fixture) -> PlantedTransaction {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    plant_queued_candidate_events(fixture)
}

pub(super) fn plant_queued_candidate_events(fixture: &Fixture) -> PlantedTransaction {
    use crate::workspace_manager::fixture::git;
    let (commit, tree) = alpha_commit(fixture);
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, ALPHA, GEN);
    git(
        &fixture.repo_root,
        &["update-ref", names.prepared_ref.as_str(), commit.as_str()],
    );
    git(
        &fixture.repo_root,
        &["update-ref", names.candidate_ref.as_str(), commit.as_str()],
    );
    let candidate = crate::topology::events::CandidateRef {
        key: ALPHA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started_in(fixture, 1),
            alpha_candidate_prepared(fixture, &commit, &tree, &names),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
        ],
    );
    PlantedTransaction {
        candidate,
        commit,
        tree,
    }
}

pub(super) fn fast_prepared(fixture: &Fixture, planted: &PlantedTransaction) -> TopologyEventBody {
    TopologyEventBody::MergePrepared {
        data: Box::new(crate::topology::events::MergePrepared {
            sequence: crate::topology::events::SequenceId(0),
            disposition: crate::topology::events::PreparedDisposition::Fast,
            expected_head: fixture.base_sha.clone(),
            proposed_sha: planted.commit.clone(),
            key: ALPHA,
            generation: GEN,
            candidate_sha: planted.commit.clone(),
            candidate_ref: planted.candidate.candidate_ref.clone(),
            prepared_ref: None,
            verification_source: crate::topology::events::VerificationSource::CandidatePrepared {
                key: ALPHA,
                generation: GEN,
            },
            verification: None,
            satisfies: vec![ALPHA],
        }),
    }
}

pub(super) fn plant_prepared_fast(fixture: &Fixture) -> PlantedTransaction {
    let planted = plant_queued_candidate(fixture);
    append_events(fixture, &[fast_prepared(fixture, &planted)]);
    planted
}

pub(super) fn ref_target(fixture: &Fixture, refname: &str) -> Option<String> {
    fixture
        .manager()
        .direct_ref_target(refname)
        .expect("read a ref")
}

pub(super) fn merged_sequences(fixture: &Fixture) -> Vec<u32> {
    TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::TaskMerged { data } => Some(data.sequence.0),
            _ => None,
        })
        .collect()
}

pub(super) fn assert_the_creation_prefix_is_complete(fixture: &Fixture, tag: &str) {
    assert!(
        !fixture.public().join(rundir::MARKER).exists()
            && !fixture.public().join(rundir::MARKER_STAGED).exists(),
        "{tag}: the creator's marker is gone"
    );
    assert!(
        fixture.manager().execution_root().is_dir(),
        "{tag}: the execution root stands"
    );
    assert!(
        ref_target(fixture, fixture.started.integration_ref.as_str()).is_some(),
        "{tag}: and the integration ref exists"
    );
    let pins: Vec<String> = upstroke_refs_on_disk(fixture)
        .into_iter()
        .filter(|line| line.contains("/candidate-prepared/"))
        .collect();
    assert!(
        pins.is_empty(),
        "{tag}: and no candidate-prepared pin stands under the run: `reclaim_after_creation` \
         deletes a candidate's pin before its promotion returns: {pins:?}"
    );
}

pub(super) fn prune_the_planted_candidate_pins(fixture: &Fixture, keys: &[TaskKey], tag: &str) {
    use crate::workspace_manager::fixture::git;
    for key in keys {
        let pin =
            crate::engine::topology::candidate::CandidateNames::of(RUN_ID, *key, GEN).prepared_ref;
        let pinned = ref_target(fixture, pin.as_str()).unwrap_or_else(|| {
            panic!(
                "{tag}: the plant left task {}'s candidate-prepared pin standing",
                key.index()
            )
        });
        git(
            &fixture.repo_root,
            &["update-ref", "-d", pin.as_str(), pinned.as_str()],
        );
    }
}

pub(super) fn assert_no_repair_of_the_creation_prefix(
    harness: &Arc<Mutex<HookHarness>>,
    tag: &str,
) {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    for site in [
        EffectSiteId::RunDir(RunDirSite::RemoveMarker),
        EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
        EffectSiteId::Ref(RefSite::CreateIntegration),
        EffectSiteId::Ref(RefSite::DeleteCandidatePin),
    ] {
        assert_eq!(
            seen.count(site, HookPhase::Before),
            0,
            "{tag}: the resume enters no `{site}`: the prefix carries no creation marker, its \
             execution root and its integration ref stand, and no candidate-prepared pin \
             outlives its promotion"
        );
    }
}

pub(super) fn commit_on(
    fixture: &Fixture,
    parent: &str,
    file: &str,
    content: &str,
    message: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::{git, write_file};
    let repo = &fixture.repo_root;
    write_file(&repo.join(file), content.as_bytes());
    git(repo, &["add", "--", file]);
    let tree = git(repo, &["write-tree"]);
    let commit = git(repo, &["commit-tree", &tree, "-p", parent, "-m", message]);
    git(repo, &["rm", "-q", "-f", "--", file]);
    CommitSha(commit)
}

pub(super) fn plant_published_beta(fixture: &Fixture) -> CommitSha {
    plant_published_beta_editing(fixture, "other.txt", "another task\n")
}

pub(super) fn plant_published_beta_editing(
    fixture: &Fixture,
    file: &str,
    content: &str,
) -> CommitSha {
    use crate::workspace_manager::fixture::git;
    let commit = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        file,
        content,
        "upstroke: task 1 attempt 1",
    );
    let tree = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    ));
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    for refname in [&names.prepared_ref, &names.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), commit.as_str()],
        );
    }
    let candidate = crate::topology::events::CandidateRef {
        key: BETA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&fixture.base_sha)),
            for_task(BETA, "beta", attempt_started_in(fixture, 1)),
            candidate_prepared_for(fixture, BETA, &commit, &tree, &names, file),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
            TopologyEventBody::MergePrepared {
                data: Box::new(crate::topology::events::MergePrepared {
                    sequence: crate::topology::events::SequenceId(0),
                    disposition: crate::topology::events::PreparedDisposition::Fast,
                    expected_head: fixture.base_sha.clone(),
                    proposed_sha: commit.clone(),
                    key: BETA,
                    generation: GEN,
                    candidate_sha: commit.clone(),
                    candidate_ref: names.candidate_ref.clone(),
                    prepared_ref: None,
                    verification_source:
                        crate::topology::events::VerificationSource::CandidatePrepared {
                            key: BETA,
                            generation: GEN,
                        },
                    verification: None,
                    satisfies: vec![BETA],
                }),
            },
            TopologyEventBody::TaskMerged {
                data: crate::topology::events::TaskMerged {
                    sequence: crate::topology::events::SequenceId(0),
                    merged_sha: commit.clone(),
                    satisfies: vec![BETA],
                    lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                        key: BETA,
                        generation: GEN,
                    },
                },
            },
        ],
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            commit.as_str(),
        ],
    );
    commit
}

/// Beta's candidate queued at the base, unmerged, so that a second lineage
/// can be rooted at beta.
pub(super) fn plant_queued_beta(fixture: &Fixture) -> crate::topology::events::CandidateRef {
    use crate::workspace_manager::fixture::git;
    let commit = commit_on(
        fixture,
        fixture.base_sha.as_str(),
        "other.txt",
        "another task\n",
        "upstroke: task 1 attempt 1",
    );
    let tree = CommitSha(git(
        &fixture.repo_root,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    ));
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, BETA, GEN);
    for refname in [&names.prepared_ref, &names.candidate_ref] {
        git(
            &fixture.repo_root,
            &["update-ref", refname.as_str(), commit.as_str()],
        );
    }
    let candidate = crate::topology::events::CandidateRef {
        key: BETA,
        generation: GEN,
        commit_sha: commit.clone(),
        candidate_ref: names.candidate_ref.clone(),
    };
    append_events(
        fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&fixture.base_sha)),
            for_task(BETA, "beta", attempt_started_in(fixture, 1)),
            candidate_prepared_for(fixture, BETA, &commit, &tree, &names, "other.txt"),
            TopologyEventBody::TaskCandidateCreated {
                data: crate::topology::events::TaskCandidateCreated {
                    candidate: candidate.clone(),
                },
            },
        ],
    );
    candidate
}

pub(super) fn plant_over_limit_repair(
    fixture: &Fixture,
) -> (crate::topology::events::MergeRejected, TaskKey) {
    let (rejection, key) = plant_rejected_repair(fixture);
    assert!(
        matches!(
            rejection.repair.admission,
            crate::topology::events::SpawnAdmission::HumanRequired { limit: 0, .. }
        ),
        "with no automatic repairs the first repair asks a person"
    );
    (rejection, key)
}

/// A stale verification of alpha's candidate at beta's published head,
/// rejected by review: the rejection registers alpha's first repair, admitted
/// as the fixture's `max_merge_repairs` decides (`Runnable` at the default of
/// one, `HumanRequired` under `no_automatic_repairs`).
pub(super) fn plant_rejected_repair(
    fixture: &Fixture,
) -> (crate::topology::events::MergeRejected, TaskKey) {
    let (candidate, head, _pin) = plant_stale_verification(fixture);
    let rejection = {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
        crate::engine::topology::repair::merge_rejected(
            &fold,
            &FixedIds,
            &candidate,
            head,
            crate::topology::events::SequenceId(1),
            crate::topology::events::RejectionDisposition::CodeRejected {
                verification: crate::engine::topology::repair::code_rejection_record(
                    true,
                    Vec::new(),
                    "the reviewer rejected the proposal".to_owned(),
                ),
            },
            PathSet::Prefixes {
                paths: vec![GitPath("candidate.txt".to_owned())],
            },
        )
        .expect("the rejection registers a repair")
    };
    let key = rejection.repair.key;
    append_events(
        fixture,
        &[TopologyEventBody::MergeRejected {
            data: Box::new(rejection.clone()),
        }],
    );
    (rejection, key)
}

/// The repair's worktree as the killed creator left it: registered at the
/// slot the manager derives, at the recorded base, with nothing done in it.
pub(super) fn plant_repair_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    plant_task_worktree(fixture, key, base)
}

/// Any task's generation-0 worktree as a dead incarnation left it: intent
/// written, worktree added at `base`, nothing done in it.
pub(super) fn plant_task_worktree(fixture: &Fixture, key: TaskKey, base: &str) -> PathBuf {
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(key, GEN);
    manager
        .write_intent(&mut crate::workspace_manager::NoHooks, &slot)
        .expect("the repair's intent");
    manager
        .add_worktree(&mut crate::workspace_manager::NoHooks, &slot, base)
        .expect("the repair's worktree")
}

pub(super) fn repair_dispatches(log: &[TopologyEvent], key: TaskKey) -> Vec<&TaskDispatched> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

pub(super) fn attempt_starts_of(log: &[TopologyEvent], key: TaskKey) -> Vec<&AttemptStarted4> {
    log.iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}
