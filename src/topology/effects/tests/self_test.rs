use super::*;

// -----------------------------------------------------------------------
// ST-07: the framework self-test (tests)
// -----------------------------------------------------------------------

#[test]
fn the_framework_self_test_round_trips_through_enums_harness_and_registry() {
    // ST-07's proof test for this slice, in one place: a site set out of
    // the enums, driven through the harness in both injection modes, with
    // a residue-class entry, checked by the bijection.
    //
    // Run for both hosts and not only for [`Host::current`]. The fixture,
    // the harness and the check all take the host as a parameter, so a
    // Linux box can build and check the Windows shape; leaving that to the
    // Windows CI cell is how a self-test acquires a platform it has never
    // been run against.
    for host in Host::ALL.iter().copied() {
        let inventory = self_test_inventory();
        let harness = self_test_harness(host);
        let entries = self_test_registry(host);
        let failures = check_bijection(&inventory, &harness, &entries, host);
        assert!(failures.is_empty(), "{host}: {failures:#?}");
    }

    let host = Host::current();
    let inventory = self_test_inventory();
    let harness = self_test_harness(host);
    let entries = self_test_registry(host);

    let failures = check_bijection(&inventory, &harness, &entries, host);
    assert!(failures.is_empty(), "{failures:#?}");

    // The exercise was real: both injection modes were executed, the
    // kill-only point was executed in kill mode, and the sites a fast
    // sequence skips executed in neither.
    let append = EffectSiteId::Event(EventSite::AppendFirst);
    for mode in InjectionMode::ALL {
        for point in [SubEffectPoint::Written, SubEffectPoint::Synced] {
            assert!(
                harness.observed(append, HookPhase::Point { point, mode: *mode }),
                "{append} {point} {mode:?}"
            );
        }
    }
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    assert!(harness.observed(
        commit_tree,
        HookPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        }
    ));
    assert!(!harness.observed(
        commit_tree,
        HookPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::ErrorReturn,
        }
    ));
    // The three sites a fast publication skips ran on the stale-candidate
    // path and in none of the fast sequences: both halves, because the
    // no-execution record is a claim about the traces and not a claim that
    // the site never runs. A suite that had never driven them would
    // satisfy the second half by having no coverage at all.
    for site in fast_path_skipped() {
        assert!(
            harness.touched(site),
            "{site} was never driven, so its hook phases have no coverage"
        );
        for sequence in harness.fast_sequences() {
            assert!(
                !sequence.ran(site),
                "{site} ran inside the fast sequence {}",
                sequence.name()
            );
        }
        for phase in HookPhase::PHASES {
            assert!(harness.observed(site, *phase), "{site}/{phase}");
        }
    }
    // The Legacy site was never driven and never entered, and the check
    // passed anyway — `scope` says it carries no requirement.
    let legacy = EffectSiteId::Event(EventSite::LegacyAppend);
    assert!(!harness.touched(legacy));
    assert!(!entries.iter().any(|entry| entry.site == legacy));
}

/// The shape of the self-test fixture on one host: how many entries it
/// holds and how many distinct values each field the format reads takes
/// across them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FixtureShape {
    entries: usize,
    order: usize,
    fault_row: usize,
    rows: usize,
    detail: usize,
    resume_action: usize,
    label: usize,
    evidence_kind: usize,
    test_name: usize,
    bound_to_before: usize,
    sampling: usize,
}

/// Measure one host's fixture. Takes the host as a parameter rather than
/// reading [`Host::current`], so the numbers below are checked for both
/// platforms wherever the suite runs.
fn fixture_shape(host: Host) -> FixtureShape {
    let entries = self_test_registry(host);
    let distinct = |mut values: Vec<String>| -> usize {
        values.sort();
        values.dedup();
        values.len()
    };
    FixtureShape {
        entries: entries.len(),
        order: distinct(entries.iter().map(|e| format!("{:?}", e.order)).collect()),
        fault_row: distinct(entries.iter().map(|e| e.fault_row.to_string()).collect()),
        rows: distinct(
            entries
                .iter()
                .map(|e| format!("{:?}", e.expected_residue.rows))
                .collect(),
        ),
        detail: distinct(
            entries
                .iter()
                .map(|e| e.expected_residue.detail.clone())
                .collect(),
        ),
        resume_action: distinct(entries.iter().map(|e| e.resume_action.clone()).collect()),
        label: distinct(entries.iter().map(|e| format!("{:?}", e.label)).collect()),
        evidence_kind: distinct(
            entries
                .iter()
                .map(|e| match &e.evidence {
                    Evidence::Executed { .. } => "executed".to_owned(),
                    Evidence::RecoveryProven { .. } => "recovery".to_owned(),
                    Evidence::NotExecuted { .. } => "not-executed".to_owned(),
                })
                .collect(),
        ),
        test_name: distinct(
            entries
                .iter()
                .filter_map(|e| match &e.evidence {
                    Evidence::Executed { test, .. } | Evidence::NotExecuted { test, .. } => {
                        Some(test.clone())
                    }
                    Evidence::RecoveryProven { .. } => None,
                })
                .collect(),
        ),
        bound_to_before: entries
            .iter()
            .filter(|e| e.phase.resumes_as_before())
            .count(),
        sampling: entries
            .iter()
            .filter(|e| matches!(e.evidence, Evidence::RecoveryProven { .. }))
            .count(),
    }
}

/// What each host's fixture has to look like.
///
/// Two literals, and both asserted on every host. PR3-ST07-013's second
/// half: the predecessor of this test read `Platform::host()` and asserted
/// a single hard-coded total of 39. That total is the *Unix* shape.
/// `Spawn.AmbientJobJoined` supports kill and error-return while the other
/// three Windows containment points and all four Unix ones are kill-only,
/// so a Windows fixture holds one entry more — and CLAUDE.md makes Windows
/// a first-class target whose CI cell runs this very suite. A number
/// measured on one platform and asserted on both is a red matrix cell that
/// the platform which produced it can never see.
///
/// So the shapes are computed for both hosts here, on whichever host is
/// running. A Linux box proves the Windows numbers and a Windows box proves
/// the Unix ones.
const FIXTURE_SHAPES: &[(Host, FixtureShape)] = &[
    (
        Host::Unix,
        FixtureShape {
            entries: 41,
            order: 3,
            fault_row: 6,
            rows: 10,
            detail: 17,
            resume_action: 8,
            label: 2,
            evidence_kind: 3,
            test_name: 37,
            bound_to_before: 5,
            sampling: 4,
        },
    ),
    (
        Host::Windows,
        FixtureShape {
            entries: 42,
            order: 3,
            fault_row: 6,
            rows: 9,
            detail: 18,
            resume_action: 9,
            label: 2,
            evidence_kind: 3,
            test_name: 38,
            bound_to_before: 5,
            sampling: 4,
        },
    ),
];

#[test]
fn the_self_test_fixture_varies_every_field_it_reads() {
    // Counts, not prose. A field with one distinct value across the
    // fixture cannot prove that anything reads that field, so each of
    // these is asserted to take more than one — and the ones that are
    // deliberately constant say so.
    assert_eq!(FIXTURE_SHAPES.len(), Host::ALL.len());
    // The table is a literal, so the message prints what the fixture
    // actually is when the two disagree: a bare `assert_eq!` on a struct of
    // eleven numbers is otherwise a puzzle to re-derive by hand.
    for (host, expected) in FIXTURE_SHAPES.iter().copied() {
        let measured = fixture_shape(host);
        assert_eq!(
            measured, expected,
            "the {host} fixture measured {measured:?}, table says {expected:?}"
        );
    }
    // Every count above is at least two except the ones named here, so a
    // table edited to a pile of ones would not pass by being a table.
    for (host, shape) in FIXTURE_SHAPES.iter().copied() {
        for (name, count) in [
            ("order", shape.order),
            ("fault_row", shape.fault_row),
            ("expected_residue.rows", shape.rows),
            ("expected_residue.detail", shape.detail),
            ("resume_action", shape.resume_action),
            ("label", shape.label),
            ("evidence kind", shape.evidence_kind),
        ] {
            assert!(count >= 2, "{host}: {name} takes {count} distinct values");
        }
    }
    // The two hosts differ in exactly the containment points: one more
    // entry on Windows, one more evidence test name with it, and the same
    // number of everything the platform does not touch.
    let unix = fixture_shape(Host::Unix);
    let windows = fixture_shape(Host::Windows);
    assert_eq!(windows.entries, unix.entries + 1);
    assert_eq!(windows.test_name, unix.test_name + 1);
    assert_eq!(windows.sampling, unix.sampling);
    assert_eq!(windows.bound_to_before, unix.bound_to_before);
    assert_eq!(windows.order, unix.order);
    assert_eq!(windows.fault_row, unix.fault_row);
    // One fewer distinct row-list on Windows, and it is the interesting
    // one: the Unix containment points leave `[R28]`, the Windows ones
    // leave `[]`, and `[]` is already the before phase of every creation.
    // Under the shipped authority both platforms answered `[R22]` and this
    // difference did not exist.
    assert_eq!(windows.rows, unix.rows - 1);

    // Every `BeforeState` answer occurs in the fixture, so each one is
    // carried through the format — `hook_entry`, `validate_entry`,
    // `check_bijection` — rather than only through the table. The two
    // non-empty answers name the *same* row and differ only in the words
    // the format compares, so a fixture holding one of them and not the
    // other could not show that the format tells them apart.
    let classified: BTreeSet<BeforeState> = self_test_inventory()
        .into_iter()
        .map(EffectSiteId::before_state)
        .collect();
    assert_eq!(
        classified,
        BTreeSet::from([
            BeforeState::Absent,
            BeforeState::PrecursorDurable,
            BeforeState::Present,
        ]),
        "the self-test fixture no longer exercises every before-phase answer"
    );
    assert_eq!(
        EffectSiteId::Worktree(WorktreeSite::Remove).before_state(),
        BeforeState::Present
    );
    assert_eq!(
        EffectSiteId::Worktree(WorktreeSite::AddStaging).before_state(),
        BeforeState::PrecursorDurable
    );

    // The rest is host-independent and is asserted on both fixtures.
    for host in Host::ALL.iter().copied() {
        let entries = self_test_registry(host);

        // The entries whose phase `structure` gives "the before-phase
        // action" carry their site's own before-phase action and are not
        // free to vary.
        for entry in entries.iter().filter(|e| e.phase.resumes_as_before()) {
            assert_eq!(
                entry.resume_action,
                entry.site.semantics(EntryPhase::Before).action.text(),
                "{host}: {}/{}",
                entry.site,
                entry.phase
            );
        }

        // Both before-phase classifications occur in the fixture, so the
        // registry the bijection passes on is one that exercises each. The
        // `[R9]` entry is the one the shipped authority refused.
        let before: Vec<&RegistryEntry> = entries
            .iter()
            .filter(|e| e.phase == EntryPhase::Before)
            .collect();
        assert!(
            before
                .iter()
                .any(|e| e.expected_residue.rows == vec![ResourceRow::R9]
                    && e.site == EffectSiteId::Worktree(WorktreeSite::Remove)),
            "{host}: no before-phase entry carries a target that is already durable"
        );
        assert!(
            before.iter().any(|e| e.expected_residue.rows.is_empty()),
            "{host}: no before-phase entry carries an absent target"
        );

        // The residue entries differ in every field a checker reads: the
        // frozen N, the histogram, and whether the internal window was hit.
        let sampling: Vec<SamplingRecord> = entries
            .iter()
            .filter_map(|e| match &e.evidence {
                Evidence::RecoveryProven { sampling, .. } => Some(*sampling),
                _ => None,
            })
            .collect();
        let distinct = |mut values: Vec<String>| -> usize {
            values.sort();
            values.dedup();
            values.len()
        };
        assert_eq!(sampling.len(), 4);
        assert_eq!(
            distinct(sampling.iter().map(|s| s.n.to_string()).collect()),
            sampling.len(),
            "{host}: frozen N is per site"
        );
        assert_eq!(
            distinct(
                sampling
                    .iter()
                    .map(|s| format!("{:?}", s.histogram))
                    .collect()
            ),
            sampling.len(),
            "{host}: the histogram is per site"
        );
        let hit: Vec<u32> = sampling.iter().map(|s| s.histogram.internal).collect();
        assert!(
            hit.contains(&0) && hit.iter().any(|count| *count > 0),
            "{host}: one class never hit and the rest hit: {hit:?}"
        );
        // Every residue element the inventory can construct is constructed
        // across the four.
        let elements: BTreeSet<ResidueElement> = entries
            .iter()
            .filter_map(|e| match &e.evidence {
                Evidence::RecoveryProven { synthetic, .. } => Some(synthetic.clone()),
                _ => None,
            })
            .flatten()
            .map(|record| record.element)
            .collect();
        assert_eq!(elements.len(), 8, "{host}: {elements:?}");
    }
}

#[test]
fn the_harness_reports_no_execution_that_did_not_happen() {
    // The §7 empty-coverage proof, and the whole reason the harness exists
    // as a type rather than as a boolean per site.
    let mut harness = HookHarness::new();
    assert!(harness.coverage().is_empty());
    assert_eq!(harness.executions(), 0);

    // Arm every injection the whole inventory admits, and fire none.
    let mut armed = 0;
    for site in EffectSiteId::all() {
        for point in site.sub_effects() {
            for mode in point.modes() {
                harness.arm(site, *point, *mode).expect("a legal arming");
                armed += 1;
            }
        }
    }
    assert!(armed > 20, "the arming was not vacuous: {armed}");
    assert!(
        harness.coverage().is_empty(),
        "arming an injection recorded an execution: {:?}",
        harness.coverage()
    );
    assert_eq!(harness.executions(), 0);
    for site in EffectSiteId::all() {
        assert!(!harness.touched(site), "{site}");
        for phase in HookPhase::PHASES {
            assert!(!harness.observed(site, *phase), "{site}");
        }
    }
    // And a bijection over a site nothing ran through fails, rather than
    // passing because the coverage report was empty.
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let failures = check_bijection(&[site], &harness, &[], Host::current());
    assert!(
        failures
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::Unobserved { .. })),
        "{failures:#?}"
    );
}

#[test]
fn no_execution_evidence_holds_inside_an_exercised_fast_sequence_or_it_holds_nothing() {
    // ST-07: "the fast-path no-execution record shows that no staging,
    // cherry-pick, or prepared-pin site executed **for any fast
    // sequence**". A fresh harness has touched nothing, so `!touched(site)`
    // is true of it — and of a process that never ran an integration, or
    // ran one and forgot to hook it. The record has to hold *within* a
    // sequence that demonstrably happened, so every direction below is a
    // way it can fail to.
    let host = Host::current();
    let inventory = self_test_inventory();
    let entries = self_test_registry(host);
    let skipped = fast_path_skipped();
    assert_eq!(skipped.len(), 3, "the three sites a fast sequence skips");

    // The shape that passes, for contrast.
    assert!(check_bijection(&inventory, &self_test_harness(host), &entries, host).is_empty());

    // (a) An empty harness. This is the withheld mutation exactly: "treat
    // an empty harness as sufficient no-execution evidence without an
    // explicit entry bound to an exercised trace."
    let empty = HookHarness::new();
    assert!(empty.fast_sequences().is_empty());
    let failures = check_bijection(&inventory, &empty, &entries, host);
    for site in &skipped {
        assert!(
            failures.iter().any(|failure| matches!(
                failure,
                BijectionFailure::NoFastSequenceExercised { site: named } if named == site
            )),
            "{site}'s absence was substantiated by a harness that ran nothing: {failures:#?}"
        );
    }

    // (b) A harness that ran the fast sites but recorded no sequence: the
    // executions happened and nothing says they were a fast integration,
    // so there is still no trace the absence is measured inside.
    let mut unrecorded = HookHarness::new();
    for site in self_test_inventory() {
        if site.skipped_on_fast_path() || !site.scope().is_claimed() {
            continue;
        }
        drive(&mut unrecorded, site, host);
    }
    assert!(unrecorded.executions() > 0);
    assert!(unrecorded.fast_sequences().is_empty());
    assert!(
        check_bijection(&inventory, &unrecorded, &entries, host)
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::NoFastSequenceExercised { .. }))
    );

    // (c) A second fast sequence the record says nothing about. One
    // sequence cannot witness another, so a record naming only the first
    // is silent about whether the second cherry-picked anything.
    let mut extra = self_test_harness(host);
    extra.begin_fast_sequence("fast/seq-2");
    drive(
        &mut extra,
        EffectSiteId::Event(EventSite::AppendFirst),
        host,
    );
    extra.end_fast_sequence();
    let failures = check_bijection(&inventory, &extra, &entries, host);
    for site in &skipped {
        assert!(
            failures.iter().any(|failure| matches!(
                failure,
                BijectionFailure::UnwitnessedFastSequence { site: named, sequence, observed: false }
                    if named == site && sequence == "fast/seq-2"
            )),
            "{site} said nothing about a fast sequence the suite ran: {failures:#?}"
        );
    }

    // (d) A record naming a sequence the harness never exercised — the
    // forgery direction, where the evidence is invented rather than
    // missing.
    let mut invented = entries.clone();
    for entry in &mut invented {
        if let Evidence::NotExecuted { sequences, .. } = &mut entry.evidence {
            sequences.push("fast/seq-that-never-ran".to_owned());
        }
    }
    let failures = check_bijection(&inventory, &self_test_harness(host), &invented, host);
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::UnknownFastSequence { sequence, .. }
                if sequence == "fast/seq-that-never-ran"
        )),
        "{failures:#?}"
    );

    // (e) A site that actually ran inside a recorded fast sequence. The
    // exact-base decision is made before any staging effect, so a
    // cherry-pick inside a fast sequence is INV-09 broken, and the record
    // that says it did not happen is the thing that must fail.
    let mut cherry_picked = HookHarness::new();
    for sequence in FAST_SEQUENCES {
        cherry_picked.begin_fast_sequence(sequence);
        for site in self_test_inventory() {
            if !site.scope().is_claimed() {
                continue;
            }
            if site.skipped_on_fast_path()
                && site != EffectSiteId::Object(ObjectSite::ProposalCherryPick)
            {
                continue;
            }
            drive(&mut cherry_picked, site, host);
        }
        cherry_picked.end_fast_sequence();
    }
    let failures = check_bijection(&inventory, &cherry_picked, &entries, host);
    let cherry = EffectSiteId::Object(ObjectSite::ProposalCherryPick);
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::ExecutedInFastSequence { site: named, .. }
                if *named == cherry
        )),
        "a cherry-pick inside a fast sequence passed its own no-execution record: \
             {failures:#?}"
    );
    // And the other two, which did not run, are still clean of that
    // particular failure — so the report names what happened rather than
    // failing everything at once.
    for site in &skipped {
        if *site == cherry {
            continue;
        }
        assert!(
            !failures.iter().any(|failure| matches!(
                failure,
                BijectionFailure::ExecutedInFastSequence { site: named, .. }
                    if named == site
            )),
            "{site} was reported as executing and it did not"
        );
    }

    // (f) A site whose hook the harness recorded inside an exercised fast
    // sequence the record does not name. Two observations, both from the
    // inputs: the record says nothing about `fast/seq-2`, and the harness
    // recorded the site's hook in it. The report carries both in one failure,
    // so a reader learns of the observation now rather than a round later by
    // adding the sequence to the record and reading `ExecutedInFastSequence`
    // then. Until `ffe26ca` the `else` placement reported the gap with the
    // observation withheld; between `ffe26ca` and `c2b6b6c` the observation
    // was reported as a failure of its own asserting a rule `DESIGN.md` did
    // not then contain (pass 3 on `c2b6b6c`); at `4fb81b3` the field was
    // called `executed`, which claims more than a harness that sees only its
    // own hook can know (pass 4 on `4fb81b3`).
    let mut ran_unnamed = self_test_harness(host);
    ran_unnamed.begin_fast_sequence("fast/seq-2");
    drive(&mut ran_unnamed, cherry, host);
    ran_unnamed.end_fast_sequence();
    let failures = check_bijection(&inventory, &ran_unnamed, &entries, host);
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::UnwitnessedFastSequence { site: named, sequence, observed: true }
                if *named == cherry && sequence == "fast/seq-2"
        )),
        "a cherry-pick hook inside an unnamed fast sequence was reported as a gap with the \
             observation withheld: {failures:#?}"
    );
    // And no contradiction is reported, because the record made no claim
    // about `fast/seq-2` to contradict.
    assert!(
        !failures.iter().any(|failure| matches!(
            failure,
            BijectionFailure::ExecutedInFastSequence { site: named, sequence }
                if *named == cherry && sequence == "fast/seq-2"
        )),
        "an unnamed sequence was reported as a contradiction of the record: {failures:#?}"
    );

    // (g) The format refuses a record that names no sequence at all,
    // before the bijection is reached.
    let first_skipped = *skipped
        .first()
        .expect("the three sites a fast sequence skips");
    let mut unwitnessed = no_execution_entry(first_skipped);
    if let Evidence::NotExecuted { sequences, .. } = &mut unwitnessed.evidence {
        sequences.clear();
    }
    assert!(matches!(
        validate_entry(&unwitnessed),
        Err(RegistryError::UnwitnessedNoExecution { .. })
    ));
    if let Evidence::NotExecuted { sequences, .. } = &mut unwitnessed.evidence {
        *sequences = vec!["   ".to_owned()];
    }
    assert!(matches!(
        validate_entry(&unwitnessed),
        Err(RegistryError::UnwitnessedNoExecution { .. })
    ));
}

#[test]
fn a_fast_path_record_that_is_simply_absent_fails_like_any_other_missing_entry() {
    // PR3-ST07-012, the omission direction — the one the malformed-record
    // cases above cannot reach.
    //
    // The predecessor of this branch opened with
    //
    //     let no_execution = entries.iter().any(|e| e.site == site
    //         && e.phase == EntryPhase::NoExecution);
    //     if no_execution { ... }
    //
    // so *whether* the fast-path requirement existed was read off the
    // entries being checked. Delete all three records and every check of
    // them is skipped: `check_bijection` returns no failure for a registry
    // that contains no fast-path absence proof at all. A completeness
    // oracle that asks the artifact whether it is required is not a
    // completeness oracle. `completeness_rule` — "any missing link fails";
    // ST-07 — "the fast-path no-execution record shows that no staging,
    // cherry-pick, or prepared-pin site executed for any fast sequence".
    //
    // The requirement now comes from `skipped_on_fast_path()`, a property
    // of the site, and this test is that mutation.
    for host in Host::ALL.iter().copied() {
        let inventory = self_test_inventory();
        let harness = self_test_harness(host);
        let entries = self_test_registry(host);
        let skipped = fast_path_skipped();
        assert!(check_bijection(&inventory, &harness, &entries, host).is_empty());

        // Delete all three, leaving every ordinary entry and every
        // observation exactly as it was.
        let stripped: Vec<RegistryEntry> = entries
            .iter()
            .filter(|entry| entry.phase != EntryPhase::NoExecution)
            .cloned()
            .collect();
        assert_eq!(
            entries.len() - stripped.len(),
            3,
            "the fixture did not carry three records to delete"
        );
        let failures = check_bijection(&inventory, &harness, &stripped, host);
        for site in &skipped {
            assert!(
                failures.iter().any(|failure| matches!(
                    failure,
                    BijectionFailure::MissingEntry { site: named, phase, .. }
                        if named == site && *phase == EntryPhase::NoExecution
                )),
                "{host}: {site} has no fast-path record and the bijection did not say so: \
                     {failures:#?}"
            );
        }
        // Every ordinary requirement still holds, so the report is about
        // the three missing records and not about a fixture that fell
        // apart around them.
        assert!(
            !failures
                .iter()
                .any(|failure| matches!(failure, BijectionFailure::Unobserved { .. })),
            "{host}: {failures:#?}"
        );

        // And deleting one of the three is caught too, so the check is per
        // site rather than "at least one record exists somewhere".
        for site in &skipped {
            let one_gone: Vec<RegistryEntry> = entries
                .iter()
                .filter(|entry| !(entry.site == *site && entry.phase == EntryPhase::NoExecution))
                .cloned()
                .collect();
            assert_eq!(one_gone.len(), entries.len() - 1);
            let failures = check_bijection(&inventory, &harness, &one_gone, host);
            assert!(
                failures.iter().any(|failure| matches!(
                    failure,
                    BijectionFailure::MissingEntry { site: named, phase, .. }
                        if named == site && *phase == EntryPhase::NoExecution
                )),
                "{host}: {site}'s record could be dropped alone: {failures:#?}"
            );
            // Precisely that site, and precisely that claim. A record that
            // is absent also says nothing about each sequence the harness
            // ran, which is a true report and the only other one: one
            // `MissingEntry` plus one `UnwitnessedFastSequence` per
            // exercised sequence, and nothing about the other two sites or
            // about any ordinary coverage.
            assert_eq!(
                failures.len(),
                1 + harness.fast_sequences().len(),
                "{host}: dropping {site}'s record reported more than its absence: \
                     {failures:#?}"
            );
            for failure in &failures {
                let named = match failure {
                    BijectionFailure::MissingEntry { site, .. }
                    | BijectionFailure::UnwitnessedFastSequence { site, .. } => *site,
                    other => panic!("{host}: unexpected failure {other:?}"),
                };
                assert_eq!(named, *site, "{host}: {failures:#?}");
            }
        }
    }
}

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
fn a_point_and_a_mode_are_one_coverage_coordinate_and_not_two_axes() {
    // `completeness_rule` requires "every parent-side sub-effect point (in
    // every injection mode it supports) ... observed executed at least
    // once". The unit of coverage is the pair, and the suite only ever
    // recorded matrices in which the pair happened to be recoverable from
    // its halves: drive both points in both modes and a harness that
    // reports the Cartesian product of the points it saw and the modes it
    // saw is indistinguishable from one that keeps them together, and a
    // harness whose `Synced` queries silently answer for `Written` is
    // indistinguishable too.
    //
    // Both mutations die on an *asymmetric* matrix: one where the set of
    // observed points and the set of observed modes have a product
    // strictly larger than what was observed.
    let site = EffectSiteId::Event(EventSite::AppendFirst);
    let written = SubEffectPoint::Written;
    let synced = SubEffectPoint::Synced;
    let kill = InjectionMode::Kill;
    let err = InjectionMode::ErrorReturn;
    let at = |point, mode| HookPhase::Point { point, mode };
    let fire = |harness: &mut HookHarness, point, mode| {
        harness.arm(site, point, mode).expect("a legal arming");
        harness.hook(site, at(point, mode));
        harness.disarm();
    };

    // (a) One cell. Its own row and its own column stay empty, which is
    //     what a per-point or per-mode record cannot say.
    let mut one = HookHarness::new();
    fire(&mut one, written, kill);
    assert!(one.observed(site, at(written, kill)));
    assert_eq!(one.count(site, at(written, kill)), 1);
    for (point, mode) in [(written, err), (synced, kill), (synced, err)] {
        assert!(
            !one.observed(site, at(point, mode)),
            "{point}/{mode:?} was reported present after only Written/Kill ran"
        );
        assert_eq!(one.count(site, at(point, mode)), 0, "{point}/{mode:?}");
    }
    assert_eq!(one.coverage().len(), 1, "{:?}", one.coverage());
    assert_eq!(one.executions(), 1);

    // (b) The anti-diagonal. Points {Written, Synced} and modes {Kill,
    //     ErrorReturn} were each observed, and the two cells that were not
    //     observed are exactly the ones their product invents.
    let mut diagonal = HookHarness::new();
    fire(&mut diagonal, written, kill);
    fire(&mut diagonal, synced, err);
    assert!(diagonal.observed(site, at(written, kill)));
    assert!(
        diagonal.observed(site, at(synced, err)),
        "a Synced query answered about Written"
    );
    assert!(
        !diagonal.observed(site, at(written, err)),
        "an unobserved cell was reported present by the product of its axes"
    );
    assert!(
        !diagonal.observed(site, at(synced, kill)),
        "an unobserved cell was reported present by the product of its axes"
    );
    assert_eq!(diagonal.coverage().len(), 2, "{:?}", diagonal.coverage());
    let recorded: BTreeSet<String> = diagonal
        .coverage()
        .iter()
        .map(|seen| seen.phase.to_string())
        .collect();
    assert_eq!(
        recorded,
        BTreeSet::from(["Written/kill".to_owned(), "Synced/error-return".to_owned()])
    );

    // (c) The other anti-diagonal, so neither cell of the pair is the one
    //     that happens to be reachable by a mutation's fallback.
    let mut mirrored = HookHarness::new();
    fire(&mut mirrored, written, err);
    fire(&mut mirrored, synced, kill);
    assert!(mirrored.observed(site, at(written, err)));
    assert!(mirrored.observed(site, at(synced, kill)));
    assert!(!mirrored.observed(site, at(written, kill)));
    assert!(!mirrored.observed(site, at(synced, err)));

    // (d) Reachability is the same coordinate and the same claim: walking
    //     past Synced in one mode does not report the other mode reached.
    let mut reached = HookHarness::new();
    reached.hook(site, at(synced, kill));
    assert!(reached.reached_point(site, synced, kill));
    assert!(!reached.reached_point(site, synced, err));
    assert!(!reached.reached_point(site, written, kill));

    // (e) And the bijection reads the coordinate, not the axes: with a
    //     complete registry and the anti-diagonal harness, the two absent
    //     cells are the two reported unobserved — by name, so a checker
    //     that reported the wrong pair fails here too.
    let host = Host::current();
    let inventory = vec![site];
    let entries: Vec<RegistryEntry> = [
        EntryPhase::Before,
        EntryPhase::After,
        EntryPhase::Point {
            point: written,
            mode: kill,
        },
        EntryPhase::Point {
            point: written,
            mode: err,
        },
        EntryPhase::Point {
            point: SubEffectPoint::WrittenFull,
            mode: err,
        },
        EntryPhase::Point {
            point: synced,
            mode: kill,
        },
        EntryPhase::Point {
            point: synced,
            mode: err,
        },
    ]
    .into_iter()
    .map(|phase| hook_entry(site, phase))
    .collect();

    let mut harness = HookHarness::new();
    harness.hook(site, HookPhase::Before);
    harness.hook(site, HookPhase::After);
    fire(&mut harness, written, kill);
    fire(&mut harness, synced, err);
    fire(&mut harness, SubEffectPoint::WrittenFull, err);
    let unobserved: BTreeSet<HookPhase> = check_bijection(&inventory, &harness, &entries, host)
        .into_iter()
        .filter_map(|failure| match failure {
            BijectionFailure::Unobserved { phase, .. } => Some(phase),
            _ => None,
        })
        .collect();
    assert_eq!(
        unobserved,
        BTreeSet::from([
            HookPhase::Point {
                point: written,
                mode: err,
            },
            HookPhase::Point {
                point: synced,
                mode: kill,
            },
        ]),
        "the bijection did not report exactly the two coordinates that did not run"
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
