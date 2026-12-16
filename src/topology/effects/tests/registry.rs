use super::*;

// -----------------------------------------------------------------------
// The registry format
// -----------------------------------------------------------------------

#[test]
fn a_residue_class_entry_with_an_executed_hook_claim_is_refused() {
    // ST-07's load-bearing clause, on its own, in both the ways the claim
    // can be made: through the evidence and through the label.
    let site = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let sound = residue_entry(site, 61, 0);
    FaultRegistry::new()
        .insert(sound.clone())
        .expect("a well-formed recovery-proven entry");

    let mut claims_by_evidence = sound.clone();
    claims_by_evidence.evidence = Evidence::Executed {
        test: "st07::pretending_the_internal_point_ran".to_owned(),
        passed: true,
    };
    let error = FaultRegistry::new()
        .insert(claims_by_evidence.clone())
        .expect_err("executed-hook evidence for a residue class");
    assert!(
        matches!(error, RegistryError::ResidueClaimsExecution { .. }),
        "{error}"
    );

    let mut claims_by_label = sound.clone();
    claims_by_label.label = EvidenceLabel::ExecutionObserved;
    let error = FaultRegistry::new()
        .insert(claims_by_label.clone())
        .expect_err("an execution-observed label on a residue class");
    assert!(
        matches!(error, RegistryError::ResidueClaimsExecution { .. }),
        "{error}"
    );

    // And the bijection refuses the same document, because a registry.json
    // handed to a reviewer never went through `insert`.
    let host = Host::current();
    for bad in [claims_by_evidence, claims_by_label] {
        let mut entries = self_test_registry(host);
        let slot = entries
            .iter_mut()
            .find(|entry| entry.key() == bad.key())
            .expect("the self-test registry holds this key");
        *slot = bad;
        let failures = check_bijection(
            &self_test_inventory(),
            &self_test_harness(host),
            &entries,
            host,
        );
        assert!(
            failures
                .iter()
                .any(|f| matches!(f, BijectionFailure::ResidueClaimsExecution { .. })),
            "{failures:#?}"
        );
    }

    // The converse is refused too: a hook entry cannot borrow the label
    // that exists for what no hook can reach.
    let mut hook = hook_entry(site, EntryPhase::Before);
    hook.label = EvidenceLabel::RecoveryProven;
    // An assertion naming the premise rather than an `unreachable!` arm: §7
    // denies `unreachable!` in tests too, having no Clippy allowance to take,
    // and a test that fails its own setup says which premise failed.
    assert!(
        matches!(sound.evidence, Evidence::RecoveryProven { .. }),
        "the sound entry is recovery-proven"
    );
    hook.evidence = sound.evidence.clone();
    let error = FaultRegistry::new()
        .insert(hook.clone())
        .expect_err("a before-phase claiming recovery-proven evidence");
    assert!(
        matches!(error, RegistryError::HookClaimsRecoveryProof { .. }),
        "{error}"
    );

    // And what the bijection says about the same hand-edited document. The
    // format's refusal is one answer; the other is that this hook phase
    // carries nothing saying it executed, which is the question the
    // bijection is asking. The synthetic and sampling records inside it are
    // left unread rather than held to a residue class the entry is not
    // about — reporting on them would be reporting on a claim nobody made,
    // and there is no class here to say what they should have classified
    // as.
    let mut entries = self_test_registry(host);
    let slot = entries
        .iter_mut()
        .find(|entry| entry.key() == hook.key())
        .expect("the self-test registry holds this site's before phase");
    *slot = hook;
    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &entries,
        host,
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::InvalidEntry {
                error: RegistryError::HookClaimsRecoveryProof { .. },
                ..
            }
        )),
        "{failures:#?}"
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::MissingEvidence { site: named, phase: EntryPhase::Before }
                if *named == site
        )),
        "a before phase carrying recovery-proven evidence was read as evidenced: {failures:#?}"
    );
    assert!(
        !failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::ResidueElementNotConstructed { .. }
                | BijectionFailure::ResidueElementNotRecovered { .. }
                | BijectionFailure::ResidueElementMisclassified { .. }
        )),
        "the records of a class the entry is not about were read anyway: {failures:#?}"
    );
}

#[test]
fn the_format_admits_exactly_one_evidence_shape_and_label_per_phase_kind() {
    // The crossed grid: five phase kinds x three evidence shapes x two
    // labels. Five cells are legal and twenty-five are refused; the whole
    // thirty are enumerated rather than sampled, because any smaller set
    // is satisfiable by a rule that happens to agree on the cases tried.
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let skipped = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let phases = [
        (commit_tree, EntryPhase::Before),
        (commit_tree, EntryPhase::After),
        (
            commit_tree,
            EntryPhase::Point {
                point: SubEffectPoint::IdUnread,
                mode: InjectionMode::Kill,
            },
        ),
        (
            commit_tree,
            EntryPhase::Residue {
                class: ResidueClass::ObjectInternal,
            },
        ),
        (skipped, EntryPhase::NoExecution),
    ];
    let executed = Evidence::Executed {
        test: "grid::executed".to_owned(),
        passed: true,
    };
    let not_executed = Evidence::NotExecuted {
        test: "grid::not-executed".to_owned(),
        passed: true,
        sequences: FAST_SEQUENCES
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
    };
    // Assertions naming the premise rather than `unreachable!` arms: §7 denies
    // that macro in tests too, and a test that fails its own setup says which
    // premise failed.
    let recovery = residue_entry(commit_tree, 61, 0).evidence;
    assert!(
        matches!(recovery, Evidence::RecoveryProven { .. }),
        "a residue entry carries recovery-proven evidence"
    );
    let recovery_for_skipped = residue_entry(skipped, 23, 4).evidence;
    assert!(
        matches!(recovery_for_skipped, Evidence::RecoveryProven { .. }),
        "a residue entry carries recovery-proven evidence"
    );

    let mut legal = 0;
    let mut refused = 0;
    for (site, phase) in phases {
        for evidence_kind in 0..3 {
            for label in [
                EvidenceLabel::ExecutionObserved,
                EvidenceLabel::RecoveryProven,
            ] {
                let evidence = match evidence_kind {
                    0 => executed.clone(),
                    1 => not_executed.clone(),
                    _ if site == skipped => recovery_for_skipped.clone(),
                    _ => recovery.clone(),
                };
                let mut entry = hook_entry(site, phase);
                if phase == EntryPhase::NoExecution {
                    entry.order = None;
                }
                entry.evidence = evidence;
                entry.label = label;

                let expected_legal = matches!(
                    (phase, evidence_kind, label),
                    (
                        EntryPhase::Before | EntryPhase::After | EntryPhase::Point { .. },
                        0,
                        EvidenceLabel::ExecutionObserved
                    ) | (EntryPhase::NoExecution, 1, EvidenceLabel::ExecutionObserved)
                        | (EntryPhase::Residue { .. }, 2, EvidenceLabel::RecoveryProven)
                );
                // *Which* refusal, and not merely that there was one. The
                // twenty-five illegal cells are refused by six different
                // clauses, and a format that answered one refusal for every
                // wrong cell -- or that reached the label rules before the
                // residue clause -- satisfies `is_err()` at all twenty-five.
                // The clauses, in the order `validate_entry` applies them: a
                // residue class whose evidence or label claims an execution;
                // then a phase that is not about a class carrying
                // recovery-proven evidence; then a label that is not the one
                // the phase requires; then a no-execution record carrying
                // executed-hook evidence, or a hook phase carrying a
                // not-executed record; then a label that contradicts the
                // evidence's own shape.
                let residue_phase = matches!(phase, EntryPhase::Residue { .. });
                let no_execution = phase == EntryPhase::NoExecution;
                let expected_refusal = if residue_phase
                    && (evidence_kind == 0 || label == EvidenceLabel::ExecutionObserved)
                {
                    Some("residue-claims-execution")
                } else if !residue_phase && evidence_kind == 2 {
                    Some("hook-claims-recovery-proof")
                } else if expected_legal {
                    None
                } else if label != phase.required_label() {
                    Some("mislabelled")
                } else if no_execution && evidence_kind == 0 {
                    Some("no-execution-claims-hook")
                } else if !residue_phase && evidence_kind == 1 {
                    Some("hook-claims-no-execution")
                } else {
                    // A residue class, correctly labelled, carrying a
                    // not-executed record: the label and the evidence's own
                    // shape disagree.
                    Some("label-contradicts-evidence")
                };
                let result = FaultRegistry::new().insert(entry);
                assert_eq!(
                    result.is_ok(),
                    expected_legal,
                    "phase {phase}, evidence {evidence_kind}, label {label:?}: {result:?}"
                );
                match (expected_refusal, &result) {
                    (None, Ok(())) => legal += 1,
                    (
                        Some("residue-claims-execution"),
                        Err(RegistryError::ResidueClaimsExecution { .. }),
                    )
                    | (
                        Some("hook-claims-recovery-proof"),
                        Err(RegistryError::HookClaimsRecoveryProof { .. }),
                    )
                    | (Some("mislabelled"), Err(RegistryError::MislabelledEntry { .. }))
                    | (
                        Some("no-execution-claims-hook"),
                        Err(RegistryError::NoExecutionClaimsHook { .. }),
                    )
                    | (
                        Some("hook-claims-no-execution"),
                        Err(RegistryError::HookClaimsNoExecution { .. }),
                    )
                    | (
                        Some("label-contradicts-evidence"),
                        Err(RegistryError::LabelContradictsEvidence { .. }),
                    ) => {
                        refused += 1;
                    }
                    _ => panic!(
                        "phase {phase}, evidence {evidence_kind}, label {label:?}: expected \
                         {expected_refusal:?}, got {result:?}"
                    ),
                }
            }
        }
    }
    assert_eq!((legal, refused), (5, 25));
}

#[test]
fn the_format_refuses_an_entry_that_disagrees_with_the_site_it_names() {
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let append = EffectSiteId::Event(EventSite::AppendFirst);

    // A fault row that is not the site's.
    let mut entry = hook_entry(commit_tree, EntryPhase::Before);
    entry.fault_row = FaultRow::TFinish;
    assert!(matches!(
        FaultRegistry::new().insert(entry).expect_err("wrong row"),
        RegistryError::WrongFaultRow { .. }
    ));

    // An order the site cannot leave observable, in both directions: a
    // site with one order carrying the other or none, and a site with no
    // order carrying one.
    let mut entry = hook_entry(commit_tree, EntryPhase::Before);
    entry.order = Some(ObservableOrder::EventBeforeEffect);
    assert!(matches!(
        FaultRegistry::new().insert(entry).expect_err("wrong order"),
        RegistryError::WrongOrder { .. }
    ));
    let mut entry = hook_entry(commit_tree, EntryPhase::Before);
    entry.order = None;
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("missing order"),
        RegistryError::WrongOrder { .. }
    ));
    let mut entry = hook_entry(append, EntryPhase::Before);
    entry.order = Some(ObservableOrder::EffectBeforeEvent);
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("an append has no order"),
        RegistryError::WrongOrder { .. }
    ));

    // A point the site does not expose, and a mode it does not support.
    let entry = hook_entry(
        commit_tree,
        EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill,
        },
    );
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("no such point"),
        RegistryError::NoSuchPoint { .. }
    ));
    let entry = hook_entry(
        commit_tree,
        EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::ErrorReturn,
        },
    );
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("no such mode"),
        RegistryError::NoSuchPoint { .. }
    ));

    // A residue class the site does not register.
    let entry = hook_entry(
        append,
        EntryPhase::Residue {
            class: ResidueClass::ObjectInternal,
        },
    );
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("no such class"),
        RegistryError::NoSuchResidueClass { .. }
    ));

    // A no-execution record for a site a fast sequence does not skip.
    let entry = no_execution_entry(append);
    assert!(matches!(
        FaultRegistry::new()
            .insert(entry)
            .expect_err("only three sites may claim they did not run"),
        RegistryError::NoExecutionNotSkipped { .. }
    ));
    for site in fast_path_skipped() {
        FaultRegistry::new()
            .insert(no_execution_entry(site))
            .expect("the three the design names");
    }
}

#[test]
fn the_format_refuses_an_incomplete_or_invented_synthetic_record() {
    let site = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    assert_eq!(site.residue_elements().len(), 7);

    // Every element removed in turn: a class whose evidence skipped one is
    // a class whose recovery was never shown for that element.
    for absent in site.residue_elements() {
        let mut entry = residue_entry(site, 23, 4);
        if let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence {
            synthetic.retain(|record| record.element != *absent);
        }
        let error = FaultRegistry::new()
            .insert(entry)
            .expect_err("a missing element");
        assert!(
            matches!(error, RegistryError::MissingSyntheticElement { element, .. } if element == *absent),
            "{error}"
        );
    }

    // And an element the site's command cannot leave: a `MERGE_HEAD` in a
    // repair worktree that only ever cherry-picks one commit is evidence
    // about something that never happens there.
    let repair = EffectSiteId::Object(ObjectSite::RepairMaterialize);
    let mut entry = residue_entry(repair, 23, 4);
    if let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence {
        synthetic.push(SyntheticRecord {
            element: ResidueElement::MergeHead,
            constructed: true,
            classified: ObjectResidue::Internal,
            recovered: true,
        });
    }
    let error = FaultRegistry::new()
        .insert(entry)
        .expect_err("an unlisted element");
    assert!(
        matches!(error, RegistryError::UnlistedSyntheticElement { element, .. } if element == ResidueElement::MergeHead),
        "{error}"
    );
}

#[test]
fn the_expected_residue_of_a_phase_is_the_sites_own_semantics() {
    // The values, written from `fault_injection_registry.structure` rather
    // than read back from `expected_rows`, so this pins the table and not
    // merely today's output of it.
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let repair = EffectSiteId::Object(ObjectSite::RepairMaterialize);
    let append = EffectSiteId::Event(EventSite::AppendFirst);
    let staging = EffectSiteId::Worktree(WorktreeSite::AddStaging);
    let internal = EntryPhase::Residue {
        class: ResidueClass::ObjectInternal,
    };
    let id_unread = EntryPhase::Point {
        point: SubEffectPoint::IdUnread,
        mode: InjectionMode::Kill,
    };

    // The before phase, from the packet and not from the code.
    //
    // "Object sites carry entries — before: no object (hook)" — the whole
    // group, by name.
    for site in EffectSiteId::all() {
        if site.group() == FunnelGroup::Object {
            assert!(site.expected_rows(EntryPhase::Before).is_empty(), "{site}");
        }
        assert!(
            site.expected_rows(EntryPhase::NoExecution).is_empty(),
            "{site}"
        );
    }
    // `transaction_fault_matrix[T-SCRUB]` — live and binding — boundary:
    // "task_candidate_created appended; worktree, its intent, or snapshots
    // not yet removed". The worktree is still there, and R9 is the row that
    // holds "task worktree + its durable synced intent, and the objects its
    // index or HEAD references".
    //
    // This is PR3-ST07-011's witness. Under the shipped authority the
    // literal `[R9]` below was the value `validate_entry` *refused*, and an
    // entry claiming an empty before phase was the one it accepted.
    let scrub = EffectSiteId::Worktree(WorktreeSite::Remove);
    assert_eq!(scrub.fault_row(), FaultRow::TScrub);
    assert_eq!(scrub.row(), ResourceRow::R9);
    assert_eq!(
        scrub.expected_rows(EntryPhase::Before),
        vec![ResourceRow::R9]
    );
    assert_eq!(
        scrub.semantics(EntryPhase::Before).artifact,
        ResidueArtifact::TargetIntact
    );
    // The same matrix row covers the intent and the snapshots it names.
    for site in [
        EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
        EffectSiteId::Snapshot(SnapshotSite::Remove),
        EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
    ] {
        assert_eq!(site.fault_row(), FaultRow::TScrub, "{site}");
        assert_eq!(site.expected_rows(EntryPhase::Before), vec![site.row()]);
    }
    // T-FAST: "assert_publishable read the integration ref head H ==
    // candidate.base_sha" — the CAS replaces a head that is there.
    let cas = EffectSiteId::Ref(RefSite::CompareAndSwapIntegration);
    assert_eq!(cas.fault_row(), FaultRow::TFast);
    assert_eq!(
        cas.expected_rows(EntryPhase::Before),
        vec![ResourceRow::R21]
    );
    // T-RUNSTART: "no ref until P8" — the creation of the same ref, in the
    // same row, finds nothing. The two differ in the authority and not in
    // anything a generic rule over R21 could see.
    let create_ref = EffectSiteId::Ref(RefSite::CreateIntegration);
    assert_eq!(create_ref.row(), cas.row());
    assert!(create_ref.expected_rows(EntryPhase::Before).is_empty());
    // T-CAND-OBJ (b): "the object and the candidate-prepared pin (R23)
    // exist" — so the deletion of that pin finds it, and the pinning does
    // not: "(a) ... and no pin exists".
    assert_eq!(
        EffectSiteId::Ref(RefSite::DeleteCandidatePin).expected_rows(EntryPhase::Before),
        vec![ResourceRow::R23]
    );
    assert!(
        EffectSiteId::Ref(RefSite::PinCandidatePrepared)
            .expected_rows(EntryPhase::Before)
            .is_empty()
    );
    // T-RUNSTART again: "P6 run_started durable ..., marker still present;
    // P7 marker removed".
    assert_eq!(
        EffectSiteId::RunDir(RunDirSite::RemoveMarker).expected_rows(EntryPhase::Before),
        vec![ResourceRow::R21]
    );
    // ...and "P1 marker **staged (.creating.tmp)** or published
    // (.creating ...)": the publication renames a temporary its own
    // staging site made durable, so R21 holds something at its before hook
    // — and what it holds is not the marker, so the words differ from
    // `RemoveMarker`'s even though the row does not.
    assert_eq!(
        EffectSiteId::RunDir(RunDirSite::PublishMarker).expected_rows(EntryPhase::Before),
        vec![ResourceRow::R21]
    );
    assert_eq!(
        EffectSiteId::RunDir(RunDirSite::PublishMarker)
            .semantics(EntryPhase::Before)
            .artifact,
        ResidueArtifact::PrecursorDurable
    );
    assert!(
        EffectSiteId::RunDir(RunDirSite::StageMarker)
            .expected_rows(EntryPhase::Before)
            .is_empty(),
        "the staging is the first half of the pair and finds nothing"
    );
    // PR3-ST07-014. `transaction_fault_matrix[T-DISPATCH]` — live and
    // binding — puts the boundary at "worktree **intent** or worktree not
    // yet created" and tables the resume as "recreate it (**intent then
    // add**)"; R9 is "Task worktree **+ its durable synced intent**". So a
    // kill at `Worktree.Add`'s before hook leaves R9 holding that intent.
    // The predecessor answered `[]` here and refused exactly the literal
    // below.
    let add = EffectSiteId::Worktree(WorktreeSite::Add);
    assert_eq!(add.row(), ResourceRow::R9);
    assert_eq!(add.fault_row(), FaultRow::TDispatch);
    assert_eq!(add.expected_rows(EntryPhase::Before), vec![ResourceRow::R9]);
    assert_eq!(
        add.semantics(EntryPhase::Before).artifact,
        ResidueArtifact::PrecursorDurable
    );
    // And the row is the same one `Worktree.Remove` names while the words
    // are not: R9 holds the intent here and the worktree there, and an
    // entry that said "the artifact this site acts on is present and
    // unchanged" of an add would be false.
    let scrub_words = EffectSiteId::Worktree(WorktreeSite::Remove)
        .semantics(EntryPhase::Before)
        .artifact;
    assert_eq!(scrub_words, ResidueArtifact::TargetIntact);
    assert_ne!(
        add.semantics(EntryPhase::Before).artifact.detail(),
        scrub_words.detail()
    );
    // The intent that add follows is itself a creation, and finds nothing.
    assert!(
        EffectSiteId::Worktree(WorktreeSite::WriteIntent)
            .expected_rows(EntryPhase::Before)
            .is_empty(),
        "the first half of the pair creates the intent it is about to write"
    );
    // WHERE THIS CLASSIFICATION STOPS, as an assertion rather than a
    // paragraph. `RunDir.CreatePrivateDir` runs at T-RUNSTART's P3a, after
    // "P0 public directory created" and "P1 marker ... published" — both
    // durable, both accounted for by R21, the same row this site names —
    // and its before phase still names nothing, because neither is an
    // earlier state of the private directory. A before phase names this
    // site's own artifact, not the durable prefix of its transaction.
    assert_eq!(
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir).row(),
        ResourceRow::R21
    );
    assert!(
        EffectSiteId::RunDir(RunDirSite::CreatePrivateDir)
            .expected_rows(EntryPhase::Before)
            .is_empty(),
        "the public half is durable at P3a and this entry does not claim it"
    );
    assert!(
        EffectSiteId::Event(EventSite::Append)
            .expected_rows(EntryPhase::Before)
            .is_empty(),
        "an append names the line it appends, not the log the open created"
    );
    // The containment rows, from `containment_sub_effects`: Windows kills
    // leave "no host process", Unix kills leave a group "the reaper settles
    // while holding R28". Both were R22 — the host-process handle row — and
    // both contradicted their own entry's detail.
    let spawn = EffectSiteId::Process(ProcessSite::Spawn);
    assert_eq!(spawn.row(), ResourceRow::R22);
    for point in [
        SubEffectPoint::AmbientJobJoined,
        SubEffectPoint::CreatedSuspended,
        SubEffectPoint::PrivateJobAssigned,
        SubEffectPoint::Resumed,
    ] {
        let phase = EntryPhase::Point {
            point,
            mode: InjectionMode::Kill,
        };
        assert!(spawn.expected_rows(phase).is_empty(), "{point}");
        assert_eq!(
            spawn.semantics(phase).artifact,
            ResidueArtifact::NoHostProcess
        );
    }
    for point in [
        SubEffectPoint::ReaperStarted,
        SubEffectPoint::PreExecPgidAndRegister,
        SubEffectPoint::Exec,
        SubEffectPoint::Registered,
    ] {
        let phase = EntryPhase::Point {
            point,
            mode: InjectionMode::Kill,
        };
        assert_eq!(
            spawn.expected_rows(phase),
            vec![ResourceRow::R28],
            "{point}"
        );
        assert_eq!(
            spawn.semantics(phase).artifact,
            ResidueArtifact::ReaperHeldGroup
        );
    }
    // And R22 is not left unused by the repair: the site's own after phase
    // is still the handle row, which is what makes the point rows a
    // statement about the points rather than a blanket change.
    assert_eq!(
        spawn.expected_rows(EntryPhase::After),
        vec![ResourceRow::R22]
    );
    // "after: the object present and referenced by the row named by row(),
    // or unreferenced R27 for the commit-tree sites"
    assert_eq!(
        commit_tree.expected_rows(EntryPhase::After),
        vec![ResourceRow::R27]
    );
    assert_eq!(commit_tree.row(), ResourceRow::R27);
    assert_eq!(
        append.expected_rows(EntryPhase::After),
        vec![ResourceRow::R21]
    );
    assert_eq!(
        staging.expected_rows(EntryPhase::After),
        vec![staging.row()]
    );
    // "IdUnread ... R27 object without a recorded id"
    assert_eq!(commit_tree.expected_rows(id_unread), vec![ResourceRow::R27]);
    // "Internal residue class ... objects present and unreferenced, R27,
    // with administrative residue in the owning worktree"
    assert_eq!(commit_tree.expected_rows(internal), vec![ResourceRow::R27]);
    assert_eq!(
        repair.expected_rows(internal),
        vec![ResourceRow::R27, repair.row()]
    );
    assert_ne!(
        repair.row(),
        ResourceRow::R27,
        "the two-row case has to be a site whose own row is not R27, or it is the one-row case"
    );

    // And the two phases `structure` binds to the before-phase action, and
    // no others.
    assert!(id_unread.resumes_as_before());
    assert!(internal.resumes_as_before());
    for phase in [
        EntryPhase::Before,
        EntryPhase::After,
        EntryPhase::NoExecution,
        EntryPhase::Point {
            point: SubEffectPoint::Written,
            mode: InjectionMode::Kill,
        },
    ] {
        assert!(!phase.resumes_as_before(), "{phase}");
    }
}

#[test]
fn the_format_refuses_residue_and_resume_semantics_the_site_does_not_have() {
    // A2's and A3's shared blind spot: an entry can be complete, correctly
    // keyed, correctly labelled and carry passing evidence while claiming
    // that a fault at its point leaves an unrelated ledger row and that a
    // resume does something the fault matrix does not say. Neither field
    // was consulted, so a unique garbage string in either satisfied the
    // fixture's own diversity counts as well as a right answer would.
    let host = Host::current();
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let internal = EntryPhase::Residue {
        class: ResidueClass::ObjectInternal,
    };

    // Wrong rows, one wrong way at a time, for a residue class whose
    // authority is R27 alone.
    for (label, rows) in [
        ("an unrelated row", vec![ResourceRow::R9]),
        ("no rows at all", Vec::new()),
        (
            "R27 plus a row this site does not hold",
            vec![ResourceRow::R27, ResourceRow::R24],
        ),
        (
            "the right row twice",
            vec![ResourceRow::R27, ResourceRow::R27],
        ),
    ] {
        let mut entry = residue_entry(commit_tree, 61, 0);
        entry.expected_residue.rows = rows.clone();
        let error =
            validate_entry(&entry).expect_err("an entry claiming residue the site does not leave");
        assert!(
            matches!(error, RegistryError::WrongResidueRows { .. }),
            "{label} was accepted: {error}"
        );
        assert_eq!(
            FaultRegistry::new().insert(entry.clone()),
            Err(error),
            "{label} was accepted by the constructor"
        );
    }

    // An after-phase entry that claims the before-phase's empty residue,
    // and a before-phase entry that claims the after-phase's row: the two
    // directions of the same relation.
    let mut empty_after = hook_entry(commit_tree, EntryPhase::After);
    empty_after.expected_residue.rows = Vec::new();
    assert!(matches!(
        validate_entry(&empty_after),
        Err(RegistryError::WrongResidueRows { .. })
    ));
    let mut full_before = hook_entry(commit_tree, EntryPhase::Before);
    full_before.expected_residue.rows = vec![ResourceRow::R27];
    assert!(matches!(
        validate_entry(&full_before),
        Err(RegistryError::WrongResidueRows { .. })
    ));

    // A resume action that is not a resume action at all.
    let mut unnamed = hook_entry(commit_tree, EntryPhase::Before);
    unnamed.resume_action = "   ".to_owned();
    assert!(matches!(
        validate_entry(&unnamed),
        Err(RegistryError::UnnamedResumeAction { .. })
    ));

    // A resume action that is a resume action and is not this one. The
    // blank check above was the whole of what the format asked of the
    // field for every phase but two, so a unique, plausible, false claim
    // passed — and passed the fixture's own diversity counts while it did.
    for phase in [
        EntryPhase::Before,
        EntryPhase::After,
        EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
        internal,
    ] {
        let mut entry = if phase == internal {
            residue_entry(commit_tree, 61, 0)
        } else {
            hook_entry(commit_tree, phase)
        };
        entry.resume_action = "retry the command from the start".to_owned();
        let error = validate_entry(&entry).expect_err("a resume the matrix does not table");
        assert!(
            matches!(error, RegistryError::WrongResumeAction { .. }),
            "{phase}: {error}"
        );

        let mut entry = if phase == internal {
            residue_entry(commit_tree, 61, 0)
        } else {
            hook_entry(commit_tree, phase)
        };
        entry.expected_residue.detail = "some durable state or other".to_owned();
        let error = validate_entry(&entry).expect_err("residue the site does not leave");
        assert!(
            matches!(error, RegistryError::WrongResidueDetail { .. }),
            "{phase}: {error}"
        );
    }

    // Swapping two real answers is the sharper direction: both strings are
    // the matrix's own words, and neither belongs to this coordinate.
    let mut swapped = hook_entry(commit_tree, EntryPhase::After);
    swapped.expected_residue.detail = commit_tree
        .semantics(EntryPhase::Before)
        .artifact
        .detail()
        .to_owned();
    assert!(matches!(
        validate_entry(&swapped),
        Err(RegistryError::WrongResidueDetail { .. })
    ));
    let mut swapped = hook_entry(commit_tree, EntryPhase::After);
    swapped.resume_action = commit_tree
        .semantics(EntryPhase::Before)
        .action
        .text()
        .to_owned();
    assert!(matches!(
        validate_entry(&swapped),
        Err(RegistryError::WrongResumeAction { .. })
    ));

    // And the relation that needs the whole slice: `IdUnread` and the
    // `Internal` class resume by the site's *before-phase* action. The
    // format now refuses the entry on its own — the authority tables one
    // action for the coordinate — and `check_bijection`, which collects
    // failures rather than stopping at the first, still names the relation
    // it breaks as well as the entry it invalidates.
    for phase in [
        internal,
        EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
    ] {
        let mut entries = self_test_registry(host);
        entries
            .iter_mut()
            .find(|entry| entry.site == commit_tree && entry.phase == phase)
            .expect("the fixture carries this entry")
            .resume_action = "do nothing".to_owned();
        let failures = check_bijection(
            &self_test_inventory(),
            &self_test_harness(host),
            &entries,
            host,
        );
        assert!(
            failures.iter().any(|failure| matches!(
                failure,
                BijectionFailure::ResumeActionNotBeforeAction { .. }
            )),
            "a {phase} entry resuming by something other than the before-phase action passed: \
                 {failures:#?}"
        );
        assert!(
            failures
                .iter()
                .any(|failure| matches!(failure, BijectionFailure::InvalidEntry { .. })),
            "{failures:#?}"
        );
    }
}

#[test]
fn a_pruning_sites_after_phase_records_the_objects_it_released() {
    // `structure`: "the pruning sites' after-phase entries record the
    // released objects as R27 residue". The framework shipped with one
    // `After | Point => vec![self.row()]` arm, so the packet-required entry
    // was *refused* and the wrong one — a removed worktree still held by
    // R9 — was the only one the format would take.
    let removed = EffectSiteId::Worktree(WorktreeSite::Remove);
    assert_eq!(removed.row(), ResourceRow::R9, "the row it accounted for");
    assert_eq!(
        removed.expected_rows(EntryPhase::After),
        vec![ResourceRow::R27],
        "a forced removal releases its index-referenced objects and keeps nothing"
    );

    let mut entry = hook_entry(removed, EntryPhase::After);
    validate_entry(&entry).expect("the packet-required released-object entry");
    entry.expected_residue.rows = vec![removed.row()];
    assert!(
        matches!(
            validate_entry(&entry),
            Err(RegistryError::WrongResidueRows { .. })
        ),
        "a removed worktree is still accounted for by the row it no longer occupies"
    );

    // Every pruning site the packet names, and only those: `Worktree.Remove`
    // and `Worktree.RemoveStaging`, `Snapshot.Remove`, and `Ref.Delete*`.
    let released: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.after_effect() == AfterEffect::Released)
        .map(|site| site.name())
        .collect();
    assert_eq!(
        released,
        BTreeSet::from([
            "Worktree.Remove".to_owned(),
            "Worktree.RemoveStaging".to_owned(),
            "Snapshot.Remove".to_owned(),
            "Ref.DeleteCandidatesRef".to_owned(),
            "Ref.DeleteCandidatePin".to_owned(),
            "Ref.DeletePreparedPin".to_owned(),
        ])
    );
    for site in EffectSiteId::all() {
        if site.after_effect() != AfterEffect::Released {
            continue;
        }
        assert_eq!(
            site.expected_rows(EntryPhase::After),
            vec![ResourceRow::R27],
            "{site}"
        );
        assert_eq!(
            site.semantics(EntryPhase::After).artifact,
            ResidueArtifact::Released,
            "{site}"
        );
    }
}

#[test]
fn both_commit_tree_sites_leave_an_unrecorded_id_at_r27() {
    // "IdUnread for the two commit-tree sites (hook; R27 object without a
    // recorded id)". Both, and stated rather than inherited from `row()`:
    // `row()` is R27 for both today, which is exactly why moving one of
    // them to R24 survived the suite.
    let id_unread = EntryPhase::Point {
        point: SubEffectPoint::IdUnread,
        mode: InjectionMode::Kill,
    };
    let sites: Vec<EffectSiteId> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.sub_effects().contains(&SubEffectPoint::IdUnread))
        .collect();
    assert_eq!(
        sites,
        vec![
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        ],
        "the two the packet names, in inventory order"
    );
    for site in sites {
        assert_eq!(
            site.expected_rows(id_unread),
            vec![ResourceRow::R27],
            "{site}"
        );
        let semantics = site.semantics(id_unread);
        assert_eq!(semantics.artifact, ResidueArtifact::IdNotRecorded, "{site}");
        assert_eq!(
            semantics.action,
            site.semantics(EntryPhase::Before).action,
            "{site}: \"resume action = the before-phase action\""
        );
        let mut entry = hook_entry(site, id_unread);
        validate_entry(&entry).expect("the packet's own entry");
        entry.expected_residue.rows = vec![ResourceRow::R24];
        assert!(matches!(
            validate_entry(&entry),
            Err(RegistryError::WrongResidueRows { .. })
        ));
    }
}

/// Every site of the inventory and what its *after* phase leaves, written
/// out by dotted name from the packet's own words rather than derived from
/// the enums.
///
/// Independent of the production table in the way that matters: production
/// classifies by variant pattern, in eleven grouped matches, and this is a
/// flat list keyed by the name the wire format uses. A production arm that
/// merges two variants, moves one between buckets, or acquires a default
/// disagrees with a row here; a site added to a group and forgotten here
/// fails the totality assertion below rather than passing unclassified.
///
/// Reading:
///
/// * `Referenced` — the site publishes something and its own `row()`
///   references it afterwards.
/// * `Unreferenced` — "unreferenced R27 for the commit-tree sites".
/// * `Released` — a pruning site: "the release of objects to R27 is never
///   a separate effect but the after-phase residue of the pruning sites
///   (Worktree.Remove, Snapshot.Remove, Ref.Delete*), whose entries record
///   it", and `effect_phases_covered`'s "worktree/staging/snapshot ...
///   removals (forced; with the objects they referenced released to R27
///   and administrative residue removed)".
/// * `Removed` — a removal with no objects to release: the row that
///   accounted for what it removed holds nothing afterwards.
/// * `NoEffect` — the four sites the design says perform no effect.
const AFTER_EFFECT_ORACLE: &[(&str, AfterEffect)] = &[
    ("Worktree.CreateExecutionRoot", AfterEffect::Referenced),
    ("Worktree.RemoveExecutionRoot", AfterEffect::Removed),
    ("Worktree.WriteIntent", AfterEffect::Referenced),
    ("Worktree.Add", AfterEffect::Referenced),
    ("Worktree.Verify", AfterEffect::NoEffect),
    ("Worktree.Remove", AfterEffect::Released),
    ("Worktree.RemoveIntent", AfterEffect::Removed),
    ("Worktree.WriteStagingIntent", AfterEffect::Referenced),
    ("Worktree.AddStaging", AfterEffect::Referenced),
    ("Worktree.RemoveStaging", AfterEffect::Released),
    ("Worktree.RemoveStagingIntent", AfterEffect::Removed),
    ("Snapshot.WriteIntent", AfterEffect::Referenced),
    ("Snapshot.Add", AfterEffect::Referenced),
    ("Snapshot.Remove", AfterEffect::Released),
    ("Snapshot.RemoveIntent", AfterEffect::Removed),
    ("Ref.CreateIntegration", AfterEffect::Referenced),
    ("Ref.CompareAndSwapIntegration", AfterEffect::Referenced),
    ("Ref.CreateCandidates", AfterEffect::Referenced),
    ("Ref.DeleteCandidatesRef", AfterEffect::Released),
    ("Ref.PinCandidatePrepared", AfterEffect::Referenced),
    ("Ref.DeleteCandidatePin", AfterEffect::Released),
    ("Ref.PinPrepared", AfterEffect::Referenced),
    ("Ref.DeletePreparedPin", AfterEffect::Released),
    ("Object.CandidateStage", AfterEffect::Referenced),
    ("Object.CandidateWriteTree", AfterEffect::Referenced),
    ("Object.SnapshotCommitTree", AfterEffect::Unreferenced),
    ("Object.CandidateCommitTree", AfterEffect::Unreferenced),
    ("Object.ProposalCherryPick", AfterEffect::Referenced),
    ("Object.RepairMaterialize", AfterEffect::Referenced),
    ("RunDir.CreatePublicDir", AfterEffect::Referenced),
    ("RunDir.StageMarker", AfterEffect::Referenced),
    ("RunDir.PublishMarker", AfterEffect::Referenced),
    ("RunDir.RemoveMarker", AfterEffect::Removed),
    ("RunDir.CreatePrivateDir", AfterEffect::Referenced),
    ("RunDir.StageOwnerRecord", AfterEffect::Referenced),
    ("RunDir.PublishOwnerRecord", AfterEffect::Referenced),
    ("RunDir.StageCommitRecord", AfterEffect::Referenced),
    ("RunDir.PublishCommitRecord", AfterEffect::Referenced),
    ("RunDir.WritePlan", AfterEffect::Referenced),
    ("RunDir.WriteReport", AfterEffect::Referenced),
    ("RunDir.WriteQuestionPayload", AfterEffect::Referenced),
    ("RunDir.RemovePrivateHusk", AfterEffect::Removed),
    ("RunDir.RemovePublicHusk", AfterEffect::Removed),
    ("Event.OpenLog", AfterEffect::Referenced),
    ("Event.ProvePrefixStable", AfterEffect::NoEffect),
    ("Event.AppendFirst", AfterEffect::Referenced),
    ("Event.Append", AfterEffect::Referenced),
    ("Event.AppendInformational", AfterEffect::Referenced),
    ("Event.LegacyOpenLog", AfterEffect::Referenced),
    ("Event.LegacyAppend", AfterEffect::Referenced),
    ("Answer.StageWrite", AfterEffect::Referenced),
    ("Answer.PublishRename", AfterEffect::Referenced),
    ("Answer.Ingest", AfterEffect::NoEffect),
    ("Lock.AcquireRun", AfterEffect::Referenced),
    ("Lock.AcquireWorktree", AfterEffect::Referenced),
    ("Lock.ProbeCleanupExclusive", AfterEffect::MomentaryHold),
    ("Lock.Release", AfterEffect::Removed),
    ("Lock.CreateWorktreeLockFile", AfterEffect::Referenced),
    ("Lock.ObserveCleanupHold", AfterEffect::NoEffect),
    ("Report.Write", AfterEffect::Referenced),
    ("Process.Spawn", AfterEffect::Referenced),
    ("Process.Terminate", AfterEffect::Removed),
    ("Container.WriteIntent", AfterEffect::Referenced),
    ("Container.Create", AfterEffect::Referenced),
    ("Container.Start", AfterEffect::Referenced),
    ("Container.MountGitView", AfterEffect::Referenced),
    ("Container.Stop", AfterEffect::Referenced),
    ("Container.Remove", AfterEffect::Removed),
    ("Container.UnmountGitView", AfterEffect::Removed),
    ("Container.RemoveIntent", AfterEffect::Removed),
];

/// Every site and the before-phase state the packet gives it, written by
/// name.
///
/// PR3-ST07-011's witness table. A second, independent statement of
/// `before_state()` — not a derivation from it and not a derivation from
/// `after_effect()` either, which is why it is a literal list of seventy
/// names rather than a rule. The shipped authority answered "nothing is
/// durable" for all seventy, which is a rule that is right for forty-nine
/// of them and inverts the registry's verdict on the other twenty-one.
///
/// The twenty-one are every removal and release, plus the two in-place
/// replacements the fault matrix puts after an artifact that exists:
/// `Ref.CompareAndSwapIntegration` (T-FAST reads the head H before the CAS)
/// and `Container.Start`/`Container.Stop` (T-CONTAINER: "container created
/// ... and verified; docker start issued; ... the invocation running").
const BEFORE_STATE_ORACLE: &[(&str, BeforeState)] = &[
    ("Worktree.CreateExecutionRoot", BeforeState::Absent),
    ("Worktree.RemoveExecutionRoot", BeforeState::Present),
    ("Worktree.WriteIntent", BeforeState::Absent),
    ("Worktree.Add", BeforeState::PrecursorDurable),
    ("Worktree.Verify", BeforeState::Absent),
    ("Worktree.Remove", BeforeState::Present),
    ("Worktree.RemoveIntent", BeforeState::Present),
    ("Worktree.WriteStagingIntent", BeforeState::Absent),
    ("Worktree.AddStaging", BeforeState::PrecursorDurable),
    ("Worktree.RemoveStaging", BeforeState::Present),
    ("Worktree.RemoveStagingIntent", BeforeState::Present),
    ("Snapshot.WriteIntent", BeforeState::Absent),
    ("Snapshot.Add", BeforeState::PrecursorDurable),
    ("Snapshot.Remove", BeforeState::Present),
    ("Snapshot.RemoveIntent", BeforeState::Present),
    ("Ref.CreateIntegration", BeforeState::Absent),
    ("Ref.CompareAndSwapIntegration", BeforeState::Present),
    ("Ref.CreateCandidates", BeforeState::Absent),
    ("Ref.DeleteCandidatesRef", BeforeState::Present),
    ("Ref.PinCandidatePrepared", BeforeState::Absent),
    ("Ref.DeleteCandidatePin", BeforeState::Present),
    ("Ref.PinPrepared", BeforeState::Absent),
    ("Ref.DeletePreparedPin", BeforeState::Present),
    ("Object.CandidateStage", BeforeState::Absent),
    ("Object.CandidateWriteTree", BeforeState::Absent),
    ("Object.SnapshotCommitTree", BeforeState::Absent),
    ("Object.CandidateCommitTree", BeforeState::Absent),
    ("Object.ProposalCherryPick", BeforeState::Absent),
    ("Object.RepairMaterialize", BeforeState::Absent),
    ("RunDir.CreatePublicDir", BeforeState::Absent),
    ("RunDir.StageMarker", BeforeState::Absent),
    ("RunDir.PublishMarker", BeforeState::PrecursorDurable),
    ("RunDir.RemoveMarker", BeforeState::Present),
    ("RunDir.CreatePrivateDir", BeforeState::Absent),
    ("RunDir.StageOwnerRecord", BeforeState::Absent),
    ("RunDir.PublishOwnerRecord", BeforeState::PrecursorDurable),
    ("RunDir.StageCommitRecord", BeforeState::Absent),
    ("RunDir.PublishCommitRecord", BeforeState::PrecursorDurable),
    ("RunDir.WritePlan", BeforeState::Absent),
    ("RunDir.WriteReport", BeforeState::Absent),
    ("RunDir.WriteQuestionPayload", BeforeState::Absent),
    ("RunDir.RemovePrivateHusk", BeforeState::Present),
    ("RunDir.RemovePublicHusk", BeforeState::Present),
    ("Event.OpenLog", BeforeState::Absent),
    ("Event.ProvePrefixStable", BeforeState::Absent),
    ("Event.AppendFirst", BeforeState::Absent),
    ("Event.Append", BeforeState::Absent),
    ("Event.AppendInformational", BeforeState::Absent),
    ("Event.LegacyOpenLog", BeforeState::Absent),
    ("Event.LegacyAppend", BeforeState::Absent),
    ("Answer.StageWrite", BeforeState::Absent),
    ("Answer.PublishRename", BeforeState::PrecursorDurable),
    ("Answer.Ingest", BeforeState::Absent),
    ("Lock.AcquireRun", BeforeState::Absent),
    ("Lock.AcquireWorktree", BeforeState::Absent),
    ("Lock.ProbeCleanupExclusive", BeforeState::Absent),
    ("Lock.Release", BeforeState::Present),
    ("Lock.CreateWorktreeLockFile", BeforeState::Absent),
    ("Lock.ObserveCleanupHold", BeforeState::Absent),
    ("Report.Write", BeforeState::Absent),
    ("Process.Spawn", BeforeState::Absent),
    ("Process.Terminate", BeforeState::Present),
    ("Container.WriteIntent", BeforeState::Absent),
    ("Container.Create", BeforeState::PrecursorDurable),
    ("Container.Start", BeforeState::Present),
    ("Container.MountGitView", BeforeState::Absent),
    ("Container.Stop", BeforeState::Present),
    ("Container.Remove", BeforeState::Present),
    ("Container.UnmountGitView", BeforeState::Present),
    ("Container.RemoveIntent", BeforeState::Present),
];

/// The rows a fault at a point leaves holding something, as the packet
/// states them and not as `residue_rows` computes them.
///
/// Four answers, which is the point: the predecessor of `residue_rows`
/// returned the site's own row for thirteen of the fifteen points, and the
/// oracle that checked it recorded only a `bool` for "R27 or the site row"
/// — so it could not have expressed, let alone caught, a containment point
/// claiming R22 while its own artifact said the coordinator left no host
/// process at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OracleRows {
    /// The row the site's own `row()` names.
    SiteRow,
    /// R27 and nothing else.
    R27,
    /// R28 and nothing else — a surviving Unix reaper's cleanup hold (or a
    /// surviving engine `git update-ref` child's, which holds the same lease).
    R28,
    /// No row at all.
    NoRow,
}

impl OracleRows {
    /// The rows this answer names at a site whose own row is `site_row`.
    fn rows(self, site_row: ResourceRow) -> Vec<ResourceRow> {
        match self {
            Self::SiteRow => vec![site_row],
            Self::R27 => vec![ResourceRow::R27],
            Self::R28 => vec![ResourceRow::R28],
            Self::NoRow => Vec::new(),
        }
    }
}

/// Every `(point, mode)` and the semantics the packet gives it: the rows
/// the residue sits at, the artifact, and the tabled recovery.
///
/// Total over the whole product, not only the pairs
/// [`SubEffectPoint::modes`] admits, because
/// [`SubEffectPoint::resume_action`] is.
const POINT_ORACLE: &[(
    SubEffectPoint,
    InjectionMode,
    OracleRows,
    ResidueArtifact,
    ResumeAction,
)] = &[
    (
        SubEffectPoint::IdUnread,
        InjectionMode::Kill,
        OracleRows::R27,
        ResidueArtifact::IdNotRecorded,
        ResumeAction::ResumeUnperformed,
    ),
    (
        SubEffectPoint::IdUnread,
        InjectionMode::ErrorReturn,
        OracleRows::R27,
        ResidueArtifact::IdNotRecorded,
        ResumeAction::ResumeUnperformed,
    ),
    (
        SubEffectPoint::Written,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedBytes,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedBytes,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::WrittenFull,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedLine,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedLine,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::Synced,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::SyncedLine,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::SyncedLine,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::Create,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::LogCreated,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Create,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::LogCreated,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::TruncateTornTail,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::TornTailTruncated,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::TruncateTornTail,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::TornTailTruncated,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::SyncPrefix,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::PrefixPossiblyNonDurable,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::SyncPrefix,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::PrefixPossiblyNonDurable,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoProcessSpawned,
        ResumeAction::RefuseUnspawned,
    ),
    (
        SubEffectPoint::CreatedSuspended,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::CreatedSuspended,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::PrivateJobAssigned,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::PrivateJobAssigned,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::Resumed,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::Resumed,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::ReaperStarted,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::ReaperStarted,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::PreExecPgidAndRegister,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::PreExecPgidAndRegister,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Exec,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Exec,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Registered,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Registered,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
];

#[test]
fn the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says() {
    // The class this test is against, not the three symptoms of it: before
    // the typed authority, `expected_rows` answered `vec![self.row()]` for
    // the after phase and every point of every site, `expected_residue.detail`
    // was read by nothing at all, and `resume_action` had to be non-blank
    // and, for two phases out of five, equal to another entry's string.
    // Three fields, one of them partly wrong and two of them unchecked, and
    // no per-site statement anywhere the compiler could see.
    //
    // So: every site, every phase, against a table written by name.

    // (1) The after-phase oracle is total over the inventory and agrees
    //     with the enums. Totality first: an oracle that silently omitted
    //     a site would let production answer for it unchallenged.
    let inventory: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .map(|site| site.name())
        .collect();
    let oracle: BTreeMap<&str, AfterEffect> = AFTER_EFFECT_ORACLE.iter().copied().collect();
    assert_eq!(
        oracle.len(),
        AFTER_EFFECT_ORACLE.len(),
        "the oracle names a site twice"
    );
    assert_eq!(
        oracle
            .keys()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<String>>(),
        inventory,
        "the oracle and the enums disagree about what the inventory is"
    );
    assert_eq!(oracle.len(), INVENTORY_SIZE);
    for site in EffectSiteId::all() {
        assert_eq!(
            site.after_effect(),
            oracle
                .get(site.name().as_str())
                .copied()
                .expect("the oracle is total over the inventory, asserted above"),
            "{site}'s after phase"
        );
    }

    // (1b) The before-phase oracle, the same way and to the same standard.
    let before_oracle: BTreeMap<&str, BeforeState> = BEFORE_STATE_ORACLE.iter().copied().collect();
    assert_eq!(
        before_oracle.len(),
        BEFORE_STATE_ORACLE.len(),
        "the before-state oracle names a site twice"
    );
    assert_eq!(
        before_oracle
            .keys()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<String>>(),
        inventory,
        "the before-state oracle and the enums disagree about what the inventory is"
    );
    assert_eq!(before_oracle.len(), INVENTORY_SIZE);
    for site in EffectSiteId::all() {
        assert_eq!(
            site.before_state(),
            before_oracle
                .get(site.name().as_str())
                .copied()
                .expect("the oracle is total over the inventory, asserted above"),
            "{site}'s before phase"
        );
    }
    // All three classifications occur, and none is a rounding error: an
    // oracle that said `Absent` for sixty-nine sites would restate the
    // defect and pass, and one that collapsed the two non-empty answers
    // would restate PR3-ST07-014's.
    let count = |state: BeforeState| {
        EffectSiteId::all()
            .into_iter()
            .filter(|site| site.before_state() == state)
            .count()
    };
    let (absent, precursor, present) = (
        count(BeforeState::Absent),
        count(BeforeState::PrecursorDurable),
        count(BeforeState::Present),
    );
    assert_eq!(
        present, 21,
        "the sites whose primitive acts on something already durable"
    );
    assert_eq!(
        precursor, 8,
        "the second halves of the two-step pairs the packet names as pairs"
    );
    assert_eq!(absent, 41);
    assert_eq!(absent + precursor + present, EffectSiteId::all().len());
    // The two non-empty classifications name the same row and must not
    // carry the same words, or the third classification is decoration.
    assert_ne!(
        ResidueArtifact::PrecursorDurable.detail(),
        ResidueArtifact::TargetIntact.detail()
    );
    assert_ne!(
        ResidueArtifact::PrecursorDurable.detail(),
        ResidueArtifact::Nothing.detail()
    );
    // And every site classified `PrecursorDurable` is the second half of a
    // pair whose first half is a site of the same group and the same row,
    // classified `Absent`. A site with no such partner is not a two-step
    // protocol and does not belong here.
    for site in EffectSiteId::all() {
        if site.before_state() != BeforeState::PrecursorDurable {
            continue;
        }
        assert!(
            EffectSiteId::all().into_iter().any(|other| {
                other != site
                    && other.group() == site.group()
                    && other.row() == site.row()
                    && other.before_state() == BeforeState::Absent
                    && other.after_effect() == AfterEffect::Referenced
            }),
            "{site} claims a durable precursor and no site of its group and row makes one"
        );
    }
    // And it is *not* `after_effect` wearing a second name. If it were, a
    // mutation of one table would move the other and no test between them
    // could see it. Two sites separate them in each direction.
    let cas = EffectSiteId::Ref(RefSite::CompareAndSwapIntegration);
    assert_eq!(cas.after_effect(), AfterEffect::Referenced);
    assert_eq!(cas.before_state(), BeforeState::Present);
    let add = EffectSiteId::Worktree(WorktreeSite::Add);
    assert_eq!(add.after_effect(), AfterEffect::Referenced);
    assert_eq!(add.before_state(), BeforeState::PrecursorDurable);
    let intent = EffectSiteId::Worktree(WorktreeSite::WriteIntent);
    assert_eq!(intent.after_effect(), AfterEffect::Referenced);
    assert_eq!(intent.before_state(), BeforeState::Absent);
    let verify = EffectSiteId::Worktree(WorktreeSite::Verify);
    assert_eq!(verify.after_effect(), AfterEffect::NoEffect);
    assert_eq!(
        verify.before_state(),
        BeforeState::Absent,
        "a read-only observation performs nothing at either phase"
    );
    for state in [
        BeforeState::Absent,
        BeforeState::PrecursorDurable,
        BeforeState::Present,
    ] {
        assert!(
            EffectSiteId::all().into_iter().any(|site| {
                site.after_effect() == AfterEffect::Referenced && site.before_state() == state
            }),
            "the `Referenced` after-effect class does not reach {state:?}, so one table could \
                 be determining the other"
        );
    }
    // Every class is exercised by some site, so no arm of the enum is
    // asserted only against itself.
    for effect in [
        AfterEffect::NoEffect,
        AfterEffect::Referenced,
        AfterEffect::Unreferenced,
        AfterEffect::Released,
        AfterEffect::Removed,
        AfterEffect::MomentaryHold,
    ] {
        assert!(
            EffectSiteId::all()
                .into_iter()
                .any(|site| site.after_effect() == effect),
            "{effect:?} classifies no site"
        );
    }
    // `NoEffect` is exactly the read-only claim, from the other direction.
    for site in EffectSiteId::all() {
        assert_eq!(
            site.after_effect() == AfterEffect::NoEffect,
            site.is_read_only(),
            "{site}"
        );
    }

    // (2) The point oracle, over the whole (point, mode) product. Two
    //     probe rows, not one: a table that answered `vec![site_row]`
    //     everywhere would satisfy a single-probe check for every point
    //     whose oracle answer happens to be `SiteRow`, and the containment
    //     answers are exactly the ones that must *not* move with the site.
    assert_eq!(
        POINT_ORACLE.len(),
        SubEffectPoint::ALL.len() * InjectionMode::ALL.len(),
        "the point oracle is not total over the product"
    );
    for (point, mode, rows, artifact, action) in POINT_ORACLE.iter().copied() {
        for probe_row in [ResourceRow::R21, ResourceRow::R22] {
            assert_eq!(
                point.residue_rows(probe_row),
                rows.rows(probe_row),
                "{point}'s residue rows at a site whose row is {probe_row}"
            );
        }
        assert_eq!(
            point.residue_artifact(mode),
            artifact,
            "{point}/{mode:?}'s artifact"
        );
        assert_eq!(
            point.resume_action(mode),
            action,
            "{point}/{mode:?}'s resume action"
        );
    }
    // The four answers all occur, so no arm of the oracle is asserted only
    // against itself, and each occurs where the packet puts it.
    let probe_row = ResourceRow::R21;
    let answering = |rows: Vec<ResourceRow>| -> Vec<SubEffectPoint> {
        SubEffectPoint::ALL
            .iter()
            .copied()
            .filter(|point| point.residue_rows(probe_row) == rows)
            .collect()
    };
    assert_eq!(
        answering(vec![ResourceRow::R27]),
        vec![SubEffectPoint::IdUnread],
        "\"IdUnread ... R27 object without a recorded id\""
    );
    // `containment_sub_effects`, Windows: "a coordinator kill after any of
    // these leaves no host process".
    assert_eq!(
        answering(Vec::new()),
        vec![
            SubEffectPoint::AmbientJobJoined,
            SubEffectPoint::CreatedSuspended,
            SubEffectPoint::PrivateJobAssigned,
            SubEffectPoint::Resumed,
        ],
        "the Windows containment points"
    );
    // Unix: "leaves a group the reaper settles while holding R28".
    assert_eq!(
        answering(vec![ResourceRow::R28]),
        vec![
            SubEffectPoint::ReaperStarted,
            SubEffectPoint::PreExecPgidAndRegister,
            SubEffectPoint::Exec,
            SubEffectPoint::Registered,
        ],
        "the Unix containment points"
    );
    assert_eq!(
        answering(vec![probe_row]).len(),
        SubEffectPoint::ALL.len() - 9,
        "the append and open points"
    );
    // The platform half is not an accident of which points were listed:
    // every point that leaves no row is a Windows point and every point
    // that leaves R28 is a Unix one, stated from `platform()`.
    for point in SubEffectPoint::ALL.iter().copied() {
        match point.platform() {
            Platform::Windows => assert!(
                point.residue_rows(probe_row).is_empty(),
                "{point} is a Windows containment point and must leave no row"
            ),
            Platform::Unix => assert_eq!(
                point.residue_rows(probe_row),
                vec![ResourceRow::R28],
                "{point} is a Unix containment point and must leave the reaper's hold"
            ),
            Platform::Any => assert!(
                !point.residue_rows(probe_row).is_empty()
                    && point.residue_rows(probe_row) != vec![ResourceRow::R28],
                "{point}"
            ),
        }
    }
    // R22 is the row for a host-process handle, and no containment point
    // leaves one: that was the shipped answer for all eight of them.
    for point in SubEffectPoint::ALL.iter().copied() {
        if point.platform() == Platform::Any {
            continue;
        }
        assert!(
            !point
                .residue_rows(ResourceRow::R22)
                .contains(&ResourceRow::R22),
            "{point} still claims the R22 handle the dying coordinator does not have"
        );
    }
    assert!(
        SubEffectPoint::ALL
            .iter()
            .any(|point| point.resume_action(InjectionMode::Kill)
                != point.resume_action(InjectionMode::ErrorReturn)),
        "no point's recovery reads the mode, so the mode is not part of the coordinate"
    );

    // (3) The phase-uniform half, over every site — stated once here
    //     because `structure` states it once.
    for site in EffectSiteId::all() {
        let before = site.semantics(EntryPhase::Before);
        match site.before_state() {
            BeforeState::Absent => {
                assert!(before.rows.is_empty(), "{site}");
                assert_eq!(before.artifact, ResidueArtifact::Nothing, "{site}");
            }
            // The two classifications that name the same row and must not
            // carry the same words: the row holds the intent, or it holds
            // the target — and only one of the two is the thing this
            // site's primitive is about to act on.
            BeforeState::PrecursorDurable => {
                assert_eq!(before.rows, vec![site.row()], "{site}");
                assert_eq!(before.artifact, ResidueArtifact::PrecursorDurable, "{site}");
            }
            BeforeState::Present => {
                assert_eq!(before.rows, vec![site.row()], "{site}");
                assert_eq!(before.artifact, ResidueArtifact::TargetIntact, "{site}");
            }
        }
        // The action is the one thing the before phase *is* uniform in,
        // and it has to stay that way: `resumes_as_before` binds two other
        // phases to it.
        assert_eq!(before.action, ResumeAction::ResumeUnperformed, "{site}");

        let none = site.semantics(EntryPhase::NoExecution);
        assert!(none.rows.is_empty(), "{site}");
        assert_eq!(none.artifact, ResidueArtifact::NotReached, "{site}");
        assert_eq!(none.action, ResumeAction::NotExecuted, "{site}");

        let after = site.semantics(EntryPhase::After);
        match site.after_effect() {
            AfterEffect::NoEffect => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::NoEffectPerformed, "{site}");
                assert_eq!(after.action, ResumeAction::RepeatObservation, "{site}");
            }
            AfterEffect::Referenced => {
                assert_eq!(after.rows, vec![site.row()], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Referenced, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::Unreferenced => {
                assert_eq!(after.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Unreferenced, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::Released => {
                assert_eq!(after.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Released, "{site}");
                assert_eq!(after.action, ResumeAction::ReclaimReleased, "{site}");
            }
            AfterEffect::Removed => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Removed, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::MomentaryHold => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::HoldReleased, "{site}");
                assert_eq!(after.action, ResumeAction::RepeatProbe, "{site}");
            }
        }

        for class in site.residue_classes() {
            let phase = EntryPhase::Residue { class: *class };
            let semantics = site.semantics(phase);
            if site.row() == ResourceRow::R27 {
                assert_eq!(semantics.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(
                    semantics.artifact,
                    ResidueArtifact::ObjectsUnreferenced,
                    "{site}"
                );
            } else {
                assert_eq!(semantics.rows, vec![ResourceRow::R27, site.row()], "{site}");
                assert_eq!(
                    semantics.artifact,
                    ResidueArtifact::ObjectsAndAdministrativeResidue,
                    "{site}"
                );
            }
            assert_eq!(semantics.action, ResumeAction::ResumeUnperformed, "{site}");
        }

        for point in site.sub_effects() {
            for mode in InjectionMode::ALL {
                let phase = EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                };
                let semantics = site.semantics(phase);
                assert_eq!(
                    semantics.rows,
                    point.residue_rows(site.row()),
                    "{site}/{phase}"
                );
                assert_eq!(
                    semantics.artifact,
                    point.residue_artifact(*mode),
                    "{site}/{phase}"
                );
                assert_eq!(
                    semantics.action,
                    point.resume_action(*mode),
                    "{site}/{phase}"
                );
            }
        }
    }

    // (4) `resumes_as_before` is the authority's own answer and not a
    //     second opinion beside it: for every phase but the before phase
    //     itself, the phase is bound to the before-phase action exactly
    //     when the authority tables that action for it.
    for site in EffectSiteId::all() {
        let before = site.semantics(EntryPhase::Before).action;
        let mut phases = vec![EntryPhase::After, EntryPhase::NoExecution];
        for class in site.residue_classes() {
            phases.push(EntryPhase::Residue { class: *class });
        }
        for point in site.sub_effects() {
            for mode in InjectionMode::ALL {
                phases.push(EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                });
            }
        }
        for phase in phases {
            assert_eq!(
                phase.resumes_as_before(),
                site.semantics(phase).action == before,
                "{site}/{phase}"
            );
        }
    }

    // (5) The words are distinguishable. Validation is by string equality,
    //     so two artifacts or two actions sharing a phrase would be one
    //     claim wearing two names, and a blank one would be no claim.
    let details: BTreeSet<&str> = ResidueArtifact::ALL
        .iter()
        .map(|artifact| artifact.detail())
        .collect();
    assert_eq!(details.len(), ResidueArtifact::ALL.len());
    assert!(details.iter().all(|detail| !detail.trim().is_empty()));
    let actions: BTreeSet<&str> = ResumeAction::ALL
        .iter()
        .map(|action| action.text())
        .collect();
    assert_eq!(actions.len(), ResumeAction::ALL.len());
    assert!(actions.iter().all(|action| !action.trim().is_empty()));
    // And `ALL` is every variant of each, checked by a match rather than a
    // count that a new variant would leave behind.
    for artifact in ResidueArtifact::ALL {
        match artifact {
            ResidueArtifact::Nothing
            | ResidueArtifact::TargetIntact
            | ResidueArtifact::PrecursorDurable
            | ResidueArtifact::NotReached
            | ResidueArtifact::NoEffectPerformed
            | ResidueArtifact::Referenced
            | ResidueArtifact::Unreferenced
            | ResidueArtifact::Released
            | ResidueArtifact::Removed
            | ResidueArtifact::IdNotRecorded
            | ResidueArtifact::ObjectsUnreferenced
            | ResidueArtifact::ObjectsAndAdministrativeResidue
            | ResidueArtifact::UnsyncedBytes
            | ResidueArtifact::UnsyncedLine
            | ResidueArtifact::SyncedLine
            | ResidueArtifact::LogCreated
            | ResidueArtifact::TornTailTruncated
            | ResidueArtifact::PrefixPossiblyNonDurable
            | ResidueArtifact::NoHostProcess
            | ResidueArtifact::NoProcessSpawned
            | ResidueArtifact::ReaperHeldGroup
            | ResidueArtifact::HoldReleased => {}
        }
    }
    assert_eq!(
        ResidueArtifact::ALL
            .iter()
            .copied()
            .collect::<BTreeSet<ResidueArtifact>>()
            .len(),
        ResidueArtifact::ALL.len()
    );
    for action in ResumeAction::ALL {
        match action {
            ResumeAction::ResumeUnperformed
            | ResumeAction::NotExecuted
            | ResumeAction::AdoptPerformed
            | ResumeAction::ReclaimReleased
            | ResumeAction::RepeatObservation
            | ResumeAction::AppendErrorProtocol
            | ResumeAction::NextOpenConverges
            | ResumeAction::RefuseResumably
            | ResumeAction::AmbientHandleTerminates
            | ResumeAction::ReaperSettlesGroup
            | ResumeAction::RefuseUnspawned
            | ResumeAction::RepeatProbe => {}
        }
    }
    assert_eq!(
        ResumeAction::ALL
            .iter()
            .copied()
            .collect::<BTreeSet<ResumeAction>>()
            .len(),
        ResumeAction::ALL.len()
    );
}

#[test]
fn the_format_reads_the_detail_and_the_action_of_every_claimed_coordinate() {
    // Exhaustiveness of the *check*, not only of the table: for every
    // claimed site and every phase that site admits, a wrong detail and a
    // wrong action are each refused. A typed authority nothing consults at
    // some coordinate is the same gap in a nicer shape.
    let mut coordinates = 0;
    for site in EffectSiteId::claimed() {
        let mut phases = vec![EntryPhase::Before, EntryPhase::After];
        if site.skipped_on_fast_path() {
            phases.push(EntryPhase::NoExecution);
        }
        for class in site.residue_classes() {
            phases.push(EntryPhase::Residue { class: *class });
        }
        for point in site.sub_effects() {
            for mode in point.modes() {
                phases.push(EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                });
            }
        }
        for phase in phases {
            let semantics = site.semantics(phase);
            let sound = RegistryEntry {
                site,
                phase,
                order: if phase == EntryPhase::NoExecution {
                    None
                } else {
                    only_order(site)
                },
                fault_row: site.fault_row(),
                expected_residue: ExpectedResidue {
                    rows: semantics.rows.clone(),
                    detail: semantics.artifact.detail().to_owned(),
                },
                resume_action: semantics.action.text().to_owned(),
                label: phase.required_label(),
                evidence: match phase {
                    EntryPhase::NoExecution => Evidence::NotExecuted {
                        test: "st07::oracle".to_owned(),
                        passed: true,
                        sequences: vec!["fast/seq-0".to_owned()],
                    },
                    EntryPhase::Residue { .. } => Evidence::RecoveryProven {
                        synthetic: site
                            .residue_elements()
                            .iter()
                            .map(|element| SyntheticRecord {
                                element: *element,
                                constructed: true,
                                classified: ObjectResidue::Internal,
                                recovered: true,
                            })
                            .collect(),
                        sampling: SamplingRecord {
                            n: 7,
                            histogram: ClassHistogram {
                                none: 7,
                                internal: 0,
                                after: 0,
                            },
                            unclassified: 0,
                            recovered: true,
                        },
                    },
                    EntryPhase::Before | EntryPhase::After | EntryPhase::Point { .. } => {
                        Evidence::Executed {
                            test: "st07::oracle".to_owned(),
                            passed: true,
                        }
                    }
                },
            };
            validate_entry(&sound).unwrap_or_else(|error| {
                panic!("{site}/{phase} is not a well-formed coordinate: {error}")
            });

            // The rows, at every coordinate and not only at the handful
            // the witness tests name. `structure`'s three fields are
            // checked by the same sweep or the weakest of them is checked
            // by nobody: before the per-site before-phase authority
            // existed, `rows` was the only one of the three that was read
            // at all, and it still answered one value for seventy sites.
            let mut wrong_rows = sound.clone();
            wrong_rows.expected_residue.rows = if semantics.rows.is_empty() {
                vec![ResourceRow::R27]
            } else {
                Vec::new()
            };
            assert!(
                matches!(
                    validate_entry(&wrong_rows),
                    Err(RegistryError::WrongResidueRows { .. })
                ),
                "{site}/{phase} accepted ledger rows it does not leave"
            );

            let mut wrong_detail = sound.clone();
            wrong_detail.expected_residue.detail = "durable state of some kind".to_owned();
            assert!(
                matches!(
                    validate_entry(&wrong_detail),
                    Err(RegistryError::WrongResidueDetail { .. })
                ),
                "{site}/{phase} accepted a residue description it does not have"
            );

            let mut wrong_action = sound.clone();
            wrong_action.resume_action = "resume somehow".to_owned();
            assert!(
                matches!(
                    validate_entry(&wrong_action),
                    Err(RegistryError::WrongResumeAction { .. })
                ),
                "{site}/{phase} accepted a resume action the matrix does not table"
            );

            coordinates += 1;
        }
    }
    assert!(
        coordinates > 150,
        "the sweep covered {coordinates} coordinates, which is not the inventory"
    );
}

#[test]
fn the_bijection_refuses_a_hand_edited_slice_that_keys_one_coordinate_twice() {
    // `check_bijection` is documented to revalidate a bare slice because a
    // registry.json hand-edited between a gate and a review never went
    // through `insert`. `structure` keys entries by site x phase x order,
    // so two entries at one key are two answers to one question — and
    // `check_evidence` reads whichever it reaches first. Both entries below
    // are individually valid and they disagree about the evidence, which is
    // the case a first-or-last policy decides silently.
    let host = Host::current();
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let mut entries = self_test_registry(host);
    let position = entries
        .iter()
        .position(|entry| entry.site == commit_tree && entry.phase == EntryPhase::After)
        .expect("the fixture carries an after-phase entry");
    let original = entries
        .get(position)
        .cloned()
        .expect("the position the search above returned");
    let mut second = original.clone();
    second.evidence = Evidence::Executed {
        test: "st07::a-different-test".to_owned(),
        passed: false,
    };
    assert_eq!(second.key(), original.key(), "the same key");
    assert_ne!(second, original, "and a different claim");
    validate_entry(&second).expect("individually valid");
    entries.insert(position + 1, second.clone());

    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &entries,
        host,
    );
    assert!(
        failures
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::DuplicateEntry { count: 2, .. })),
        "a slice keying one coordinate twice passed: {failures:#?}"
    );

    // The order the two are written in must not decide the verdict: with
    // the failing entry first, the same duplicate is reported.
    let mut reversed = self_test_registry(host);
    reversed.insert(position, second);
    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &reversed,
        host,
    );
    assert!(
        failures
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::DuplicateEntry { count: 2, .. })),
        "the duplicate was reported only in one written order: {failures:#?}"
    );

    // The constructor refuses it too, so the two paths agree.
    let mut registry = FaultRegistry::new();
    for entry in self_test_registry(host) {
        registry.insert(entry).expect("the fixture inserts");
    }
    let held = registry
        .get(commit_tree, EntryPhase::After, only_order(commit_tree))
        .expect("the after-phase entry")
        .clone();
    assert!(matches!(
        registry.insert(held),
        Err(RegistryError::DuplicateEntry { .. })
    ));
}

#[test]
fn the_sampling_histogram_totals_its_three_counts_and_saturates() {
    // `ClassHistogram::total` is public and this family reads it nowhere:
    // `check_evidence` deliberately sums the three fields itself in `u64`,
    // because a saturating `u32` sum agrees with an `n` of `u32::MAX`
    // whatever the histogram holds — the reproduction the
    // "a histogram whose saturating total equals n" direction carries. That
    // makes the checker's arithmetic its own and leaves this function with no
    // caller here at all, so its own behaviour is stated here.
    assert_eq!(ClassHistogram::default().total(), 0);
    assert_eq!(
        ClassHistogram {
            none: 3,
            internal: 4,
            after: 5,
        }
        .total(),
        12
    );
    // Each field is added, and none is added twice.
    for (histogram, total) in [
        (
            ClassHistogram {
                none: 1,
                internal: 0,
                after: 0,
            },
            1,
        ),
        (
            ClassHistogram {
                none: 0,
                internal: 1,
                after: 0,
            },
            1,
        ),
        (
            ClassHistogram {
                none: 0,
                internal: 0,
                after: 1,
            },
            1,
        ),
    ] {
        assert_eq!(histogram.total(), total, "{histogram:?}");
    }
    // Exact, not saturating: `total` sums three `u32`s in `u64`, so the
    // boundary case that a `u32` sum answered as `u32::MAX` (wrong by one) is
    // answered correctly. Pinned here so a return to a narrower sum fails.
    let saturated = ClassHistogram {
        none: u32::MAX,
        internal: 1,
        after: 0,
    };
    assert_eq!(saturated.total(), u64::from(u32::MAX) + 1);
    assert_eq!(
        u64::from(saturated.none) + u64::from(saturated.internal) + u64::from(saturated.after),
        u64::from(u32::MAX) + 1,
        "the sum that does not saturate is the one the bijection makes"
    );
}

#[test]
fn the_format_refuses_an_unnamed_test_and_a_duplicate_key() {
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    for blank in ["", "   ", "\t\n"] {
        let mut entry = hook_entry(site, EntryPhase::Before);
        entry.evidence = Evidence::Executed {
            test: blank.to_owned(),
            passed: true,
        };
        assert!(matches!(
            FaultRegistry::new().insert(entry).expect_err("unnamed"),
            RegistryError::UnnamedTest { .. }
        ));
    }
    let mut registry = FaultRegistry::new();
    registry
        .insert(hook_entry(site, EntryPhase::Before))
        .expect("the first");
    let error = registry
        .insert(hook_entry(site, EntryPhase::Before))
        .expect_err("the second");
    assert!(
        matches!(error, RegistryError::DuplicateEntry { .. }),
        "{error}"
    );
    assert_eq!(registry.len(), 1, "a refused entry is not stored");

    // A different phase of the same site, and the same phase of a
    // different site, are different keys.
    registry
        .insert(hook_entry(site, EntryPhase::After))
        .expect("a different phase");
    registry
        .insert(hook_entry(
            EffectSiteId::Event(EventSite::Append),
            EntryPhase::Before,
        ))
        .expect("a different site");
    assert_eq!(registry.len(), 3);
    assert!(registry.get(site, EntryPhase::Before, None).is_some());
    assert!(registry.get(site, EntryPhase::NoExecution, None).is_none());
    assert!(!registry.is_empty());
}
