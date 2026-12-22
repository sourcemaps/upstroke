#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn a_residue_class_entry_with_an_executed_hook_claim_is_refused() {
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

pub(super) fn the_format_admits_exactly_one_evidence_shape_and_label_per_phase_kind() {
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

pub(super) fn the_format_refuses_an_entry_that_disagrees_with_the_site_it_names() {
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

pub(super) fn the_format_refuses_an_incomplete_or_invented_synthetic_record() {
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

pub(super) fn the_bijection_refuses_a_hand_edited_slice_that_keys_one_coordinate_twice() {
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

pub(super) fn the_sampling_histogram_totals_its_three_counts_and_saturates() {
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

pub(super) fn the_format_refuses_an_unnamed_test_and_a_duplicate_key() {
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
