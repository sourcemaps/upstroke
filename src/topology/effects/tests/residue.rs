use super::*;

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

// -----------------------------------------------------------------------
// The bijection's failure directions
// -----------------------------------------------------------------------

/// A mutilation of the passing self-test state, and the failure it must
/// produce.
struct Direction {
    name: &'static str,
    break_it: fn(&mut HookHarness, &mut Vec<RegistryEntry>),
    expect: fn(&BijectionFailure) -> bool,
}

#[test]
fn the_bijection_fails_on_every_missing_link() {
    // Each direction asserted positively — the checker must *reject*, and
    // reject with the failure that names what went wrong. A test that only
    // showed the checker accepting valid input would pass for a checker
    // that accepted everything.
    let host = Host::current();

    let directions: &[Direction] = &[
        Direction {
            name: "an unobserved before-phase",
            break_it: |harness, _| {
                *harness = HookHarness::new();
                for site in self_test_inventory() {
                    if site.skipped_on_fast_path() || !site.scope().is_claimed() {
                        continue;
                    }
                    if site == EffectSiteId::Event(EventSite::AppendFirst) {
                        // Drive everything but the before phase.
                        for point in site.sub_effects() {
                            for mode in point.modes() {
                                harness.hook(
                                    site,
                                    HookPhase::Point {
                                        point: *point,
                                        mode: *mode,
                                    },
                                );
                            }
                        }
                        harness.hook(site, HookPhase::After);
                    } else {
                        drive(harness, site, Host::current());
                    }
                }
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::Unobserved {
                        phase: HookPhase::Before,
                        ..
                    }
                )
            },
        },
        Direction {
            name: "an unobserved injection mode",
            break_it: |harness, _| {
                *harness = HookHarness::new();
                for site in self_test_inventory() {
                    if site.skipped_on_fast_path() || !site.scope().is_claimed() {
                        continue;
                    }
                    harness.hook(site, HookPhase::Before);
                    for point in site.sub_effects() {
                        if !point.platform().required_on(Host::current()) {
                            continue;
                        }
                        for mode in point.modes() {
                            // Every point in every mode but one: the
                            // error-return half of a sync.
                            if *point == SubEffectPoint::Synced
                                && *mode == InjectionMode::ErrorReturn
                            {
                                continue;
                            }
                            harness.hook(
                                site,
                                HookPhase::Point {
                                    point: *point,
                                    mode: *mode,
                                },
                            );
                        }
                    }
                    harness.hook(site, HookPhase::After);
                }
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::Unobserved {
                        phase: HookPhase::Point {
                            point: SubEffectPoint::Synced,
                            mode: InjectionMode::ErrorReturn,
                        },
                        ..
                    }
                )
            },
        },
        Direction {
            name: "a missing entry",
            break_it: |_, entries| {
                entries.retain(|entry| {
                    entry.key()
                        != (
                            EffectSiteId::Event(EventSite::AppendFirst),
                            EntryPhase::After,
                            None,
                        )
                });
            },
            expect: |failure| matches!(failure, BijectionFailure::MissingEntry { .. }),
        },
        Direction {
            name: "evidence that did not pass",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::Executed { passed, .. } = &mut entry.evidence {
                        *passed = false;
                        break;
                    }
                }
            },
            expect: |failure| matches!(failure, BijectionFailure::MissingEvidence { .. }),
        },
        Direction {
            name: "a residue element that was never constructed",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence {
                        synthetic
                            .first_mut()
                            .expect("a residue entry lists at least one element")
                            .constructed = false;
                        break;
                    }
                }
            },
            // The three predicates over a synthetic record are three
            // failures and not one, so each direction below is pinned by
            // the failure that names it. Under the one shared
            // `MissingEvidence` these three rows expected the same value
            // and a checker that read `constructed` three times would have
            // satisfied all of them.
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::ResidueElementNotConstructed { .. }
                )
            },
        },
        Direction {
            name: "a residue element that did not recover",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence {
                        synthetic
                            .first_mut()
                            .expect("a residue entry lists at least one element")
                            .recovered = false;
                        break;
                    }
                }
            },
            expect: |failure| {
                matches!(failure, BijectionFailure::ResidueElementNotRecovered { .. })
            },
        },
        Direction {
            name: "a residue element that classified as something else",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence {
                        synthetic
                            .first_mut()
                            .expect("a residue entry lists at least one element")
                            .classified = ObjectResidue::After;
                        break;
                    }
                }
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::ResidueElementMisclassified {
                        classified: ObjectResidue::After,
                        expected: ObjectResidue::Internal,
                        ..
                    }
                )
            },
        },
        Direction {
            name: "an unclassifiable sampled residue",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
                        // Kept summing to N, so this is the unclassifiable
                        // failure and not the accounting one.
                        sampling.histogram.after -= 2;
                        sampling.unclassified = 2;
                        break;
                    }
                }
            },
            expect: |failure| matches!(failure, BijectionFailure::UnclassifiableResidue { .. }),
        },
        Direction {
            name: "a sampling record with no samples",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
                        sampling.n = 0;
                        sampling.histogram = ClassHistogram::default();
                        break;
                    }
                }
            },
            expect: |failure| matches!(failure, BijectionFailure::MissingSampling { .. }),
        },
        Direction {
            name: "a histogram that does not account for the samples",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
                        sampling.histogram.none += 1;
                        break;
                    }
                }
            },
            expect: |failure| matches!(failure, BijectionFailure::SamplingUnaccounted { .. }),
        },
        Direction {
            // The frontier reviewer's reproduction at `ffe26ca`. The check
            // summed with `saturating_add`, and a saturating sum agrees with
            // an `n` of `u32::MAX` whatever the histogram holds, so this
            // record — one sample more than `n` accounts for — produced no
            // `SamplingUnaccounted` and the document passed. `validate_entry`
            // does not read these counts, so the bijection is the only check
            // that can.
            name: "a histogram whose saturating total equals n",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
                        sampling.n = u32::MAX;
                        sampling.histogram = ClassHistogram {
                            none: u32::MAX,
                            internal: 1,
                            after: 0,
                        };
                        sampling.unclassified = 0;
                        sampling.recovered = true;
                        break;
                    }
                }
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::SamplingUnaccounted {
                        n: u32::MAX,
                        counted,
                        ..
                    } if *counted == u64::from(u32::MAX) + 1
                )
            },
        },
        Direction {
            name: "a sampled residue that did not recover",
            break_it: |_, entries| {
                for entry in entries.iter_mut() {
                    if let Evidence::RecoveryProven { sampling, .. } = &mut entry.evidence {
                        sampling.recovered = false;
                        break;
                    }
                }
            },
            expect: |failure| matches!(failure, BijectionFailure::UnrecoveredSampling { .. }),
        },
        Direction {
            // A no-execution record is additional evidence, not a
            // substitute for the ordinary bijection. Drop one of the
            // skipped sites' ordinary entries and the check has to notice,
            // or "it did not run on the fast path" is a way to be excused
            // from coverage entirely.
            name: "a no-execution site missing its ordinary after entry",
            break_it: |_, entries| {
                let cherry = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
                entries.retain(|entry| !(entry.site == cherry && entry.phase == EntryPhase::After));
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::MissingEntry { site, phase, .. }
                        if *site == EffectSiteId::Object(ObjectSite::ProposalCherryPick)
                            && *phase == EntryPhase::After
                )
            },
        },
        Direction {
            // The same claim from the harness side: the record says
            // nothing about what happens off the fast path, so an
            // unobserved hook there is still an unobserved hook.
            name: "a no-execution site whose hooks were never observed",
            break_it: |harness, _| {
                let mut replacement = HookHarness::new();
                for sequence in FAST_SEQUENCES {
                    replacement.begin_fast_sequence(sequence);
                    replacement.end_fast_sequence();
                }
                *harness = replacement;
            },
            expect: |failure| {
                matches!(
                    failure,
                    BijectionFailure::Unobserved { site, .. }
                        if *site == EffectSiteId::Ref(RefSite::PinPrepared)
                )
            },
        },
        Direction {
            name: "an entry for a site outside the inventory",
            break_it: |_, entries| {
                entries.push(hook_entry(
                    EffectSiteId::Lock(LockSite::AcquireRun),
                    EntryPhase::Before,
                ));
            },
            expect: |failure| matches!(failure, BijectionFailure::EntryOutsideInventory { .. }),
        },
        Direction {
            name: "an entry the format would have refused",
            break_it: |_, entries| {
                entries
                    .first_mut()
                    .expect("the self-test registry is not empty")
                    .fault_row = FaultRow::TResume;
            },
            expect: |failure| matches!(failure, BijectionFailure::InvalidEntry { .. }),
        },
    ];

    for direction in directions {
        let mut harness = self_test_harness(host);
        let mut entries = self_test_registry(host);
        (direction.break_it)(&mut harness, &mut entries);
        let failures = check_bijection(&self_test_inventory(), &harness, &entries, host);
        assert!(
            failures.iter().any(direction.expect),
            "`{}` did not produce its failure: {failures:#?}",
            direction.name
        );
    }
    assert_eq!(directions.len(), 16, "every direction above is exercised");

    // The unbroken state passes, so each direction above is the *only*
    // difference between passing and failing.
    assert!(
        check_bijection(
            &self_test_inventory(),
            &self_test_harness(host),
            &self_test_registry(host),
            host
        )
        .is_empty()
    );
}

#[test]
fn residue_element_failures_display_the_wire_spelling_not_the_debug_one() {
    // `SWEEP-RESIDUE-AUTHORITY-001`: these three failures used to write
    // `{element:?}`, the derive's `IndexLock` spelling, while every document
    // the registry serialises spells the same element `index_lock`
    // (`ResidueElement::wire_name`). A reader comparing the two would not
    // know they name one element. Each failure's rendered text has to
    // contain the wire spelling and not the Debug one.
    let element = ResidueElement::IndexLock;
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let phase = EntryPhase::Before;

    let not_constructed = BijectionFailure::ResidueElementNotConstructed {
        site,
        phase,
        element,
    };
    let not_recovered = BijectionFailure::ResidueElementNotRecovered {
        site,
        phase,
        element,
    };
    let misclassified = BijectionFailure::ResidueElementMisclassified {
        site,
        phase,
        element,
        classified: ObjectResidue::After,
        expected: ObjectResidue::Internal,
    };

    for failure in [not_constructed, not_recovered, misclassified] {
        let text = failure.to_string();
        assert!(
            text.contains(element.wire_name()),
            "`{text}` does not contain the wire spelling `{}`",
            element.wire_name()
        );
        assert!(
            !text.contains("IndexLock"),
            "`{text}` still carries the Debug spelling"
        );
    }
}

#[test]
fn a_phase_bound_to_the_before_action_reports_the_before_entry_it_has_none_to_bind_to() {
    // `check_bijection` states the resumes-as-before relation between two
    // entries, and its third arm — there is no before-phase entry to bind to
    // — was unwitnessed. The two arms that are witnessed both have one:
    // `the_format_refuses_residue_and_resume_semantics_the_site_does_not_have`
    // doctors the action and reads `ResumeActionNotBeforeAction`, and the
    // passing fixture is the agreeing case. Delete the before entry and the
    // coverage sweep reports it once on its own account, so the relation's
    // own report is a *count*, not a variant: one per bound phase, plus the
    // sweep's.
    let host = Host::current();
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let entries = self_test_registry(host);
    let bound = entries
        .iter()
        .filter(|entry| entry.site == commit_tree && entry.phase.resumes_as_before())
        .count();
    assert!(
        bound >= 2,
        "the fixture must carry more than one phase bound to the before action: {bound}"
    );

    let stripped: Vec<RegistryEntry> = entries
        .iter()
        .filter(|entry| !(entry.site == commit_tree && entry.phase == EntryPhase::Before))
        .cloned()
        .collect();
    assert_eq!(stripped.len(), entries.len() - 1);
    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &stripped,
        host,
    );
    let reported = failures
        .iter()
        .filter(|failure| {
            matches!(
                failure,
                BijectionFailure::MissingEntry {
                    site,
                    phase: EntryPhase::Before,
                    ..
                } if *site == commit_tree
            )
        })
        .count();
    assert_eq!(
        reported,
        bound + 1,
        "the relation did not report the before entry each bound phase needs: {failures:#?}"
    );

    // The contrast: dropping a phase that is *not* bound to the before action
    // is reported once, by the coverage sweep alone.
    let without_after: Vec<RegistryEntry> = entries
        .iter()
        .filter(|entry| !(entry.site == commit_tree && entry.phase == EntryPhase::After))
        .cloned()
        .collect();
    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &without_after,
        host,
    );
    assert_eq!(
        failures
            .iter()
            .filter(|failure| matches!(
                failure,
                BijectionFailure::MissingEntry {
                    site,
                    phase: EntryPhase::After,
                    ..
                } if *site == commit_tree
            ))
            .count(),
        1,
        "{failures:#?}"
    );
}

#[test]
fn a_fast_sequence_the_harness_observed_nothing_in_is_not_an_exercised_one() {
    // Pass 5 on `da3204f`, finding 1 (P2). `begin_fast_sequence` records a
    // sequence the moment it is called, so a suite that begins and ends every
    // name with no funnel in between had "fast sequences", and a record
    // naming each of them held within all of them vacuously. With ordinary
    // coverage satisfied outside the sequences — which is what keeps
    // `Unobserved` from masking the hole, as it does in the Direction that
    // builds empty sequences — `check_bijection` answered an empty vector for
    // a run in which no exact-base integration happened. The same inference
    // pass 4 removed from the `observed` field, one level up: exercised was
    // being inferred from the map being non-empty.
    let host = Host::current();
    let inventory = self_test_inventory();
    let entries = self_test_registry(host);

    let mut hollow = HookHarness::new();
    for sequence in FAST_SEQUENCES {
        hollow.begin_fast_sequence(sequence);
        hollow.end_fast_sequence();
    }
    for site in &inventory {
        if !site.scope().is_claimed() {
            continue;
        }
        drive(&mut hollow, *site, host);
    }
    assert_eq!(hollow.fast_sequences().len(), FAST_SEQUENCES.len());
    assert!(
        hollow
            .fast_sequences()
            .iter()
            .all(|sequence| sequence.touched().is_empty()),
        "the fixture's sequences must be empty for this test to mean anything"
    );

    let failures = check_bijection(&inventory, &hollow, &entries, host);
    let mut empty: Vec<&str> = failures
        .iter()
        .filter_map(|failure| match failure {
            BijectionFailure::EmptyFastSequence { sequence } => Some(sequence.as_str()),
            _ => None,
        })
        .collect();
    empty.sort_unstable();
    let mut expected: Vec<&str> = FAST_SEQUENCES.to_vec();
    expected.sort_unstable();
    assert_eq!(
        empty, expected,
        "every empty sequence is reported once, by name: {failures:#?}"
    );
    // And nothing else: ordinary coverage, every record and every name are
    // satisfied, so the empty sequences are the only thing wrong with this
    // run — which is exactly why the check used to answer empty.
    assert_eq!(
        failures.len(),
        FAST_SEQUENCES.len(),
        "the hollow run reported something besides its empty sequences: {failures:#?}"
    );
}

#[test]
fn an_empty_inventory_still_checks_fast_traces_without_claiming_they_ended() {
    let host = Host::current();
    let mut harness = HookHarness::new();
    assert!(check_bijection(&[], &harness, &[], host).is_empty());

    // The sequence is still open. EmptyFastSequence says what was observed,
    // and must not claim that end_fast_sequence has been called.
    harness.begin_fast_sequence("fast/open");
    let failure = BijectionFailure::EmptyFastSequence {
        sequence: "fast/open".to_owned(),
    };
    let failures = check_bijection(&[], &harness, &[], host);
    assert_eq!(failures, [failure]);
    assert_eq!(
        failures
            .first()
            .expect("the open empty trace must report its missing observation")
            .to_string(),
        "the fast sequence `fast/open` has no hook observed inside it; a \
         trace the harness saw nothing in is not an exercised fast integration"
    );

    // A hook observation satisfies the trace check even before the sequence
    // closes. With no inventoried sites there is no ordinary coverage to add.
    harness.hook(
        EffectSiteId::Event(EventSite::AppendFirst),
        HookPhase::Before,
    );
    assert!(check_bijection(&[], &harness, &[], host).is_empty());
    harness.end_fast_sequence();
    assert!(check_bijection(&[], &harness, &[], host).is_empty());

    harness.begin_fast_sequence("fast/closed");
    harness.end_fast_sequence();
    assert_eq!(
        check_bijection(&[], &harness, &[], host),
        [BijectionFailure::EmptyFastSequence {
            sequence: "fast/closed".to_owned(),
        }]
    );
}

#[test]
fn every_failing_residue_element_is_reported_with_its_own_element_and_predicate() {
    // Pass 2 on `2421651`, finding 2: the three element Directions above each
    // break `synthetic[0]` alone and match the variant alone, so a checker
    // that reported the first bad element and stopped — the `break`
    // `SWEEP-BIJECTION-003` removed — or one that reported a constant element,
    // would pass all three. This is the witness those Directions are not:
    // several distinct elements failing at once, in different predicates,
    // one of them in two at once, and the exact set of `(variant, element)`
    // pairs asserted — every one present, nothing else of the family.
    let host = Host::current();
    let cherry = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    let elements = cherry.residue_elements();
    assert_eq!(elements.len(), 7, "the fixture site lists seven elements");
    let residue = EntryPhase::Residue {
        class: ResidueClass::ObjectInternal,
    };

    let mut entries = self_test_registry(host);
    let entry = entries
        .iter_mut()
        .find(|entry| entry.site == cherry && entry.phase == residue)
        .expect("the self-test registry carries the cherry-pick residue entry");
    let Evidence::RecoveryProven { synthetic, .. } = &mut entry.evidence else {
        panic!("a residue entry carries recovery-proven evidence");
    };
    // Four elements broken, in the middle and at the end of the list rather
    // than at index 0, so a checker that only ever reads the first record
    // has nothing to report.
    let mut broken = 0;
    for record in synthetic.iter_mut() {
        match record.element {
            ResidueElement::IndexLock => {
                record.constructed = false;
                broken += 1;
            }
            ResidueElement::MergeHead => {
                record.recovered = false;
                broken += 1;
            }
            ResidueElement::SequencerState => {
                record.classified = ObjectResidue::After;
                broken += 1;
            }
            // Two predicates on one element: both are reported, separately.
            ResidueElement::CherryPickHead => {
                record.constructed = false;
                record.recovered = false;
                broken += 1;
            }
            _ => {}
        }
    }
    assert_eq!(
        broken, 4,
        "the fixture carries the four elements this test breaks"
    );

    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &entries,
        host,
    );
    let mut reported: Vec<(&str, ResidueElement)> = failures
        .iter()
        .filter_map(|failure| match failure {
            BijectionFailure::ResidueElementNotConstructed { site, element, .. }
                if *site == cherry =>
            {
                Some(("not-constructed", *element))
            }
            BijectionFailure::ResidueElementNotRecovered { site, element, .. }
                if *site == cherry =>
            {
                Some(("not-recovered", *element))
            }
            BijectionFailure::ResidueElementMisclassified {
                site,
                element,
                classified,
                expected,
                ..
            } if *site == cherry => {
                assert_eq!(*classified, ObjectResidue::After, "{failures:#?}");
                assert_eq!(*expected, ObjectResidue::Internal, "{failures:#?}");
                Some(("misclassified", *element))
            }
            _ => None,
        })
        .collect();
    reported.sort();
    let mut expected = vec![
        ("not-constructed", ResidueElement::IndexLock),
        ("not-recovered", ResidueElement::MergeHead),
        ("misclassified", ResidueElement::SequencerState),
        ("not-constructed", ResidueElement::CherryPickHead),
        ("not-recovered", ResidueElement::CherryPickHead),
    ];
    expected.sort();
    assert_eq!(
        reported, expected,
        "the report did not name every failing element with its own predicate: {failures:#?}"
    );
    // And nothing else of the family: the three healthy elements and the
    // sampling record produce no residue-element failure.
    assert!(
        !failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::MissingEvidence { site, .. } if *site == cherry
        )),
        "{failures:#?}"
    );
}

#[test]
fn a_never_hit_internal_class_passes_and_an_unclassifiable_one_does_not() {
    // Both directions of `completeness_rule`'s one explicit exemption:
    // "an unclassifiable residue fails; a never-hit Internal class does
    // not fail".
    let host = Host::current();
    let site = EffectSiteId::Object(ObjectSite::CandidateStage);
    let inventory = vec![site];
    let mut harness = HookHarness::new();
    drive(&mut harness, site, host);

    let entries = |n: u32, internal: u32, unclassified: u32| -> Vec<RegistryEntry> {
        let mut registry = FaultRegistry::new();
        for phase in [EntryPhase::Before, EntryPhase::After] {
            registry.insert(hook_entry(site, phase)).expect("hook");
        }
        let mut residue = residue_entry(site, n, internal);
        if unclassified > 0 {
            if let Evidence::RecoveryProven { sampling, .. } = &mut residue.evidence {
                sampling.histogram.after -= unclassified;
                sampling.unclassified = unclassified;
            }
        }
        registry.insert(residue).expect("residue");
        registry.entries().to_vec()
    };

    // Never hit: the histogram's internal count is zero and the check
    // passes. Hitting the internal window is recorded, never required.
    let never_hit = entries(40, 0, 0);
    assert!(never_hit.iter().any(|entry| matches!(
        &entry.evidence,
        Evidence::RecoveryProven { sampling, .. } if sampling.histogram.internal == 0
    )));
    assert!(
        check_bijection(&inventory, &harness, &never_hit, host).is_empty(),
        "a never-hit internal class must not fail"
    );
    // Hit: also passes.
    assert!(check_bijection(&inventory, &harness, &entries(40, 9, 0), host).is_empty());
    // Unclassifiable: fails, and fails by name.
    let failures = check_bijection(&inventory, &harness, &entries(40, 9, 3), host);
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::UnclassifiableResidue { count, .. } if *count == 3
        )),
        "{failures:#?}"
    );
}

#[test]
fn a_legacy_site_carries_no_bijection_requirement_and_a_claimed_one_does() {
    let host = Host::current();
    let legacy = EffectSiteId::Event(EventSite::LegacyAppend);
    let shared = EffectSiteId::Event(EventSite::Append);
    let harness = HookHarness::new();

    // Nothing observed, nothing entered, and the Legacy site is silent.
    assert!(check_bijection(&[legacy], &harness, &[], host).is_empty());
    // The same emptiness for its Shared neighbour is a pile of failures.
    let failures = check_bijection(&[shared], &harness, &[], host);
    assert!(!failures.is_empty(), "a Shared site must carry the claim");
    assert!(
        failures
            .iter()
            .any(|f| matches!(f, BijectionFailure::Unobserved { .. }))
    );
    assert!(
        failures
            .iter()
            .any(|f| matches!(f, BijectionFailure::MissingEntry { .. }))
    );
    // The exemption is by scope, not by group: the two sites differ in
    // nothing else that the checker reads.
    assert_eq!(legacy.group(), shared.group());
    assert_eq!(legacy.row(), shared.row());
    assert_eq!(legacy.fault_row(), shared.fault_row());
    assert_ne!(legacy.scope(), shared.scope());
}

#[test]
fn a_point_is_required_on_its_own_platform_and_not_on_the_other() {
    // ST-07's evidence "executes each point on its platform", both ways: a
    // Unix suite is not asked for the Windows containment steps, and a
    // Windows suite is not asked for the Unix ones — but each is asked for
    // its own.
    let spawn = EffectSiteId::Process(ProcessSite::Spawn);
    for host in Host::ALL.iter().copied() {
        let mut harness = HookHarness::new();
        drive(&mut harness, spawn, host);
        let mut registry = FaultRegistry::new();
        for phase in [EntryPhase::Before, EntryPhase::After] {
            registry.insert(hook_entry(spawn, phase)).expect("hook");
        }
        for point in spawn.sub_effects() {
            if !point.platform().required_on(host) {
                continue;
            }
            for mode in point.modes() {
                registry
                    .insert(hook_entry(
                        spawn,
                        EntryPhase::Point {
                            point: *point,
                            mode: *mode,
                        },
                    ))
                    .expect("point");
            }
        }
        let entries = registry.entries().to_vec();
        assert!(
            check_bijection(&[spawn], &harness, &entries, host).is_empty(),
            "{host}"
        );
        // The other platform's check over the same evidence fails, which is
        // what makes the scoping a scoping rather than a hole.
        let other = host.other();
        let failures = check_bijection(&[spawn], &harness, &entries, other);
        assert!(
            failures
                .iter()
                .any(|f| matches!(f, BijectionFailure::Unobserved { .. })),
            "{host} evidence must not satisfy {other}: {failures:#?}"
        );
    }
    // Four Windows points and four Unix ones, and `Any` points are
    // required on both.
    let windows = spawn
        .sub_effects()
        .iter()
        .filter(|point| point.platform() == Platform::Windows)
        .count();
    let unix = spawn
        .sub_effects()
        .iter()
        .filter(|point| point.platform() == Platform::Unix)
        .count();
    assert_eq!((windows, unix), (4, 4));
    for host in Host::ALL.iter().copied() {
        assert!(SubEffectPoint::Written.platform().required_on(host));
    }
}

#[test]
fn there_is_no_host_on_which_a_containment_point_is_unrequired() {
    // PR3-ST07-013. `required_on` used to take a `Platform` as its host, and
    // its last arm was `(Self::Windows, _) | (Self::Unix, _) => false` — so
    // `Platform::Any`, which means "a point that exists everywhere", read as
    // "a host that is neither platform". `check_bijection(&[spawn], &empty
    // harness, &two entries, Platform::Any)` then returned success with all
    // eight containment points unobserved, unentered and unentried: the
    // strongest claim ST-07 makes about the process funnel, erased by
    // passing an enum variant that is not a machine.
    //
    // The repair is the type: `Host` has two values and no third to pass.
    // This test is the property that fix buys, stated over the whole
    // product so that it cannot be true of one host and vacuous on the
    // other, and so that a later `Host` variant has to break it.
    assert_eq!(Host::ALL.len(), 2, "a host is Windows or it is Unix");
    assert_eq!(
        Host::current(),
        if cfg!(windows) {
            Host::Windows
        } else {
            Host::Unix
        },
        "the default host is the one this build actually runs on"
    );
    assert_ne!(Host::current().other(), Host::current());
    assert_eq!(
        Host::current().platform(),
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Unix
        }
    );
    let spawn = EffectSiteId::Process(ProcessSite::Spawn);

    // (1) Over every host, every point of every site is required on at
    //     least one of them, and every containment point on exactly one.
    for point in SubEffectPoint::ALL {
        let required: Vec<Host> = Host::ALL
            .iter()
            .copied()
            .filter(|host| point.platform().required_on(*host))
            .collect();
        assert!(
            !required.is_empty(),
            "{point} is required on no host at all, so no suite has to execute it"
        );
        match point.platform() {
            Platform::Any => assert_eq!(required.len(), 2, "{point}"),
            Platform::Windows => assert_eq!(required, vec![Host::Windows], "{point}"),
            Platform::Unix => assert_eq!(required, vec![Host::Unix], "{point}"),
        }
    }

    // (2) The failing call, now for both hosts: an empty harness and a
    //     registry carrying only the two hook phases is refused on every
    //     host, and refused *for the containment points* rather than only
    //     for the hooks. Under the old wildcard the `Platform::Any` call
    //     returned an empty vector.
    for host in Host::ALL.iter().copied() {
        let mut harness = HookHarness::new();
        harness.hook(spawn, HookPhase::Before);
        harness.hook(spawn, HookPhase::After);
        let entries = vec![
            hook_entry(spawn, EntryPhase::Before),
            hook_entry(spawn, EntryPhase::After),
        ];
        let failures = check_bijection(&[spawn], &harness, &entries, host);
        let unobserved: Vec<&HookPhase> = failures
            .iter()
            .filter_map(|failure| match failure {
                BijectionFailure::Unobserved { phase, .. } => Some(phase),
                _ => None,
            })
            .collect();
        assert_eq!(
            unobserved.len(),
            match host {
                // AmbientJobJoined supports both modes; the other three
                // Windows points and all four Unix points are kill-only.
                Host::Windows => 5,
                Host::Unix => 4,
            },
            "{host}: {failures:#?}"
        );
        for point in spawn.sub_effects() {
            if !point.platform().required_on(host) {
                continue;
            }
            assert!(
                unobserved.iter().any(|phase| matches!(
                    phase,
                    HookPhase::Point { point: seen, .. } if seen == point
                )),
                "{host} accepted a check in which {point} never executed"
            );
        }
    }
}

#[test]
fn the_bijection_over_the_whole_claimed_inventory_fails_for_this_slice() {
    // Non-vacuity. The check is only as strong as the inventory it is
    // handed, so this slice states plainly what it has *not* covered: run
    // the same check over every Topology and Shared site and it fails,
    // because PR3 builds the frame and PR7-PR10 fill it.
    let host = Host::current();
    let claimed = EffectSiteId::claimed();
    assert!(claimed.len() >= 60, "{}", claimed.len());
    let failures = check_bijection(
        &claimed,
        &self_test_harness(host),
        &self_test_registry(host),
        host,
    );
    assert!(
        failures.len() > 100,
        "a framework whose full inventory nearly passes in PR3 is a framework \
             that is not checking anything: {}",
        failures.len()
    );
    // And it fails for the right reason: sites no funnel exists for yet.
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::Unobserved { site, .. }
                if *site == EffectSiteId::RunDir(RunDirSite::PublishCommitRecord)
        )),
        "{failures:#?}"
    );
}

/// Every JSON pointer in `value` that addresses an object.
fn object_pointers(value: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            out.push(prefix.to_owned());
            for (key, child) in map {
                let escaped = key.replace('~', "~0").replace('/', "~1");
                object_pointers(child, &format!("{prefix}/{escaped}"), out);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                object_pointers(child, &format!("{prefix}/{index}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn every_reachable_object_of_both_wire_forms_refuses_an_unknown_field() {
    // Strictness applied recursively and *proved* recursively: rather than
    // naming the types that carry `deny_unknown_fields`, this walks the
    // serialized documents and injects a key at every object node there
    // is. A type reachable only through a payload — the shape A1's review
    // found unprotected — is a node here like any other.
    let mut checked = 0;

    let inventory = serde_json::to_value(effect_sites()).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&inventory, "", &mut pointers);
    assert!(pointers.len() > 100, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = inventory.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<EffectSiteExport>>(document).is_err(),
            "effect_sites.json accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    // The registry's own document, built to contain every variant that has
    // an object form: all five phases, all three evidence shapes, both
    // orders, and a residue entry with its synthetic and sampling records.
    let mut entries = self_test_registry(Host::current());
    entries.push(hook_entry(
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
    ));
    let shapes: BTreeSet<String> = entries
        .iter()
        .map(|entry| format!("{}", entry.phase))
        .collect();
    assert!(shapes.len() >= 5, "{shapes:?}");
    let registry = serde_json::to_value(&entries).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&registry, "", &mut pointers);
    assert!(pointers.len() > 60, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = registry.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<RegistryEntry>>(document).is_err(),
            "registry.json accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    // The coverage record the harness produces is the third document a
    // gate attaches, and it is walked too.
    let mut harness = HookHarness::new();
    for site in self_test_inventory() {
        if site.skipped_on_fast_path() || !site.scope().is_claimed() {
            continue;
        }
        drive(&mut harness, site, Host::current());
    }
    let coverage = serde_json::to_value(harness.coverage()).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&coverage, "", &mut pointers);
    assert!(pointers.len() > 20, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = coverage.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<Observation>>(document).is_err(),
            "the coverage record accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    assert!(checked > 200, "only {checked} object paths were probed");
}

#[test]
fn the_coverage_record_round_trips_and_names_its_phases() {
    let host = Host::current();
    let harness = self_test_harness(host);
    let json = serde_json::to_string(harness.coverage()).expect("serialize");
    let back: Vec<Observation> = serde_json::from_str(&json).expect("round-trips");
    assert_eq!(back, harness.coverage());
    assert!(json.contains(r#""phase":"before""#), "{json:.300}");
    assert!(json.contains(r#""phase":"after""#));
    assert!(
        json.contains(r#""point":{"point":"sync_prefix","mode":"error_return"}"#),
        "{json}"
    );
    // Nothing in the record can name a residue class: the type has no
    // variant for one, which is the first half of "a residue class is
    // never counted as an executed hook".
    assert!(!json.contains("residue"), "{json}");
    assert!(!json.contains("object_internal"), "{json}");
}
