use super::*;

#[test]
fn an_already_present_candidate_settles_without_an_empty_commit() {
    let mut run = Run::started("already-present");
    run.verify_gates.push(passing_gate());
    run.verify_reviewers.push(passing_reviewer());
    let first = run.queue_candidate_editing(ALPHA, "shared.txt", "the shared change\n");
    let second = run.queue_candidate_editing(BETA, "shared.txt", "the shared change\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    let head = run.head().expect("the head moved");
    let gates_before = gate_heads(&run).len();

    let objects_before = count_objects(&run);
    let mark = run.mark();
    let published =
        published(integrate_through(&mut run, &second).expect("beta is already present"));
    assert_eq!(
        run.count_after(
            mark,
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::After
        ),
        1,
        "the validation-only swap was issued exactly once"
    );
    assert_eq!(
        gate_heads(&run).get(gates_before),
        Some(&head),
        "the gate reran on the head itself"
    );
    assert_eq!(
        published.merged_sha.0, head,
        "already_present publishes the unchanged head"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(head.as_str()),
        "the ref did not move"
    );
    assert_eq!(
        count_objects(&run),
        objects_before,
        "no proposal commit was manufactured for an already-present candidate"
    );

    let prepared = merge_prepared_of_sequence(&run, SequenceId(1));
    assert_eq!(prepared.disposition, PreparedDisposition::AlreadyPresent);
    assert_eq!(prepared.expected_head.0, head);
    assert_eq!(prepared.proposed_sha.0, head);
    assert_eq!(prepared.prepared_ref, None, "already_present pins nothing");
    assert_eq!(run.task_state(BETA), TaskState::Merged);
    run.replay_twice_equal();
}

/// A stale candidate's pick stops before it starts, and a tag called `CHERRY_PICK_HEAD` stands on
/// another commit. The candidate is not already present: the pick's own error comes back, nothing
/// is recorded, and neither the head nor the task moves.
#[test]
fn a_pick_that_never_started_is_not_already_present_beside_a_tag_on_another_commit() {
    let mut run = Run::started("pick-never-started");
    run.verify_gates.push(passing_gate());
    run.verify_reviewers.push(passing_reviewer());
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    let head = run.head().expect("the head moved");
    git(&run.fixture.base, &["tag", "CHERRY_PICK_HEAD", &head]);
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    run.arm(
        site,
        HookPhase::Before,
        crate::topology::effects::Injection::Error,
    );
    let (recorded, state) = (run.emitter.durable_kinds(), run.task_state(BETA));

    let error = integrate_through(&mut run, &second).expect_err("the pick never started");
    assert!(
        error.to_string().contains(&site.to_string()),
        "the pick's own error: {error}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        recorded,
        "nothing is recorded for a pick that never started"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(head.as_str()),
        "the ref did not move"
    );
    assert_eq!(run.task_state(BETA), state, "the task did not move");
    run.replay_twice_equal();
}

/// A stale candidate's pick stops before it starts, and a light tag or a branch called
/// `CHERRY_PICK_HEAD` stands on the candidate itself. The candidate is not already present: the
/// pick's own error comes back, nothing is recorded, and neither the head nor the task moves.
#[test]
fn a_pick_that_never_started_is_not_already_present_beside_a_ref_on_the_candidate() {
    for kind in ["tag", "branch"] {
        let mut run = Run::started(&format!("pick-never-started-{kind}"));
        run.verify_gates.push(passing_gate());
        run.verify_reviewers.push(passing_reviewer());
        let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
        let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
        published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
        let head = run.head().expect("the head moved");
        git(
            &run.fixture.base,
            &[kind, "CHERRY_PICK_HEAD", second.commit_sha.as_str()],
        );
        let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
        run.arm(
            site,
            HookPhase::Before,
            crate::topology::effects::Injection::Error,
        );
        let (recorded, state) = (run.emitter.durable_kinds(), run.task_state(BETA));

        let error = integrate_through(&mut run, &second).expect_err("the pick never started");
        assert!(
            error.to_string().contains(&site.to_string()),
            "{kind}: the pick's own error: {error}"
        );
        assert_eq!(
            run.emitter.durable_kinds(),
            recorded,
            "{kind}: nothing is recorded for a pick that never started"
        );
        assert_eq!(
            run.head().as_deref(),
            Some(head.as_str()),
            "{kind}: the ref did not move"
        );
        assert_eq!(run.task_state(BETA), state, "{kind}: the task did not move");
        run.replay_twice_equal();
    }
}

#[test]
fn a_code_rejected_candidate_registers_a_repair() {
    let mut run = Run::started("code-rejected");
    run.verify_reviewers.push(passing_reviewer());
    run.verify_review = VerifyReview::NeedsChanges;
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));

    let terminal = integrate_through(&mut run, &second).expect("beta is stale then rejected");
    let Terminal::Rejected { .. } = terminal else {
        panic!("a review rejection must reject, reached {terminal:?}");
    };
    let rejected = run
        .emitter
        .durable_events()
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::MergeRejected { data } => Some(*data),
            _ => None,
        })
        .expect("a durable merge_rejected");
    let crate::topology::events::RejectionDisposition::CodeRejected { verification } =
        &rejected.disposition
    else {
        panic!("a review rejection is code-attributed");
    };
    assert_eq!(
        verification.verdict,
        crate::topology::events::VerificationVerdict::Rejected
    );
    assert!(
        verification.gates_passed,
        "the gate set passed; the reviewer rejected"
    );
    assert_eq!(run.task_state(BETA), TaskState::AwaitingRepair);
    run.replay_twice_equal();
}

#[test]
fn a_human_required_verdict_parks_the_task() {
    let mut run = Run::started("human-required");
    run.verify_reviewers.push(passing_reviewer());
    run.verify_review = VerifyReview::NeedsHuman;
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));

    let terminal = integrate_through(&mut run, &second).expect("beta parks");
    let Terminal::Unavailable { parked, .. } = terminal else {
        panic!("a human-required verdict is unavailable, reached {terminal:?}");
    };
    assert!(parked, "a human-required verdict always parks");
    let unavailable = unavailable_of(&run);
    assert!(matches!(
        unavailable.cause,
        crate::topology::events::UnavailableCause::HumanRequired { .. }
    ));
    assert!(matches!(
        unavailable.outcome,
        crate::topology::events::UnavailableOutcome::Parked { .. }
    ));
    assert_eq!(run.task_state(BETA), TaskState::AwaitingInput);
    assert_eq!(
        run.emitter.fold().open_questions().expect("started").len(),
        1
    );
    assert!(
        run.fixture
            .manager
            .intents()
            .expect("intents")
            .iter()
            .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Staging { .. })),
        "the staging worktree survived the park"
    );
    run.replay_twice_equal();
}

#[test]
fn verification_snapshots_are_removed_only_after_the_terminal() {
    for (label, review) in [
        ("prepared", VerifyReview::Passed),
        ("rejected", VerifyReview::NeedsChanges),
        ("parked", VerifyReview::NeedsHuman),
    ] {
        let mut run = Run::started(&format!("snapshots-after-{label}"));
        run.verify_gates.push(passing_gate());
        run.verify_reviewers.push(passing_reviewer());
        run.verify_review = review;
        let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
        let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
        published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
        let mark = run.mark();
        integrate_through(&mut run, &second).expect("beta reaches its terminal");

        let appends: Vec<usize> = run
            .timeline
            .positions(
                EffectSiteId::Event(crate::topology::effects::EventSite::Append),
                HookPhase::After,
            )
            .into_iter()
            .filter(|position| *position > mark)
            .collect();
        let terminal = *appends
            .get(1)
            .unwrap_or_else(|| panic!("{label}: the sequence appended fewer than two events"));
        let removals: Vec<usize> = run
            .timeline
            .positions(
                EffectSiteId::Snapshot(crate::topology::effects::SnapshotSite::Remove),
                HookPhase::Before,
            )
            .into_iter()
            .filter(|position| *position > mark)
            .collect();
        assert_eq!(
            removals.len(),
            2,
            "{label}: one gate snapshot and one reviewer snapshot were removed: {removals:?}"
        );
        assert!(
            removals.iter().all(|position| *position > terminal),
            "{label}: a snapshot was removed at {removals:?}, before the terminal at {terminal}"
        );
        assert!(
            run.fixture
                .manager
                .intents()
                .expect("intents")
                .iter()
                .all(|slot| !matches!(slot, crate::workspace_manager::Slot::Snapshot { .. })),
            "{label}: a snapshot intent survived the terminal"
        );
        run.replay_twice_equal();
    }
}

#[track_caller]
fn code_rejection(run: &Run) -> (crate::topology::events::VerificationRecord, String) {
    let rejected = rejected_of(run);
    let RejectionDisposition::CodeRejected { verification } = rejected.disposition else {
        panic!("a verification rejection is a code rejection");
    };
    (verification, rejected.repair.entry.spec.body)
}

#[test]
fn a_failing_gates_own_output_reaches_the_frozen_repair_spec() {
    let mut run = Run::started("gate-repair-evidence");
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha publishes"));
    run.verify_gates.push(passing_gate());
    run.runner.set_codes(vec![1]);

    let terminal = integrate_through(&mut run, &second).expect("a failing gate rejects beta");
    assert!(
        matches!(terminal, Terminal::Rejected { .. }),
        "{terminal:?}"
    );

    let (verification, body) = code_rejection(&run);
    assert_eq!(verification.verdict, VerificationVerdict::GatesFailed);
    let diagnostic = crate::engine::topology::scaffold::GATE_DIAGNOSTIC;
    assert!(
        verification.detail.contains(diagnostic),
        "the durable rejection kept the summary and dropped the gate's own output, which is the \
         evidence the repair has to work from: {}",
        verification.detail
    );
    assert!(
        verification.detail.contains("failed: exit 1"),
        "and the summary is still there beside it: {}",
        verification.detail
    );
    assert!(
        body.contains(diagnostic),
        "the frozen repair spec PR9 dispatches from carries the failing gate's output: {body}"
    );
    run.replay_twice_equal();
}

#[test]
fn a_rejecting_reviewers_required_change_reaches_the_frozen_repair_spec() {
    let mut run = Run::started("review-repair-evidence");
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha publishes"));
    run.verify_reviewers.push(passing_reviewer());
    run.verify_review = VerifyReview::NeedsChanges;

    let terminal = integrate_through(&mut run, &second).expect("a rejecting reviewer rejects beta");
    assert!(
        matches!(terminal, Terminal::Rejected { .. }),
        "{terminal:?}"
    );

    let (verification, body) = code_rejection(&run);
    assert_eq!(verification.verdict, VerificationVerdict::Rejected);
    assert!(
        verification.detail.contains("- restore it"),
        "the durable rejection kept the generic rejection reason and dropped the reviewer's \
         required change: {}",
        verification.detail
    );
    assert!(
        verification.detail.contains("review failed"),
        "and the summary is still there beside it: {}",
        verification.detail
    );
    assert!(
        body.contains("- restore it"),
        "the frozen repair spec PR9 dispatches from carries the reviewer's required change: {body}"
    );
    run.replay_twice_equal();
}

struct SubstitutingVerification<'a> {
    run: &'a mut Run,
    substituted: Option<(GitRef, CommitSha)>,
}

impl IntegrationJournal for SubstitutingVerification<'_> {
    fn emit(&mut self, body: TopologyEventBody) -> Result<(), UpstrokeError> {
        IntegrationJournal::emit(self.run, body)
    }

    fn fold(&self) -> &TopologyFold {
        IntegrationJournal::fold(self.run)
    }

    fn hooks(&mut self) -> &mut dyn crate::engine::topology::seams::TopologyHooks {
        IntegrationJournal::hooks(self.run)
    }

    fn converted(&mut self, key: TaskKey) -> Result<(), UpstrokeError> {
        IntegrationJournal::converted(self.run, key)
    }
}

impl Verification for SubstitutingVerification<'_> {
    fn verify(&mut self, request: &VerifyRequest<'_>) -> Result<Verified, UpstrokeError> {
        let outcome = Verification::verify(self.run, request)?;
        let run_id = self
            .run
            .emitter
            .fold()
            .started()
            .expect("the run started")
            .run_id
            .clone();
        let pin = prepared_pin_ref(&run_id, request.sequence);
        assert_ne!(
            request.proposed, request.head,
            "a stale proposal is a commit of its own, so the head is a foreign target for its pin"
        );
        git(
            &self.run.fixture.base,
            &[
                "update-ref",
                "--no-deref",
                pin.as_str(),
                request.head.as_str(),
                request.proposed.as_str(),
            ],
        );
        self.substituted = Some((pin, request.head.clone()));
        Ok(outcome)
    }

    fn ids(&self) -> &dyn crate::engine::topology::seams::IdSource {
        Verification::ids(self.run)
    }
}

#[test]
fn a_rejected_or_unavailable_terminal_refuses_to_delete_a_pin_another_writer_substituted() {
    for (label, review, terminal) in [
        ("rejected", VerifyReview::NeedsChanges, "merge_rejected"),
        (
            "parked",
            VerifyReview::NeedsHuman,
            "merge_verification_unavailable",
        ),
    ] {
        let mut run = Run::started(&format!("substituted-pin-{label}"));
        run.verify_reviewers.push(passing_reviewer());
        run.verify_review = review;
        let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
        let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
        published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
        let request = IntegrationRequest::from_log(
            run.emitter.fold(),
            &run.emitter.durable_events(),
            &second,
        )
        .expect("request");
        run.reservations
            .take(BETA, ReservationKind::Integration)
            .expect("the provisional pair");
        let manager = run.fixture.manager.clone();

        let mut verification = SubstitutingVerification {
            run: &mut run,
            substituted: None,
        };
        let outcome = integrate(&mut verification, &manager, &request);
        let (pin, foreign) = verification
            .substituted
            .expect("the pin was substituted while the verification ran");

        let error = outcome.expect_err(
            "a terminal whose pin no longer names the recorded proposal refuses the deletion",
        );
        let text = error.to_string();
        assert!(
            text.contains("refusing to prune the pin") && text.contains(foreign.as_str()),
            "{label}: the refusal names the substitution: {text}"
        );
        assert_eq!(
            manager
                .direct_ref_target(pin.as_str())
                .expect("read the pin")
                .as_deref(),
            Some(foreign.as_str()),
            "{label}: the substituted ref is neither adopted nor deleted"
        );
        assert_eq!(
            run.emitter.durable_kinds().last().copied(),
            Some(terminal),
            "{label}: the terminal was durable before the cleanup refused"
        );
        assert!(
            run.fixture
                .manager
                .intents()
                .expect("intents")
                .iter()
                .all(|slot| !matches!(
                    slot,
                    crate::workspace_manager::Slot::Staging { .. }
                        | crate::workspace_manager::Slot::Snapshot { .. }
                )),
            "{label}: the snapshots and the staging worktree were reclaimed before the pin was \
             reached"
        );
        assert!(
            run.reservations.is_empty(),
            "{label}: the provisional pair converted at the start append"
        );
        run.replay_twice_equal();
    }
}

#[test]
fn a_dispatch_takes_the_published_head_and_refuses_one_the_log_did_not_authorize() {
    let mut run = Run::started("dispatch-head");
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let started = run
        .emitter
        .fold()
        .started()
        .expect("the run started")
        .clone();
    assert_eq!(
        dispatch_head(
            &run.fixture.manager,
            &started,
            &run.emitter.durable_events(),
            BETA
        )
        .expect("before any publication the run's base is the head, and the ref is at it"),
        run.base(),
        "with nothing published the two readings are the same commit, which is why the line \
         this replaced was right for as long as nothing could publish"
    );

    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    assert_eq!(run.head().as_deref(), Some(first.commit_sha.as_str()));
    let after_publication = run.emitter.durable_events();
    assert_eq!(
        dispatch_head(&run.fixture.manager, &started, &after_publication, BETA)
            .expect("the ref is where the log says it is"),
        first.commit_sha,
        "and after one, a dispatch takes the head the publication put there"
    );

    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            run.integration_ref().as_str(),
            run.base().as_str(),
            first.commit_sha.as_str(),
        ],
    );
    let kinds_before = run.emitter.durable_kinds();
    let foreign = dispatch_head(&run.fixture.manager, &started, &after_publication, BETA)
        .expect_err("a head the log did not put there refuses");
    let text = foreign.to_string();
    assert!(
        text.contains(run.base().as_str())
            && text.contains(first.commit_sha.as_str())
            && text.contains("sequence 0"),
        "the refusal names what it found, what the log authorizes and the publication that put \
         it there: {text}"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(run.base().as_str()),
        "and the ref is neither moved nor recreated to make a dispatch possible"
    );

    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            "-d",
            run.integration_ref().as_str(),
            run.base().as_str(),
        ],
    );
    let absent = dispatch_head(&run.fixture.manager, &started, &after_publication, BETA)
        .expect_err("a ref that names nothing refuses as well");
    assert!(
        absent.to_string().contains("names nothing"),
        "a published run's ref is not recreated from its base to supply a dispatch with one: \
         {absent}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        kinds_before,
        "no refusal of this read appended anything"
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Merged);
    run.replay_twice_equal();
}

#[test]
fn a_foreign_reset_of_the_integration_ref_refuses_before_any_append_and_keeps_the_merged_task() {
    let mut run = Run::started("foreign-head-reset");
    let first = run.queue_candidate_editing(ALPHA, "a.txt", "alpha\n");
    let second = run.queue_candidate_editing(BETA, "b.txt", "beta\n");
    published(integrate_through(&mut run, &first).expect("alpha is exact-base"));
    assert_eq!(run.task_state(ALPHA), TaskState::Merged);
    assert_eq!(run.head().as_deref(), Some(first.commit_sha.as_str()));
    assert_eq!(
        git(
            &run.fixture.base,
            &["show", &format!("{}:a.txt", first.commit_sha)]
        ),
        "alpha",
        "alpha's publication carries its change"
    );

    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            run.integration_ref().as_str(),
            run.base().as_str(),
            first.commit_sha.as_str(),
        ],
    );
    let kinds_before = run.emitter.durable_kinds();
    let objects_before = count_objects(&run);
    let mark = run.mark();

    let error = integrate_through(&mut run, &second)
        .expect_err("a head the log did not put there refuses before any append");
    let text = error.to_string();
    assert!(
        text.contains(run.base().as_str())
            && text.contains(first.commit_sha.as_str())
            && text.contains("sequence 0"),
        "the refusal names what it found, what the log authorizes and the publication that put \
         it there: {text}"
    );
    assert_eq!(
        run.emitter.durable_kinds(),
        kinds_before,
        "nothing was appended: beta was not published over alpha's lost change"
    );
    assert_eq!(
        run.head().as_deref(),
        Some(run.base().as_str()),
        "the foreign head was neither moved nor recreated"
    );
    assert_eq!(
        run.task_state(ALPHA),
        TaskState::Merged,
        "alpha stays merged: the log is the record and the foreign ref does not rewrite it"
    );
    assert_eq!(run.task_state(BETA), TaskState::AwaitingMerge);
    assert!(
        run.reservations.is_empty() && run.reservations.balances(),
        "a pre-append failure cancels the provisional pair"
    );
    assert_eq!(
        run.count_after(
            mark,
            EffectSiteId::Worktree(WorktreeSite::WriteStagingIntent),
            HookPhase::Before
        ),
        0,
        "the refusal came before any staging effect"
    );
    assert!(
        !run.observed(
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ) || run.count_after(
            mark,
            EffectSiteId::Ref(RefSite::CompareAndSwapIntegration),
            HookPhase::Before
        ) == 0,
        "no swap was issued against a foreign head"
    );
    assert_eq!(count_objects(&run), objects_before, "no object was created");
    assert!(run.emitter.fold().transaction().is_none());
    run.replay_twice_equal();

    git(
        &run.fixture.base,
        &[
            "update-ref",
            "--no-deref",
            run.integration_ref().as_str(),
            first.commit_sha.as_str(),
            run.base().as_str(),
        ],
    );
    published(
        integrate_through(&mut run, &second)
            .expect("with the ref back at the log's publication, beta integrates"),
    );
    assert_eq!(run.task_state(BETA), TaskState::Merged);
    let head = run.head().expect("beta's publication moved the ref");
    assert_eq!(
        git(&run.fixture.base, &["show", &format!("{head}:a.txt")]),
        "alpha",
        "beta's publication still carries alpha's change"
    );
    assert_eq!(
        authorized_head(
            run.emitter.fold().started().expect("started"),
            &run.emitter.durable_events()
        ),
        AuthorizedHead {
            head: CommitSha(head),
            published_by: Some(SequenceId(1)),
        },
        "the rule the live decision and the resume check share names the latest publication"
    );
    run.replay_twice_equal();
}
