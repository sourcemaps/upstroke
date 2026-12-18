#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn the_expected_residue_of_a_phase_is_the_sites_own_semantics() {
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

pub(super) fn the_format_refuses_residue_and_resume_semantics_the_site_does_not_have() {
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

pub(super) fn a_pruning_sites_after_phase_records_the_objects_it_released() {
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

pub(super) fn both_commit_tree_sites_leave_an_unrecorded_id_at_r27() {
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

pub(super) fn the_format_reads_the_detail_and_the_action_of_every_claimed_coordinate() {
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
