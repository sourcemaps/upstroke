use super::*;

#[test]
fn a_resume_completes_a_prepared_fast_transaction_through_the_barrier_and_cas() {
    let fixture = Fixture::healthy("finish-fast");
    let planted = plant_prepared_fast(&fixture);

    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the fixture is the pre-CAS state: the ref is still at the base"
    );
    assert!(
        merged_sequences(&fixture).is_empty(),
        "and no task_merged was durable before the crash"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    outcome.expect("the resume completes the authorized publication rather than refusing");

    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the compare-and-swap moved the integration ref to the proposal"
    );
    assert_eq!(
        merged_sequences(&fixture),
        vec![0],
        "recovery appended exactly one task_merged, for the open transaction's sequence"
    );

    let fold = {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        TopologyFold::replay(fixture.inputs(), &events).expect("replays")
    };
    assert!(
        fold.transaction().is_none(),
        "the transaction resolved: a completed publication leaves none open"
    );
    assert_eq!(
        fold.task_state(planted.candidate.key),
        Some(TaskState::Merged),
        "the candidate's task is merged"
    );
    let _ = planted.tree;
}

#[test]
fn a_resume_after_a_completed_publication_accepts_its_own_head() {
    let fixture = Fixture::healthy("published-head");
    let planted = plant_prepared_fast(&fixture);

    let first = resume_with_real_refs(&fixture, &harness())
        .expect("the first resume completes the authorized publication");
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str())
    );
    drop(first);

    let (_, handle) = resume_with_real_refs(&fixture, &harness())
        .expect("a second resume accepts the head its own publication put there");
    assert_eq!(
        merged_sequences(&fixture),
        vec![0],
        "the publication was recorded once and nothing was published again"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the ref stays where the publication put it"
    );
    assert!(handle.fold.transaction().is_none());
    assert_eq!(handle.fold.task_state(ALPHA), Some(TaskState::Merged));
}

#[test]
fn a_resume_after_a_publication_refuses_a_ref_that_disagrees_with_the_log() {
    let fixture = Fixture::healthy("published-disagrees");
    let planted = plant_prepared_fast(&fixture);
    drop(
        resume_with_real_refs(&fixture, &harness())
            .expect("the first resume completes the authorized publication"),
    );

    let elsewhere = commit_on(
        &fixture,
        planted.commit.as_str(),
        "elsewhere.txt",
        "someone else\n",
        "upstroke: elsewhere",
    );
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            elsewhere.as_str(),
        ],
    );
    let moved = harness();
    let text = message(
        &resume_with_real_refs(&fixture, &moved)
            .expect_err("a ref that disagrees with the recorded publication refuses"),
    );
    assert!(
        text.contains(elsewhere.as_str()) && text.contains(planted.commit.as_str()),
        "the refusal names what it found and what the log published: {text}"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(elsewhere.as_str()),
        "the foreign ref is left exactly as it was"
    );
    assert_eq!(
        cas_integration_entries(&moved) + create_ref_entries(&moved),
        0,
        "nothing swapped or created a ref"
    );

    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["update-ref", "-d", fixture.started.integration_ref.as_str()],
    );
    let absent = harness();
    let text = message(
        &resume_with_real_refs(&fixture, &absent)
            .expect_err("an absent ref after a publication refuses rather than being recreated"),
    );
    assert!(
        text.contains(planted.commit.as_str()),
        "the refusal names the head the log published: {text}"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()),
        None,
        "the P7/P8 repair is for a run killed at run start, not for a published run"
    );
    assert_eq!(create_ref_entries(&absent), 0);
    assert_eq!(merged_sequences(&fixture), vec![0]);
}

#[test]
fn a_resume_of_a_prepared_transaction_whose_ref_moved_elsewhere_refuses_a_third_sha() {
    let fixture = Fixture::healthy("finish-third-sha");
    let planted = plant_prepared_fast(&fixture);
    let elsewhere = commit_on(
        &fixture,
        fixture.base_sha.as_str(),
        "elsewhere.txt",
        "someone else\n",
        "upstroke: elsewhere",
    );
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            elsewhere.as_str(),
        ],
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let text = message(&outcome.expect_err("a third sha under the integration ref refuses"));
    assert!(
        text.contains(elsewhere.as_str()) && text.contains(planted.commit.as_str()),
        "the refusal names what it found and what it would have published: {text}"
    );
    assert!(
        merged_sequences(&fixture).is_empty(),
        "a refusal before the compare-and-swap appends no task_merged"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(elsewhere.as_str()),
        "the third writer's ref is left exactly as it was"
    );
    let _ = planted.tree;
}

#[test]
fn a_resume_completes_a_prepared_transaction_whose_cas_already_ran_by_recording_the_merge() {
    let fixture = Fixture::healthy("finish-cas-done");
    let planted = plant_prepared_fast(&fixture);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            planted.commit.as_str(),
        ],
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let mark_before = create_ref_entries(&harness);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    outcome.expect("the resume records the merge rather than refusing a no-op swap");
    let _ = mark_before;

    assert_eq!(
        merged_sequences(&fixture),
        vec![0],
        "recovery appended the task_merged the crash withheld"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the ref stayed at the proposal it already named"
    );
    assert!(
        cas_integration_entries(&harness) == 0,
        "a ref already at the proposal is recorded, never swapped a second time"
    );
}

#[test]
fn a_resume_settles_an_interrupted_stale_verification_and_reclaims_its_residue() {
    let fixture = Fixture::two_tasks("finish-interrupt");
    let (_candidate, head, pin) = plant_stale_verification(&fixture);

    assert!(
        ref_target(&fixture, pin.as_str()).is_some(),
        "the fixture pinned the proposal under prepared/1"
    );
    assert!(
        fixture.manager().intents().expect("intents").contains(
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                1
            ))
        ),
        "the fixture left a staging intent"
    );

    resume_with_real_refs(&fixture, &harness())
        .expect("the resume settles the interrupted verification rather than refusing");

    assert_eq!(
        interrupted_sequences(&fixture),
        vec![1],
        "recovery appended exactly one merge_verification_interrupted, for the open transaction"
    );
    assert_eq!(
        merged_sequences(&fixture),
        vec![0],
        "an interrupted verification is not a publication: only BETA's sequence 0 merged"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(head.as_str()),
        "the integration ref did not move: an interrupt authorizes no compare-and-swap"
    );
    assert_eq!(
        ref_target(&fixture, pin.as_str()),
        None,
        "the proposal pin was pruned"
    );
    let staging =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));
    assert!(
        !fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&staging),
        "the staging intent was reclaimed"
    );
    assert!(
        !fixture.manager().slot_path(&staging).exists(),
        "the staging worktree itself was removed, not only its intent"
    );

    let fold = {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        TopologyFold::replay(fixture.inputs(), &events).expect("replays")
    };
    assert!(
        fold.transaction().is_none(),
        "the interrupt released the transaction so the candidate can re-verify under a new sequence"
    );

    let driven = drive(&fixture, &DriveSeams::default(), 1);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Integrated {
                key: ALPHA,
                sequence: crate::topology::events::SequenceId(2),
                ..
            }))
        ),
        "the candidate re-verified and published under the next sequence: {:?}",
        driven.progress
    );
    assert_eq!(merged_sequences(&fixture), vec![0, 2]);
    assert!(
        driven.invocations_balance && driven.entitlements_held == 0,
        "the re-verification's invocations settled and its holdings were released"
    );
}

#[test]
fn a_resume_reclaims_an_interrupted_verifications_snapshots_after_settling_it() {
    let fixture = Fixture::two_tasks("interrupted-snapshot");
    let (_candidate, _head, pin) = plant_stale_verification(&fixture);
    let proposed = ref_target(&fixture, pin.as_str()).expect("the recorded proposal");
    let snapshot = plant_snapshot(&fixture, 1, &proposed);
    let slot = crate::workspace_manager::Slot::Snapshot {
        name: crate::workspace_manager::SnapshotName::integration(1),
    };
    assert!(
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
            && snapshot.exists(),
        "the fixture left the snapshot and its intent"
    );

    let harness = harness();
    resume_with_real_refs(&fixture, &harness)
        .expect("the resume settles the interrupted verification");
    assert_eq!(interrupted_sequences(&fixture), vec![1]);
    assert!(
        !fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
            && !snapshot.exists(),
        "the interrupted verification's snapshot and its intent were reclaimed"
    );

    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    let position = |site: EffectSiteId, phase: HookPhase| {
        seen.coverage()
            .iter()
            .position(|observation| observation.site == site && observation.phase == phase)
            .unwrap_or_else(|| panic!("`{site}` `{phase}` was never observed"))
    };
    let terminal = position(EffectSiteId::Event(EventSite::Append), HookPhase::After);
    let removed = position(
        EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove),
        HookPhase::Before,
    );
    assert!(
        terminal < removed,
        "the snapshot was removed (at {removed}) before the interrupted terminal (at {terminal})"
    );
}

#[test]
fn a_resume_reclaims_the_orphan_pin_at_the_next_sequence_and_orphan_staging() {
    let fixture = Fixture::healthy("finish-orphan");
    let orphan_commit = commit_on(
        &fixture,
        fixture.base_sha.as_str(),
        "orphan.txt",
        "orphan\n",
        "upstroke: orphan",
    );
    let orphan_pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(0),
    );
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["update-ref", orphan_pin.as_str(), orphan_commit.as_str()],
    );
    let staging = plant_staging_worktree(&fixture, 0, orphan_commit.as_str());
    plant_staging_intent(&fixture, 7);
    let snapshot = plant_snapshot(&fixture, 0, orphan_commit.as_str());
    assert!(
        ref_target(&fixture, orphan_pin.as_str()).is_some()
            && staging.exists()
            && snapshot.exists(),
        "the fixture left the orphan pin, the staging worktree and the snapshot"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_, handle) =
        outcome.expect("the resume reclaims the residue rather than refusing on an unexpected ref");

    assert_eq!(
        ref_target(&fixture, orphan_pin.as_str()),
        None,
        "the orphan pin at the next sequence was deleted so the sequence can take the name"
    );
    assert!(
        fixture.manager().intents().expect("intents").is_empty()
            && !staging.exists()
            && !snapshot.exists(),
        "the staging and snapshot residue was reclaimed with force"
    );
    assert!(
        crate::workspace_manager::fixture::git_out(
            &fixture.repo_root,
            &["cat-file", "-e", orphan_commit.as_str()]
        )
        .status
        .success(),
        "the proposal object is Git's once unreferenced, never deleted by recovery"
    );
    assert!(
        merged_sequences(&fixture).is_empty() && interrupted_sequences(&fixture).is_empty(),
        "no transaction was open, so no terminal was appended"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

#[test]
fn a_resume_refuses_a_prepared_pin_outside_the_sequences_the_log_pinned() {
    let fixture = Fixture::healthy("orphan-outside");
    let pin = crate::engine::topology::integrate::prepared_pin_ref(
        RUN_ID,
        crate::topology::events::SequenceId(3),
    );
    let (object, _) = alpha_commit(&fixture);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), object.as_str()],
    );
    let before = fixture.log_bytes();

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let text = message(&outcome.expect_err("prepared/3 is not the next sequence, 0"));
    assert!(
        text.contains(pin.as_str()),
        "the refusal names the unexpected ref: {text}"
    );
    assert_eq!(
        ref_target(&fixture, pin.as_str()).as_deref(),
        Some(object.as_str()),
        "a ref recovery refuses is never deleted"
    );
    assert_eq!(fixture.log_bytes(), before, "refused before any append");
}

#[test]
fn a_resume_refuses_a_substituted_verification_pin_before_settling_it() {
    let fixture = Fixture::two_tasks("substituted-pin");
    let (_candidate, _head, pin) = plant_stale_verification(&fixture);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["update-ref", pin.as_str(), fixture.base_sha.as_str()],
    );
    let before = fixture.log_bytes();

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let text = message(&outcome.expect_err("a pin that differs from its record refuses"));
    assert!(
        text.contains(fixture.base_sha.as_str()) && text.contains(pin.as_str()),
        "the refusal names the pin and what it found: {text}"
    );
    assert_eq!(
        ref_target(&fixture, pin.as_str()).as_deref(),
        Some(fixture.base_sha.as_str()),
        "the substituted pin is neither adopted nor deleted"
    );
    assert!(
        interrupted_sequences(&fixture).is_empty() && fixture.log_bytes() == before,
        "refused before the interrupted terminal, before any append"
    );
    assert!(
        fixture.manager().intents().expect("intents").contains(
            &crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(
                1
            ))
        ),
        "the open transaction's staging is resumably open and untouched"
    );
}

fn stale_clean_prepared(
    candidate: &crate::topology::events::CandidateRef,
    head: &CommitSha,
    proposal: &CommitSha,
    pin: &GitRef,
) -> TopologyEventBody {
    TopologyEventBody::MergePrepared {
        data: Box::new(crate::topology::events::MergePrepared {
            sequence: crate::topology::events::SequenceId(1),
            disposition: crate::topology::events::PreparedDisposition::StaleClean,
            expected_head: head.clone(),
            proposed_sha: proposal.clone(),
            key: candidate.key,
            generation: candidate.generation,
            candidate_sha: candidate.commit_sha.clone(),
            candidate_ref: candidate.candidate_ref.clone(),
            prepared_ref: Some(pin.clone()),
            verification_source: crate::topology::events::VerificationSource::Verification {
                sequence: crate::topology::events::SequenceId(1),
            },
            verification: Some(passed_verification()),
            satisfies: vec![ALPHA],
        }),
    }
}

fn passed_verification() -> crate::topology::events::VerificationRecord {
    crate::topology::events::VerificationRecord {
        verdict: crate::topology::events::VerificationVerdict::Passed,
        gates_passed: true,
        reviews: Vec::new(),
        detail: "the integration verification passed".to_owned(),
    }
}

#[test]
fn a_resume_keeps_a_prepared_transactions_pin_when_publication_refuses() {
    let fixture = Fixture::two_tasks("prepared-pin-kept");
    let (candidate, head, pin) = plant_stale_verification(&fixture);
    let proposal = CommitSha(ref_target(&fixture, pin.as_str()).expect("the pinned proposal"));
    append_events(
        &fixture,
        &[stale_clean_prepared(&candidate, &head, &proposal, &pin)],
    );
    let staging =
        crate::engine::topology::integrate::staging_slot(crate::topology::events::SequenceId(1));

    {
        let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
        let fold = TopologyFold::replay(fixture.inputs(), &events).expect("replays");
        let recovered = crate::engine::topology::integrate::Authorized::from_fold(&fold)
            .expect("read")
            .expect("merge_prepared authorized a publication");
        assert_eq!(
            recovered,
            crate::engine::topology::integrate::Authorized {
                sequence: crate::topology::events::SequenceId(1),
                key: ALPHA,
                expected_head: head.clone(),
                proposed_sha: proposal.clone(),
                satisfies: vec![ALPHA],
                lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                    key: ALPHA,
                    generation: GEN,
                },
                integration_ref: fixture.started.integration_ref.clone(),
                pin: Some(pin.clone()),
                staging: Some(staging.clone()),
            }
        );
    }

    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let text = message(&outcome.expect_err("a third SHA under the integration ref refuses"));
    assert!(text.contains("third SHA"), "{text}");
    assert_eq!(
        ref_target(&fixture, pin.as_str()).as_deref(),
        Some(proposal.as_str()),
        "the still-authorized proposal kept its pin"
    );
    assert!(
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&staging)
            && fixture.manager().slot_path(&staging).exists(),
        "the still-open transaction kept its staging worktree"
    );
    assert_eq!(merged_sequences(&fixture), vec![0]);
}

#[test]
fn a_resume_prunes_a_resolved_sequences_pin_at_its_recorded_proposal_and_refuses_it_elsewhere() {
    for substituted in [false, true] {
        let fixture = Fixture::two_tasks(if substituted {
            "resolved-pin-substituted"
        } else {
            "resolved-pin-pruned"
        });
        let (candidate, head, pin) = plant_stale_verification(&fixture);
        let proposal = CommitSha(ref_target(&fixture, pin.as_str()).expect("the pinned proposal"));
        append_events(
            &fixture,
            &[
                stale_clean_prepared(&candidate, &head, &proposal, &pin),
                TopologyEventBody::TaskMerged {
                    data: crate::topology::events::TaskMerged {
                        sequence: crate::topology::events::SequenceId(1),
                        merged_sha: proposal.clone(),
                        satisfies: vec![ALPHA],
                        lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                            key: ALPHA,
                            generation: GEN,
                        },
                    },
                },
            ],
        );
        crate::workspace_manager::fixture::git(
            &fixture.repo_root,
            &[
                "update-ref",
                fixture.started.integration_ref.as_str(),
                proposal.as_str(),
            ],
        );
        if substituted {
            crate::workspace_manager::fixture::git(
                &fixture.repo_root,
                &["update-ref", pin.as_str(), fixture.base_sha.as_str()],
            );
        }

        let outcome = resume_with_real_refs(&fixture, &harness());
        if substituted {
            let text = message(&outcome.expect_err("a resolved pin at another SHA refuses"));
            assert!(
                text.contains(pin.as_str()) && text.contains(fixture.base_sha.as_str()),
                "{text}"
            );
            assert_eq!(
                ref_target(&fixture, pin.as_str()).as_deref(),
                Some(fixture.base_sha.as_str()),
                "the substitution stays visible rather than being deleted"
            );
        } else {
            outcome.expect("a resolved sequence's pin at its recorded proposal is pruned");
            assert_eq!(
                ref_target(&fixture, pin.as_str()),
                None,
                "the pin of a published sequence was pruned"
            );
        }
        assert_eq!(merged_sequences(&fixture), vec![0, 1]);
    }
}

#[test]
fn a_resume_completes_an_already_present_publication_at_the_candidate_commit_and_reclaims_its_staging()
 {
    let fixture = Fixture::healthy("already-present-at-candidate");
    let planted = plant_queued_candidate(&fixture);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            planted.commit.as_str(),
        ],
    );
    let staging = plant_staging_worktree(&fixture, 0, planted.commit.as_str());
    append_events(
        &fixture,
        &[
            TopologyEventBody::MergeVerificationStarted {
                data: crate::topology::events::MergeVerificationStarted {
                    sequence: crate::topology::events::SequenceId(0),
                    candidate: planted.candidate.clone(),
                    basis: crate::topology::events::VerificationBasis::AlreadyPresent,
                    expected_head: planted.commit.clone(),
                    proposed_sha: planted.commit.clone(),
                },
            },
            TopologyEventBody::MergePrepared {
                data: Box::new(crate::topology::events::MergePrepared {
                    sequence: crate::topology::events::SequenceId(0),
                    disposition: crate::topology::events::PreparedDisposition::AlreadyPresent,
                    expected_head: planted.commit.clone(),
                    proposed_sha: planted.commit.clone(),
                    key: ALPHA,
                    generation: GEN,
                    candidate_sha: planted.commit.clone(),
                    candidate_ref: planted.candidate.candidate_ref.clone(),
                    prepared_ref: None,
                    verification_source:
                        crate::topology::events::VerificationSource::Verification {
                            sequence: crate::topology::events::SequenceId(0),
                        },
                    verification: Some(passed_verification()),
                    satisfies: vec![ALPHA],
                }),
            },
        ],
    );

    let harness = harness();
    resume_with_real_refs(&fixture, &harness).expect("record the already-present publication");
    assert_eq!(merged_sequences(&fixture), vec![0]);
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(planted.commit.as_str()),
        "the ref did not move"
    );
    assert_eq!(
        cas_integration_entries(&harness),
        1,
        "the validation-only swap ran once, expected-old at the head"
    );
    assert!(
        !fixture
            .manager()
            .intents()
            .expect("intents")
            .iter()
            .any(|slot| matches!(slot, crate::workspace_manager::Slot::Staging { .. }))
            && !staging.exists(),
        "recovery read the disposition rather than inferring fast, and reclaimed the staging"
    );
}

#[test]
fn an_integration_review_is_selected_against_the_candidates_recorded_implementer() {
    let fixture = Fixture::build(
        "recorded-implementer",
        Damage {
            two_tasks: true,
            two_tier: true,
            alternative_reviewer: true,
            ..Damage::default()
        },
    );
    plant_stale_verification(&fixture);
    let driven = drive(&fixture, &DriveSeams::default(), 1);
    driven
        .progress
        .first()
        .expect("one step")
        .as_ref()
        .expect("the re-verification publishes");
    assert_eq!(
        driven.implementers,
        vec![PassBinding::new(AGENT, "claude-opus-5")],
        "the verification plan was requested against the binding the candidate ran under"
    );
    assert_eq!(
        driven.reviewer_models,
        vec!["claude-fable-5".to_owned()],
        "the alternative reviewed the candidate; its own model did not"
    );
    let recorded: Vec<String> = driven
        .log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } => data.verification.clone(),
            _ => None,
        })
        .flat_map(|verification| verification.reviews)
        .map(|review| review.model)
        .collect();
    assert_eq!(
        recorded,
        vec!["claude-fable-5".to_owned()],
        "and the durable merge_prepared records that reviewer"
    );
}

#[test]
fn a_runner_that_loses_track_of_a_running_gate_refuses_resumably_and_reclaims_nothing() {
    let fixture = Fixture::two_tasks("lost-gate");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in RUNTIME_LOST_MID_GATE {
        fake.set_unreachable(op);
    }
    let runner = production_container_runner(&fixture, &fake);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_with(&fixture, &DriveSeams::default(), 1, &runner, &mut hooks);

    let text = message(
        driven
            .progress
            .first()
            .expect("one step")
            .as_ref()
            .expect_err("a gate whose process may still be running ends the command"),
    );
    assert!(
        text.contains("may still be running") && text.contains("gate"),
        "the refusal says what the Runner could not establish: {text}"
    );
    let names = fake.container_names();
    let survivor = names
        .first()
        .and_then(|name| fake.container(name))
        .expect("the gate's container was created and survives");
    assert_eq!(names.len(), 1, "exactly the one gate container: {names:?}");
    assert_eq!(
        survivor.state,
        crate::runner::container::runtime::Liveness::Running,
        "the runtime never confirmed the gate stopped"
    );
    assert!(
        unavailable_terminals(&driven.log).is_empty(),
        "no terminal authorized cleanup or readmission while the gate may run"
    );
    assert_eq!(
        last_event_kind(&fixture),
        "merge_verification_started",
        "the verification stays open for recovery to settle"
    );
    assert_eq!(
        snapshot_intents(&fixture).len(),
        1,
        "the gate's snapshot is retained: the container has it mounted"
    );
}

#[test]
fn a_removal_another_reclaimer_holds_is_not_proof_the_gate_is_gone() {
    use crate::runner::container::runtime::RuntimeOp;

    let fixture = Fixture::two_tasks("removal-in-progress");
    plant_stale_verification(&fixture);
    let fake = runtime_holding_the_record();
    for op in [RuntimeOp::Observe, RuntimeOp::Stop] {
        fake.set_unreachable(op);
    }
    fake.set_docker_stderr(
        RuntimeOp::Remove,
        "Error response from daemon: removal of container upstroke-gate is already in progress",
    );
    let runner = production_container_runner(&fixture, &fake);
    let mut hooks = HarnessTopologyHooks::new(harness());
    let driven = drive_with(&fixture, &DriveSeams::default(), 1, &runner, &mut hooks);

    let text = message(
        driven
            .progress
            .first()
            .expect("one step")
            .as_ref()
            .expect_err(
                "a removal another reclaimer holds establishes nothing, so the command ends",
            ),
    );
    assert!(
        text.contains("may still be running") && text.contains("already in progress"),
        "the refusal says the process may run and why the removal answer is not evidence: {text}"
    );
    let names = fake.container_names();
    let survivor = names
        .first()
        .and_then(|name| fake.container(name))
        .expect("the gate's container was created and survives the other reclaimer's flag");
    assert_eq!(names.len(), 1, "exactly the one gate container: {names:?}");
    assert_eq!(
        survivor.state,
        crate::runner::container::runtime::Liveness::Running,
        "the daemon sets its removal-in-progress flag before it kills, so the gate still runs"
    );
    assert!(
        unavailable_terminals(&driven.log).is_empty(),
        "no terminal authorized cleanup or readmission over the running gate"
    );
    assert_eq!(
        last_event_kind(&fixture),
        "merge_verification_started",
        "the verification stays open for recovery to settle"
    );
    assert_eq!(
        snapshot_intents(&fixture).len(),
        1,
        "the gate's snapshot is retained: the container has it mounted"
    );
    assert!(
        driven.transaction_open && driven.pipeline_held == 1,
        "the open transaction keeps its entitlements"
    );
}

struct ProbeDiesLeaving<'a> {
    residue: &'a dyn Fn(),
}

impl RunnerPreflight for ProbeDiesLeaving<'_> {
    fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        (self.residue)();
        Err(UpstrokeError::Refused {
            message: "the pre-flight probe did not survive its launch".to_owned(),
        })
    }
}

#[test]
fn each_container_state_a_dead_incarnations_launch_or_release_leaves_is_reclaimed_by_the_next_resume()
 {
    use crate::runner::container::intent::{ContainerIntent, ContainerName};
    use crate::runner::container::runtime::Liveness;
    use crate::topology::effects::ContainerSite;

    for (cell, intent, view, container) in [
        ("nothing", false, false, None),
        ("intent", true, false, None),
        ("intent-and-view", true, true, None),
        (
            "intent-view-and-exited-container",
            true,
            true,
            Some(Liveness::Exited),
        ),
        (
            "intent-view-and-running-container",
            true,
            true,
            Some(Liveness::Running),
        ),
    ] {
        let fixture = Fixture::healthy(&format!("container-state-{cell}"));
        let runtime = runtime_holding_the_record();
        let invocation = crate::runner::InvocationId::probe(
            crate::runner::ProbeTarget::Agent(crate::runner::AgentId::new(AGENT)),
            0,
        )
        .expect("the agent probe identity");
        let name = ContainerName::new(
            fixture.repo_key.as_str(),
            RUN_ID,
            FIRST_RESUMER,
            &invocation,
        )
        .expect("a container name for the incarnation whose probe dies");
        let record = ContainerIntent::new(
            RUN_ID.to_owned(),
            &fixture.public(),
            FIRST_RESUMER.to_owned(),
            fixture.repo_key.as_str().to_owned(),
            invocation.render(),
            crate::runner::policy::runner_policy_sha256(&fixture.started.runner),
        );
        let view_path = crate::runner::container::exec::view_dir(&fixture.private_root, &name);
        let residue = || {
            let mut container_hooks = crate::runner::container::NoHooks;
            if intent {
                crate::runner::container::write_intent(
                    &mut container_hooks,
                    ContainerSite::WriteIntent,
                    &fixture.private_root,
                    &name,
                    &record,
                )
                .expect("the container funnel writes the intent");
            }
            if view {
                crate::runner::container::mount_git_view(
                    &mut container_hooks,
                    ContainerSite::MountGitView,
                    &DisposableDirView::new(ContainerTrace::off()),
                    &crate::runner::container::GitViewRequest {
                        path: view_path.clone(),
                        workspace: fixture.repo_root.clone(),
                        head: None,
                    },
                )
                .expect("the container funnel mounts the view");
            }
            if let Some(state) = container {
                runtime.seed_container(
                    name.as_str(),
                    record.labels(&fixture.private_root),
                    IMAGE_ID,
                    IMAGE_ID,
                    state,
                );
            }
        };

        let dying = harness();
        let refused = message(
            &resume_as_certified_by(
                &fixture,
                FIRST_RESUMER,
                &runtime,
                &ProbeDiesLeaving { residue: &residue },
                &mut HarnessTopologyHooks::new(Arc::clone(&dying)),
            )
            .map(|_| ())
            .expect_err("the run's first resume ends in its pre-flight probe"),
        );
        assert!(
            refused.contains("did not survive its launch"),
            "{cell}: the command ended where the probe did: {refused}"
        );
        assert_eq!(
            dying.lock().unwrap_or_else(PoisonError::into_inner).count(
                EffectSiteId::RunDir(RunDirSite::RemoveMarker),
                HookPhase::After
            ),
            1,
            "{cell}: that resume's census removed the creator's marker before its probe"
        );
        assert!(
            !fixture.public().join(rundir::MARKER).exists()
                && !fixture.manager().execution_root().exists()
                && ref_target(&fixture, fixture.started.integration_ref.as_str()).is_none(),
            "{cell}: the marker is gone, and the probe precedes the execution root and the \
             integration ref"
        );
        assert_eq!(
            durable_kinds(&fixture),
            vec!["run_started"],
            "{cell}: and it precedes `run_resumed`"
        );
        assert!(
            !rundir::is_running(&fixture.public()),
            "{cell}: no process holds the run"
        );
        assert_eq!(
            (
                !crate::runner::container::list_intents(&fixture.private_root)
                    .expect("the namespace scans")
                    .is_empty(),
                view_path.exists(),
                runtime.container_names().len(),
            ),
            (intent, view, usize::from(container.is_some())),
            "{cell}: the planted state"
        );

        let recovery = harness();
        let (_, handle) = resume_as(
            &fixture,
            RESUMER,
            &runtime,
            &mut HarnessTopologyHooks::new(Arc::clone(&recovery)),
        )
        .unwrap_or_else(|error| panic!("{cell}: the resume converges: {error}"));
        assert!(
            runtime.container_names().is_empty(),
            "{cell}: the census removed the container: {:?}",
            runtime.container_names()
        );
        assert!(
            crate::runner::container::list_intents(&fixture.private_root)
                .expect("the namespace scans")
                .is_empty(),
            "{cell}: and the intent"
        );
        assert!(!view_path.exists(), "{cell}: and the view");
        {
            let seen = recovery.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(
                seen.count(
                    EffectSiteId::RunDir(RunDirSite::RemoveMarker),
                    HookPhase::Before
                ),
                0,
                "{cell}: the resume enters no `RunDir.RemoveMarker`: the dead resume's census \
                 had removed the marker"
            );
            for own in [
                EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
                EffectSiteId::Ref(RefSite::CreateIntegration),
            ] {
                assert_eq!(
                    seen.count(own, HookPhase::After),
                    1,
                    "{cell}: `{own}` is this resume's to perform: no resume of the run had \
                     reached it"
                );
            }
        }
        assert_log_replays_twice_equal(&fixture, Some(&handle.fold), cell);
    }
}
