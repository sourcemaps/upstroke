use super::*;

#[test]
fn exactly_one_fast_path_record_is_required_and_a_second_is_refused() {
    // "Exactly one valid record", from both sides. The missing direction is
    // above; this is the duplicate direction, which matters because a
    // checker that accepted two would read whichever it reached first and
    // report one of two disagreeing claims.
    let host = Host::current();
    let inventory = self_test_inventory();
    let harness = self_test_harness(host);
    let entries = self_test_registry(host);
    let site = EffectSiteId::Worktree(WorktreeSite::AddStaging);

    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.site == site && entry.phase == EntryPhase::NoExecution)
            .count(),
        1
    );
    // The constructor refuses the second at the same key...
    let mut registry = FaultRegistry::new();
    for entry in &entries {
        registry
            .insert(entry.clone())
            .expect("the fixture is sound");
    }
    assert!(registry.insert(no_execution_entry(site)).is_err());
    // ...and so does the bare-slice path a hand-edited registry.json takes.
    let mut doubled = entries.clone();
    doubled.push(no_execution_entry(site));
    let failures = check_bijection(&inventory, &harness, &doubled, host);
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::DuplicateEntry { site: named, phase, .. }
                if *named == site && *phase == EntryPhase::NoExecution
        )),
        "{failures:#?}"
    );
}

#[test]
fn a_destructive_sites_before_entry_names_the_target_it_is_about_to_destroy() {
    // PR3-ST07-011, as the inversion it actually was rather than as a table
    // difference.
    //
    // `transaction_fault_matrix[T-SCRUB]` is live and binding, and its
    // boundary is "task_candidate_created appended; worktree, its intent,
    // or snapshots not yet removed". So the packet-correct registry entry
    // for `Worktree.Remove`'s before hook carries `[R9]`. Under the shipped
    // authority — `EntryPhase::Before => rows: Vec::new()` for every site —
    // `validate_entry` *refused* that entry with `WrongResidueRows` and
    // *accepted* an entry claiming the worktree was already gone. Both
    // directions are asserted here, because either one alone is satisfied
    // by a table that simply says something different.
    let scrub = EffectSiteId::Worktree(WorktreeSite::Remove);
    let sound = hook_entry(scrub, EntryPhase::Before);
    assert_eq!(
        sound.expected_residue.rows,
        vec![ResourceRow::R9],
        "the fixture writes the site's own semantics, which is what the packet says"
    );
    validate_entry(&sound).expect("a packet-correct before entry must be accepted");

    let mut empty = sound.clone();
    empty.expected_residue.rows = Vec::new();
    assert!(
        matches!(
            validate_entry(&empty),
            Err(RegistryError::WrongResidueRows { .. })
        ),
        "an entry claiming the worktree is already gone before its removal was accepted"
    );
    // The detail moves with the rows, so a mutation that changed only one
    // of the two cannot pass by leaving the other alone.
    let mut wrong_detail = sound.clone();
    wrong_detail.expected_residue.detail = ResidueArtifact::Nothing.detail().to_owned();
    assert!(matches!(
        validate_entry(&wrong_detail),
        Err(RegistryError::WrongResidueDetail { .. })
    ));

    // The mirror: a one-step creation's before entry is empty, and naming
    // its row is refused. Without this, an authority that answered
    // `[row()]` for every before phase would pass the assertions above.
    // `Worktree.WriteIntent` is the mirror rather than `Worktree.Add`,
    // which is not a one-step creation — see the third case below.
    let intent = EffectSiteId::Worktree(WorktreeSite::WriteIntent);
    let sound_intent = hook_entry(intent, EntryPhase::Before);
    assert!(sound_intent.expected_residue.rows.is_empty());
    validate_entry(&sound_intent).expect("a creation's before phase names no row");
    let mut invented = sound_intent.clone();
    invented.expected_residue.rows = vec![ResourceRow::R9];
    assert!(matches!(
        validate_entry(&invented),
        Err(RegistryError::WrongResidueRows { .. })
    ));
    // The two sites share a row and a group and differ only in the
    // authority, which is what makes this a per-site claim.
    assert_eq!(scrub.row(), intent.row());
    assert_eq!(scrub.group(), intent.group());

    // PR3-ST07-014, and the third answer the row alone cannot give.
    // `transaction_fault_matrix[T-DISPATCH]`'s boundary is "worktree
    // **intent** or worktree not yet created", its resume is "recreate it
    // (**intent then add**)", and R9 is "Task worktree **+ its durable
    // synced intent**". So a kill at `Worktree.Add`'s before hook leaves
    // R9 holding that intent — and the predecessor answered `[]` here,
    // refusing the packet-correct entry and accepting one that said a
    // durable synced intent was not there.
    //
    // All three directions, because any two of them are satisfied by a
    // table that merely says something different: the rows accepted, the
    // empty rows refused, and the *other* non-empty answer's words —
    // `Worktree.Remove`'s, over the identical row — refused too. That last
    // one is what stops `PrecursorDurable` from being `Present` under
    // another name: an add whose entry claimed the worktree was present
    // and unchanged would be as false as one claiming nothing was there.
    let add = EffectSiteId::Worktree(WorktreeSite::Add);
    assert_eq!(add.row(), scrub.row());
    assert_eq!(add.group(), scrub.group());
    let sound_add = hook_entry(add, EntryPhase::Before);
    assert_eq!(sound_add.expected_residue.rows, vec![ResourceRow::R9]);
    assert_eq!(
        sound_add.expected_residue.detail,
        ResidueArtifact::PrecursorDurable.detail()
    );
    validate_entry(&sound_add).expect("the intent an add follows is durable and R9 holds it");

    let mut denied = sound_add.clone();
    denied.expected_residue.rows = Vec::new();
    denied.expected_residue.detail = ResidueArtifact::Nothing.detail().to_owned();
    assert!(
        matches!(
            validate_entry(&denied),
            Err(RegistryError::WrongResidueRows { .. })
        ),
        "an entry claiming the synced intent is not there before the add was accepted"
    );

    let mut as_if_intact = sound_add.clone();
    as_if_intact.expected_residue.detail = ResidueArtifact::TargetIntact.detail().to_owned();
    assert!(
        matches!(
            validate_entry(&as_if_intact),
            Err(RegistryError::WrongResidueDetail { .. })
        ),
        "an add's before entry claimed the worktree it is about to create is already intact"
    );
    // ...and the same words in the other direction, over the same row: the
    // removal may not borrow the add's.
    let mut as_if_precursor = sound.clone();
    as_if_precursor.expected_residue.detail = ResidueArtifact::PrecursorDurable.detail().to_owned();
    assert!(matches!(
        validate_entry(&as_if_precursor),
        Err(RegistryError::WrongResidueDetail { .. })
    ));

    // And the containment half, through the format rather than through the
    // table: a `Process.Spawn` kill at a Unix point that claimed the R22
    // handle — the shipped answer — is refused, and the R28 hold its own
    // detail names is accepted.
    let spawn = EffectSiteId::Process(ProcessSite::Spawn);
    for (point, packet_rows) in [
        (SubEffectPoint::ReaperStarted, vec![ResourceRow::R28]),
        (SubEffectPoint::Registered, vec![ResourceRow::R28]),
        (SubEffectPoint::CreatedSuspended, Vec::new()),
        (SubEffectPoint::Resumed, Vec::new()),
    ] {
        let phase = EntryPhase::Point {
            point,
            mode: InjectionMode::Kill,
        };
        let sound = hook_entry(spawn, phase);
        assert_eq!(sound.expected_residue.rows, packet_rows, "{point}");
        validate_entry(&sound).unwrap_or_else(|e| panic!("{point}: {e}"));
        let mut r22 = sound.clone();
        r22.expected_residue.rows = vec![ResourceRow::R22];
        assert!(
            matches!(
                validate_entry(&r22),
                Err(RegistryError::WrongResidueRows { .. })
            ),
            "{point} still accepts the host-process handle its own detail denies"
        );
    }
}

#[test]
fn the_harness_counts_what_the_funnel_told_it_and_answers_what_is_armed() {
    // The domain two tests below sweep. An empty `PHASES` would make each of
    // those loops vacuous and every assertion inside them unreachable, so the
    // slice is pinned where it is read rather than assumed.
    assert_eq!(
        HookPhase::PHASES,
        &[HookPhase::Before, HookPhase::After],
        "the hook phases are the two the funnel calls"
    );

    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let written = |mode| HookPhase::Point {
        point: SubEffectPoint::Written,
        mode,
    };
    let mut harness = HookHarness::new();

    // Unarmed: every phase proceeds. The two hook phases are reachability
    // and are counted; a point that fired nothing is *reached* and is not
    // coverage. `completeness_rule` asks for each mode "observed executed",
    // and a funnel walking past an unarmed point executed no mode.
    assert_eq!(harness.hook(site, HookPhase::Before), Injection::Proceed);
    assert_eq!(harness.hook(site, HookPhase::Before), Injection::Proceed);
    assert_eq!(
        harness.hook(site, written(InjectionMode::Kill)),
        Injection::Proceed
    );
    assert_eq!(harness.count(site, HookPhase::Before), 2);
    assert_eq!(harness.count(site, HookPhase::After), 0);
    assert_eq!(
        harness.count(site, written(InjectionMode::Kill)),
        0,
        "an unarmed point recorded a mode as executed"
    );
    assert!(
        !harness.observed(site, written(InjectionMode::Kill)),
        "an unarmed point reported coverage of its mode"
    );
    assert!(
        harness.reached_point(site, SubEffectPoint::Written, InjectionMode::Kill),
        "the funnel reached the point and the harness did not record that it had"
    );
    assert_eq!(harness.executions(), 2);

    // Armed: the injection is the mode that was armed, and only for the
    // exact (site, point, mode) triple — and *that* is the execution the
    // bijection reads.
    harness
        .arm(site, SubEffectPoint::Written, InjectionMode::Kill)
        .expect("armable");
    assert_eq!(
        harness.hook(site, written(InjectionMode::Kill)),
        Injection::Kill
    );
    assert_eq!(harness.count(site, written(InjectionMode::Kill)), 1);
    assert_eq!(
        harness.hook(site, written(InjectionMode::ErrorReturn)),
        Injection::Proceed,
        "arming kill must not arm error-return"
    );
    assert_eq!(
        harness.count(site, written(InjectionMode::ErrorReturn)),
        0,
        "arming one mode reported coverage of the other"
    );
    harness
        .arm(site, SubEffectPoint::Synced, InjectionMode::ErrorReturn)
        .expect("armable");
    assert_eq!(
        harness.hook(
            site,
            HookPhase::Point {
                point: SubEffectPoint::Synced,
                mode: InjectionMode::ErrorReturn
            }
        ),
        Injection::Error
    );
    assert_eq!(
        harness.count(
            site,
            HookPhase::Point {
                point: SubEffectPoint::Synced,
                mode: InjectionMode::ErrorReturn
            }
        ),
        1
    );
    // A different site's identical point is not armed, and not covered.
    let other = EffectSiteId::Event(EventSite::Append);
    assert_eq!(
        harness.hook(other, written(InjectionMode::Kill)),
        Injection::Proceed,
        "arming one site must not arm another"
    );
    assert_eq!(harness.count(other, written(InjectionMode::Kill)), 0);
    assert!(harness.reached_point(other, SubEffectPoint::Written, InjectionMode::Kill));
    // A hook phase never injects, whatever is armed.
    assert_eq!(harness.hook(site, HookPhase::After), Injection::Proceed);
    // Disarming keeps what was seen and stops what would be injected —
    // and a call after disarming adds reachability, not coverage.
    harness.disarm();
    assert_eq!(
        harness.hook(site, written(InjectionMode::Kill)),
        Injection::Proceed
    );
    assert!(harness.observed(site, HookPhase::After));
    assert_eq!(
        harness.count(site, written(InjectionMode::Kill)),
        1,
        "a disarmed point went on counting the mode it no longer injects"
    );
}

#[test]
fn an_unarmed_harness_substantiates_no_mode_however_far_the_funnels_run() {
    // The withheld mutation this is against, stated: "increment coverage
    // before checking whether the injector is enabled or matches the
    // reached coordinate, then inject nothing". A suite whose funnels all
    // run but whose injector is never armed — a mistargeted arming, a
    // harness reset, a feature flag off — would report every mode of every
    // point covered, which is the empty-coverage failure one level up from
    // the one §7 already guards.
    let host = Host::current();
    let mut harness = HookHarness::new();
    let mut points = 0;
    for site in self_test_inventory() {
        if !site.scope().is_claimed() {
            continue;
        }
        harness.hook(site, HookPhase::Before);
        for point in site.sub_effects() {
            if !point.platform().required_on(host) {
                continue;
            }
            for mode in point.modes() {
                // Reached, deliberately unarmed.
                assert_eq!(
                    harness.hook(
                        site,
                        HookPhase::Point {
                            point: *point,
                            mode: *mode
                        }
                    ),
                    Injection::Proceed
                );
                points += 1;
            }
        }
        harness.hook(site, HookPhase::After);
    }
    assert!(points > 5, "the sweep was not vacuous: {points}");

    // Every point was reached and no mode was executed.
    for observation in harness.reached() {
        assert!(matches!(observation.phase, HookPhase::Point { .. }));
    }
    assert_eq!(harness.reached().len(), points);
    assert!(
        harness
            .coverage()
            .iter()
            .all(|seen| matches!(seen.phase, HookPhase::Before | HookPhase::After)),
        "an unarmed run reported an injected mode: {:?}",
        harness.coverage()
    );

    // And the bijection says so, rather than passing on the strength of a
    // full-looking coverage report.
    let failures = check_bijection(
        &self_test_inventory(),
        &harness,
        &self_test_registry(host),
        host,
    );
    let unobserved: Vec<&BijectionFailure> = failures
        .iter()
        .filter(|failure| matches!(failure, BijectionFailure::Unobserved { .. }))
        .collect();
    assert_eq!(
        unobserved.len(),
        points,
        "an unarmed harness substantiated {} of {points} mode(s): {failures:#?}",
        points - unobserved.len()
    );
}

#[test]
fn a_site_a_funnel_only_reached_is_touched_and_covers_nothing() {
    // `HookHarness::touched` answers over *both* records — what executed and
    // what a funnel merely walked past — and only the first half was ever
    // exercised. Every call in this suite is made after `drive`, which hooks
    // both phases, so the reached half could be deleted and nothing would
    // say so; `touched` is what
    // `the_framework_self_test_round_trips_through_enums_harness_and_registry`
    // uses to show that the three fast-path sites have coverage at all.
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let other = EffectSiteId::Event(EventSite::Append);
    let phase = HookPhase::Point {
        point: SubEffectPoint::Written,
        mode: InjectionMode::Kill,
    };

    let mut harness = HookHarness::new();
    assert!(!harness.touched(site));
    // Reached, deliberately unarmed: nothing is injected and nothing is
    // coverage.
    assert_eq!(harness.hook(site, phase), Injection::Proceed);
    assert!(harness.coverage().is_empty(), "{:?}", harness.coverage());
    assert_eq!(harness.executions(), 0);
    assert!(!harness.observed(site, phase));
    assert_eq!(harness.count(site, phase), 0);
    assert!(harness.reached_point(site, SubEffectPoint::Written, InjectionMode::Kill));
    // ...and the funnel was still there, which is the question `touched`
    // answers and the only record that can answer it here.
    assert!(
        harness.touched(site),
        "a site whose funnel reached a point was reported untouched"
    );
    assert!(!harness.touched(other), "a site no funnel reached");
}

#[test]
fn a_fast_sequence_is_exercised_by_any_hook_the_harness_records_in_it() {
    // `DESIGN.md` §26: "a sequence is exercised only by what the harness
    // observed inside it: the harness records a hook of some site while
    // recording that sequence. This observation is the marker." *A hook*, and
    // not an injected one: `HookHarness::hook` records the site into the open
    // sequence before it decides whether anything fires, so a funnel that
    // walks past an unarmed point inside a fast integration has exercised it.
    // Every fast sequence this suite builds is driven through `drive`, which
    // hooks `Before` first, so the marker was only ever set by a hook phase
    // and a checker that ignored unarmed points would pass.
    let host = Host::current();
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let mut harness = HookHarness::new();

    harness.begin_fast_sequence("fast/only-reached");
    assert_eq!(
        harness.hook(
            site,
            HookPhase::Point {
                point: SubEffectPoint::Written,
                mode: InjectionMode::Kill,
            }
        ),
        Injection::Proceed,
        "the point is unarmed, so nothing is injected and nothing is coverage"
    );
    harness.end_fast_sequence();
    assert!(harness.coverage().is_empty(), "{:?}", harness.coverage());

    // The lookup `check_bijection` reads to tell an invented sequence name
    // from an exercised one.
    let sequence = harness
        .fast_sequence("fast/only-reached")
        .expect("the sequence the suite began");
    assert_eq!(sequence.name(), "fast/only-reached");
    assert_eq!(sequence.touched(), [site]);
    assert!(sequence.ran(site));
    assert!(!sequence.ran(EffectSiteId::Event(EventSite::Append)));
    assert!(
        harness.fast_sequence("fast/never-begun").is_none(),
        "a name the suite never began is not a sequence"
    );

    // And the check agrees: this trace is not the empty one.
    assert_eq!(
        check_bijection(&[], &harness, &[], host),
        [],
        "a sequence the harness recorded a hook in was reported empty"
    );
    // The contrast, so the assertion above is not passing because nothing is
    // checked: the same harness with a second sequence nothing was hooked in.
    harness.begin_fast_sequence("fast/hollow");
    harness.end_fast_sequence();
    assert_eq!(
        check_bijection(&[], &harness, &[], host),
        [BijectionFailure::EmptyFastSequence {
            sequence: "fast/hollow".to_owned(),
        }]
    );
}

#[test]
fn the_harness_refuses_to_arm_a_point_or_mode_the_site_does_not_have() {
    let mut harness = HookHarness::new();
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let append = EffectSiteId::Event(EventSite::AppendFirst);

    // A point the site does not expose.
    let error = harness
        .arm(commit_tree, SubEffectPoint::Written, InjectionMode::Kill)
        .expect_err("CandidateCommitTree exposes only IdUnread");
    assert!(
        matches!(error, HarnessError::NoSuchPoint { ref point, .. } if *point == SubEffectPoint::Written),
        "{error}"
    );
    // A mode the point does not support.
    let error = harness
        .arm(
            commit_tree,
            SubEffectPoint::IdUnread,
            InjectionMode::ErrorReturn,
        )
        .expect_err("IdUnread is kill-only");
    assert!(
        matches!(error, HarnessError::UnsupportedMode { mode, .. } if mode == InjectionMode::ErrorReturn),
        "{error}"
    );
    // A site with no points at all.
    let lock = EffectSiteId::Lock(LockSite::AcquireRun);
    assert!(
        harness
            .arm(lock, SubEffectPoint::Synced, InjectionMode::Kill)
            .is_err()
    );
    // And the legal ones are legal.
    harness
        .arm(commit_tree, SubEffectPoint::IdUnread, InjectionMode::Kill)
        .expect("the one point it has, in the one mode it supports");
    for mode in InjectionMode::ALL {
        harness
            .arm(append, SubEffectPoint::Written, *mode)
            .expect("an append point supports both modes");
    }
    // A refused arming armed nothing and recorded nothing.
    assert!(harness.coverage().is_empty());
}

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
