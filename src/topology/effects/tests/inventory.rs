use super::*;

// -----------------------------------------------------------------------
// The enums
// -----------------------------------------------------------------------

#[test]
fn every_group_enums_all_slice_lists_every_one_of_its_variants() {
    // Each block's match is exhaustive over its enum, so a new variant
    // fails to compile until it is listed here; the assertion then ties it
    // to a distinct slot of `ALL`, so a variant that compiles is one `ALL`
    // also lists. The length pins the count against a duplicate.
    macro_rules! tie {
        ($enum:ty, $count:expr, $slot:expr) => {{
            let all = <$enum>::ALL;
            assert_eq!(
                all.len(),
                $count,
                concat!(stringify!($enum), "::ALL length")
            );
            let mut seen = BTreeSet::new();
            for site in all {
                let position: usize = $slot(*site);
                assert_eq!(
                    all.get(position),
                    Some(site),
                    concat!(stringify!($enum), " is not at the slot it claims")
                );
                assert!(seen.insert(position), "two variants claim one slot");
            }
            assert_eq!(seen.len(), $count);
        }};
    }

    tie!(WorktreeSite, 11, |site| match site {
        WorktreeSite::CreateExecutionRoot => 0,
        WorktreeSite::RemoveExecutionRoot => 1,
        WorktreeSite::WriteIntent => 2,
        WorktreeSite::Add => 3,
        WorktreeSite::Verify => 4,
        WorktreeSite::Remove => 5,
        WorktreeSite::RemoveIntent => 6,
        WorktreeSite::WriteStagingIntent => 7,
        WorktreeSite::AddStaging => 8,
        WorktreeSite::RemoveStaging => 9,
        WorktreeSite::RemoveStagingIntent => 10,
    });
    tie!(SnapshotSite, 4, |site| match site {
        SnapshotSite::WriteIntent => 0,
        SnapshotSite::Add => 1,
        SnapshotSite::Remove => 2,
        SnapshotSite::RemoveIntent => 3,
    });
    tie!(RefSite, 8, |site| match site {
        RefSite::CreateIntegration => 0,
        RefSite::CompareAndSwapIntegration => 1,
        RefSite::CreateCandidates => 2,
        RefSite::DeleteCandidatesRef => 3,
        RefSite::PinCandidatePrepared => 4,
        RefSite::DeleteCandidatePin => 5,
        RefSite::PinPrepared => 6,
        RefSite::DeletePreparedPin => 7,
    });
    tie!(ObjectSite, 6, |site| match site {
        ObjectSite::CandidateStage => 0,
        ObjectSite::CandidateWriteTree => 1,
        ObjectSite::SnapshotCommitTree => 2,
        ObjectSite::CandidateCommitTree => 3,
        ObjectSite::ProposalCherryPick => 4,
        ObjectSite::RepairMaterialize => 5,
    });
    tie!(RunDirSite, 14, |site| match site {
        RunDirSite::CreatePublicDir => 0,
        RunDirSite::StageMarker => 1,
        RunDirSite::PublishMarker => 2,
        RunDirSite::RemoveMarker => 3,
        RunDirSite::CreatePrivateDir => 4,
        RunDirSite::StageOwnerRecord => 5,
        RunDirSite::PublishOwnerRecord => 6,
        RunDirSite::StageCommitRecord => 7,
        RunDirSite::PublishCommitRecord => 8,
        RunDirSite::WritePlan => 9,
        RunDirSite::WriteReport => 10,
        RunDirSite::WriteQuestionPayload => 11,
        RunDirSite::RemovePrivateHusk => 12,
        RunDirSite::RemovePublicHusk => 13,
    });
    tie!(EventSite, 7, |site| match site {
        EventSite::OpenLog => 0,
        EventSite::ProvePrefixStable => 1,
        EventSite::AppendFirst => 2,
        EventSite::Append => 3,
        EventSite::AppendInformational => 4,
        EventSite::LegacyOpenLog => 5,
        EventSite::LegacyAppend => 6,
    });
    tie!(AnswerSite, 3, |site| match site {
        AnswerSite::StageWrite => 0,
        AnswerSite::PublishRename => 1,
        AnswerSite::Ingest => 2,
    });
    tie!(LockSite, 6, |site| match site {
        LockSite::AcquireRun => 0,
        LockSite::AcquireWorktree => 1,
        LockSite::ProbeCleanupExclusive => 2,
        LockSite::Release => 3,
        LockSite::CreateWorktreeLockFile => 4,
        LockSite::ObserveCleanupHold => 5,
    });
    tie!(ReportSite, 1, |site| match site {
        ReportSite::Write => 0,
    });
    tie!(ProcessSite, 2, |site| match site {
        ProcessSite::Spawn => 0,
        ProcessSite::Terminate => 1,
    });
    tie!(ContainerSite, 8, |site| match site {
        ContainerSite::WriteIntent => 0,
        ContainerSite::Create => 1,
        ContainerSite::Start => 2,
        ContainerSite::MountGitView => 3,
        ContainerSite::Stop => 4,
        ContainerSite::Remove => 5,
        ContainerSite::UnmountGitView => 6,
        ContainerSite::RemoveIntent => 7,
    });
}

#[test]
fn the_inventory_is_the_eleven_groups_and_every_one_of_them_has_sites() {
    assert_eq!(FunnelGroup::ALL.len(), 11);
    let sites = EffectSiteId::all();
    let mut by_group: BTreeMap<FunnelGroup, usize> = BTreeMap::new();
    for site in &sites {
        *by_group.entry(site.group()).or_default() += 1;
    }
    for group in FunnelGroup::ALL {
        assert!(
            by_group.get(group).copied().unwrap_or_default() > 0,
            "{group} declares no sites"
        );
    }
    assert_eq!(by_group.len(), 11, "a group with no sites at all");
    // Every dotted name is unique: two sites sharing one would make the
    // wire form ambiguous and `from_name` arbitrary.
    let names: BTreeSet<String> = sites.iter().map(|site| site.name()).collect();
    assert_eq!(names.len(), sites.len(), "two sites share a dotted name");
    // The eleven group names, as literals. `name()` is
    // `format!("{}.{}", group().name(), variant())`, so asserting that a
    // dotted name starts with `group().name()` is a tautology: it holds
    // whatever the group is called, including after a rename to `worktree`
    // that would break every dotted name the design writes down.
    for (group, spelling) in [
        (FunnelGroup::Worktree, "Worktree"),
        (FunnelGroup::Snapshot, "Snapshot"),
        (FunnelGroup::Ref, "Ref"),
        (FunnelGroup::Object, "Object"),
        (FunnelGroup::RunDir, "RunDir"),
        (FunnelGroup::Event, "Event"),
        (FunnelGroup::Answer, "Answer"),
        (FunnelGroup::Lock, "Lock"),
        (FunnelGroup::Report, "Report"),
        (FunnelGroup::Process, "Process"),
        (FunnelGroup::Container, "Container"),
    ] {
        assert_eq!(group.name(), spelling, "{group:?}");
    }
    let spellings: BTreeSet<&str> = FunnelGroup::ALL.iter().map(|group| group.name()).collect();
    assert_eq!(spellings.len(), 11, "two groups share a name");
    // And every dotted name is one of those spellings, a dot, and a
    // non-empty variant that carries no second dot -- the grammar
    // `from_name` and the wire form both parse by.
    for site in &sites {
        let name = site.name();
        let (prefix, variant) = name
            .split_once('.')
            .unwrap_or_else(|| panic!("{name} is not a dotted name"));
        assert!(spellings.contains(prefix), "{name} names no group");
        assert_eq!(prefix, site.group().name(), "{name}");
        assert!(!variant.is_empty(), "{name} has no variant");
        assert!(!variant.contains('.'), "{name} has a second dot");
    }
}

#[test]
fn every_group_names_the_funnel_module_the_design_confines_it_to() {
    // From `mechanism`'s funnel-module list, written out here rather than
    // read back from `module()`.
    let expected = [
        (FunnelGroup::Worktree, "src/workspace_manager.rs"),
        (FunnelGroup::Snapshot, "src/workspace_manager.rs"),
        (FunnelGroup::Ref, "src/workspace_manager.rs"),
        (FunnelGroup::Object, "src/workspace_manager.rs"),
        (FunnelGroup::RunDir, "src/rundir.rs"),
        (FunnelGroup::Event, "src/events/log.rs"),
        (FunnelGroup::Answer, "src/interaction.rs"),
        (FunnelGroup::Lock, "src/rundir.rs"),
        (FunnelGroup::Report, "src/util.rs"),
        (FunnelGroup::Process, "src/runner/host.rs"),
        (FunnelGroup::Container, "src/runner/container.rs"),
    ];
    assert_eq!(expected.len(), FunnelGroup::ALL.len());
    for (group, module) in expected {
        assert_eq!(group.module(), module, "{group}");
    }
    // A site's module is its group's; nothing invents a per-site one.
    for site in EffectSiteId::all() {
        assert_eq!(site.module(), site.group().module(), "{site}");
    }
    // The legacy allowlist may never contain a topology module, so no
    // Topology-scoped site may name one of the modules PR5 freezes.
    for site in EffectSiteId::all() {
        if site.scope() == SiteScope::Topology {
            assert!(
                site.module().starts_with("src/topology/")
                    || site.module().starts_with("src/runner/")
                    || site.module() == "src/workspace_manager.rs",
                "{site} is Topology-scoped but lives in {}",
                site.module()
            );
        }
    }
}

#[test]
fn every_site_the_design_names_in_prose_exists_in_the_enums() {
    for name in NAMED_IN_THE_DESIGN {
        let site = EffectSiteId::from_name(name)
            .unwrap_or_else(|error| panic!("the design names {name}: {error}"));
        assert_eq!(&site.name(), name);
    }
    // The fourteen R21 run-directory sites the packet lists with "(all
    // R21)" after them, as one statement rather than fourteen.
    let rundir: Vec<EffectSiteId> = RunDirSite::ALL
        .iter()
        .copied()
        .map(EffectSiteId::RunDir)
        .collect();
    assert_eq!(rundir.len(), 14);
    for site in rundir {
        assert_eq!(site.row(), ResourceRow::R21, "{site}");
    }
}

#[test]
fn the_packets_group_level_row_statements_hold_over_whole_groups() {
    // Each of these is a sentence of `identity`, asserted over the whole
    // group rather than site by site — a per-site table can agree with a
    // mistake, a group-wide invariant cannot.
    let rows = |sites: Vec<EffectSiteId>| -> BTreeSet<ResourceRow> {
        sites.into_iter().map(EffectSiteId::row).collect()
    };
    let group = |wanted: FunnelGroup| -> Vec<EffectSiteId> {
        EffectSiteId::all()
            .into_iter()
            .filter(|site| site.group() == wanted)
            .collect()
    };

    // "Ref.* (R11/R12/R23/R21)"
    assert_eq!(
        rows(group(FunnelGroup::Ref)),
        BTreeSet::from([
            ResourceRow::R11,
            ResourceRow::R12,
            ResourceRow::R21,
            ResourceRow::R23
        ])
    );
    // "Worktree.*/Snapshot.* (R9/R10/R24/R18)"
    let mut worktree_and_snapshot = group(FunnelGroup::Worktree);
    worktree_and_snapshot.extend(group(FunnelGroup::Snapshot));
    assert_eq!(
        rows(worktree_and_snapshot),
        BTreeSet::from([
            ResourceRow::R9,
            ResourceRow::R10,
            ResourceRow::R18,
            ResourceRow::R24
        ])
    );
    // "Process.* (R22)"
    assert_eq!(
        rows(group(FunnelGroup::Process)),
        BTreeSet::from([ResourceRow::R22])
    );
    // "Container.* (R19/R26)"
    assert_eq!(
        rows(group(FunnelGroup::Container)),
        BTreeSet::from([ResourceRow::R19, ResourceRow::R26])
    );
    // "Lock.AcquireRun, ..., Lock.Release (R17; the worktree lock file
    // creation maps to R25; the reaper hold is observed through
    // Lock.ObserveCleanupHold, R28)"
    assert_eq!(
        rows(group(FunnelGroup::Lock)),
        BTreeSet::from([ResourceRow::R17, ResourceRow::R25, ResourceRow::R28])
    );
    assert_eq!(
        EffectSiteId::Lock(LockSite::CreateWorktreeLockFile).row(),
        ResourceRow::R25
    );
    assert_eq!(
        EffectSiteId::Lock(LockSite::ObserveCleanupHold).row(),
        ResourceRow::R28
    );
    // "Answer.StageWrite and Answer.PublishRename (... R21), Answer.Ingest"
    // and the whole Event and Report groups.
    for wanted in [FunnelGroup::Answer, FunnelGroup::Event, FunnelGroup::Report] {
        assert_eq!(
            rows(group(wanted)),
            BTreeSet::from([ResourceRow::R21]),
            "{wanted}"
        );
    }
    // "unreferenced, R27, until ..." for exactly the two commit-tree sites,
    // and no other Object site.
    let r27: BTreeSet<String> = group(FunnelGroup::Object)
        .into_iter()
        .filter(|site| site.row() == ResourceRow::R27)
        .map(|site| site.name())
        .collect();
    assert_eq!(
        r27,
        BTreeSet::from([
            "Object.SnapshotCommitTree".to_owned(),
            "Object.CandidateCommitTree".to_owned()
        ])
    );
}

#[test]
fn every_row_a_run_can_act_on_has_at_least_one_claimed_site() {
    // `outputs`: "every such row has at least one Topology/Shared site" —
    // stated over `ResourceRow::ALL`, the fifteen rows a run can act on.
    // R20, the external-physical credential-volume row, is
    // `operator_owned` and never created or pruned by a run
    // (`src/runner/container.rs:299`), so it has no effect site and is
    // excluded from the enum rather than from this loop.
    let claimed: BTreeSet<ResourceRow> = EffectSiteId::claimed()
        .into_iter()
        .map(|s| s.row())
        .collect();
    assert_eq!(ResourceRow::ALL.len(), 15);
    for row in ResourceRow::ALL {
        assert!(claimed.contains(row), "{row} has no Topology/Shared site");
    }
    // And nothing outside the fifteen: the logical fold/broker rows take no
    // effect-site mapping, which is why they are not in the enum at all.
    for site in EffectSiteId::all() {
        assert!(ResourceRow::ALL.contains(&site.row()), "{site}");
    }
    // The domains, from `enforcement_domains`, written out independently.
    for (row, domain) in [
        (ResourceRow::R9, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R10, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R11, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R12, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R17, EnforcementDomain::ProcessLocalOs),
        (ResourceRow::R18, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R19, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R21, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R22, EnforcementDomain::ProcessLocalOs),
        (ResourceRow::R23, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R24, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R25, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R26, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R27, EnforcementDomain::ExternalPhysical),
        (ResourceRow::R28, EnforcementDomain::ProcessLocalOs),
    ] {
        assert_eq!(row.domain(), domain, "{row}");
    }
}

#[test]
fn every_fault_matrix_row_exists_and_the_ones_sites_use_are_used() {
    assert_eq!(FaultRow::ALL.len(), 21, "the matrix has twenty-one rows");
    let ids: BTreeSet<&str> = FaultRow::ALL.iter().map(|row| row.id()).collect();
    assert_eq!(ids.len(), 21, "two rows share an id");
    for id in [
        "T-RUNSTART",
        "T-DISPATCH",
        "T-ATTEMPT",
        "T-RETRY",
        "T-CAND-OBJ",
        "T-CAND-REF",
        "T-SCRUB",
        "T-FAILED",
        "T-RETAINED",
        "T-FAST",
        "T-PROPOSAL",
        "T-VERIFY",
        "T-PREPARED",
        "T-REJECT",
        "T-REPAIR-DISPATCH",
        "T-CONTAINER",
        "T-APPEND",
        "T-ANSWER",
        "T-FINISH",
        "T-FINALIZE",
        "T-RESUME",
    ] {
        assert!(ids.contains(id), "the matrix row {id} has no variant");
    }
    // The Object sites map to exactly the rows `structure` says they map
    // to: "T-ATTEMPT (b')/(b)/(c), T-CAND-OBJ (a), T-PROPOSAL (a')/(a),
    // T-REPAIR-DISPATCH, and T-DISPATCH" — the last of which is the
    // worktree the objects land behind, not an Object site itself.
    let object_rows: BTreeSet<FaultRow> = ObjectSite::ALL
        .iter()
        .map(|site| EffectSiteId::Object(*site).fault_row())
        .collect();
    assert_eq!(
        object_rows,
        BTreeSet::from([
            FaultRow::TAttempt,
            FaultRow::TCandObj,
            FaultRow::TProposal,
            FaultRow::TRepairDispatch
        ])
    );
    assert_eq!(
        EffectSiteId::Worktree(WorktreeSite::Add).fault_row(),
        FaultRow::TDispatch
    );
    // Every Event site is T-APPEND, as `structure` says in as many words.
    for site in EventSite::ALL {
        assert_eq!(
            EffectSiteId::Event(*site).fault_row(),
            FaultRow::TAppend,
            "{site:?}"
        );
    }
}

#[test]
fn an_adjacency_before_a_kind_is_not_the_adjacency_after_it() {
    // `effect_site_inventory.identity` requires adjacency to be "exactly
    // Before(kind), After(kind), or None" — so the direction is half the
    // value, and every test that compares adjacencies is trusting that
    // `PartialEq` reads it. Nothing said so: replace the derive with
    // equality over `event()` alone and `Before(run_finished)` becomes
    // equal to `After(run_finished)`, after which an opposite-direction
    // site satisfies every equality-based check in the module, including
    // the attribute table's.
    //
    // Written against the vocabulary rather than against a site, so it
    // holds independently of what any site's `adjacent()` happens to say.
    for kind in DurableEvent::ALL {
        let before = Adjacent::Before(*kind);
        let after = Adjacent::After(*kind);

        assert_ne!(before, after, "{kind}");
        assert!(!before.eq(&after), "{kind}");
        // They agree about the event and differ anyway: the event is the
        // part a direction-blind equality keeps, so a test that compared
        // only `event()` would pass under the mutation.
        assert_eq!(before.event(), after.event());
        assert_eq!(before.event(), Some(*kind));
        assert_ne!(before, Adjacent::None, "{kind}");
        assert_ne!(after, Adjacent::None, "{kind}");
        assert_eq!(before, Adjacent::Before(*kind));
        assert_eq!(after, Adjacent::After(*kind));

        // And the wire forms differ, so the direction survives a round
        // trip through the artifacts a gate reads rather than only through
        // the Rust value.
        let before_json = serde_json::to_string(&before).expect("adjacency serializes");
        let after_json = serde_json::to_string(&after).expect("adjacency serializes");
        assert_ne!(before_json, after_json, "{kind}");
        assert!(before_json.contains("before"), "{before_json}");
        assert!(after_json.contains("after"), "{after_json}");
        assert_eq!(
            serde_json::from_str::<Adjacent>(&before_json).expect("round trip"),
            before
        );
        assert_eq!(
            serde_json::from_str::<Adjacent>(&after_json).expect("round trip"),
            after
        );
        // The forged direction: the other form's JSON does not read back
        // as this one.
        assert_ne!(
            serde_json::from_str::<Adjacent>(&after_json).expect("round trip"),
            before
        );
    }

    // Two different kinds in the same direction are unequal too, so the
    // above is not passing on a `PartialEq` that reads only the direction.
    assert_ne!(
        Adjacent::Before(DurableEvent::RunStarted),
        Adjacent::Before(DurableEvent::RunFinished)
    );
    assert_ne!(
        Adjacent::After(DurableEvent::RunStarted),
        Adjacent::After(DurableEvent::RunFinished)
    );
    assert_eq!(Adjacent::None, Adjacent::None);
    assert_eq!(Adjacent::None.event(), None);

    // The consequence the framework actually depends on, read through the
    // production function rather than through the local restatement of it:
    // a site ordered before its event and a site ordered after one answer
    // different observable orders. Asserting `observable_orders_of` against
    // itself exercises no production code at all, and passed for any
    // `EffectSiteId::observable_orders` whatever.
    let before_site = EffectSiteId::all()
        .into_iter()
        .find(|site| matches!(site.adjacent(), Adjacent::Before(_)))
        .expect("some site is ordered before its append");
    let after_site = EffectSiteId::all()
        .into_iter()
        .find(|site| matches!(site.adjacent(), Adjacent::After(_)))
        .expect("some site is ordered after its append");
    assert_eq!(
        before_site.observable_orders(),
        &[ObservableOrder::EffectBeforeEvent]
    );
    assert_eq!(
        after_site.observable_orders(),
        &[ObservableOrder::EventBeforeEffect]
    );
    assert_ne!(
        before_site.observable_orders(),
        after_site.observable_orders()
    );
    // And the local restatement agrees with the production reader at every
    // site, so the helper the test above uses cannot drift away from it.
    for site in EffectSiteId::all() {
        assert_eq!(
            observable_orders_of(site.adjacent()),
            site.observable_orders(),
            "{site}"
        );
    }
}

/// The orders an adjacency admits, read off the adjacency alone.
///
/// `EffectSiteId::observable_orders` is a method on a site; this is the
/// same rule applied to the adjacency by itself, so the test above does
/// not need a site that happens to carry the direction it is testing.
fn observable_orders_of(adjacent: Adjacent) -> &'static [ObservableOrder] {
    match adjacent {
        Adjacent::Before(_) => &[ObservableOrder::EffectBeforeEvent],
        Adjacent::After(_) => &[ObservableOrder::EventBeforeEffect],
        Adjacent::None => &[],
    }
}

#[test]
fn only_the_legacy_event_sites_are_outside_the_claim() {
    let unclaimed: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| !site.scope().is_claimed())
        .map(|site| site.name())
        .collect();
    assert_eq!(
        unclaimed,
        BTreeSet::from([
            "Event.LegacyOpenLog".to_owned(),
            "Event.LegacyAppend".to_owned()
        ]),
        "`scope` puts only schema-1..3 callers of a shared funnel outside the claim"
    );
    assert!(SiteScope::Topology.is_claimed());
    assert!(SiteScope::Shared.is_claimed());
    assert!(!SiteScope::Legacy.is_claimed());
    // Both claimed scopes are populated, and each by more than one group.
    let topology: BTreeSet<FunnelGroup> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.scope() == SiteScope::Topology)
        .map(|site| site.group())
        .collect();
    let shared: BTreeSet<FunnelGroup> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.scope() == SiteScope::Shared)
        .map(|site| site.group())
        .collect();
    assert_eq!(
        topology,
        BTreeSet::from([
            FunnelGroup::Worktree,
            FunnelGroup::Snapshot,
            FunnelGroup::Ref,
            FunnelGroup::Object,
            FunnelGroup::Process,
            FunnelGroup::Container
        ])
    );
    assert_eq!(
        shared,
        BTreeSet::from([
            FunnelGroup::RunDir,
            FunnelGroup::Event,
            FunnelGroup::Answer,
            FunnelGroup::Lock,
            FunnelGroup::Report
        ])
    );
}

#[test]
fn the_claimed_inventory_is_every_site_but_the_two_legacy_ones() {
    // `EffectSiteId::claimed()` is what every gate hands `check_bijection`,
    // and the test above states the same fact about `scope()` by filtering
    // `all()` itself — so nothing read the function. A `claimed()` that
    // returned `all()` unfiltered satisfies every other use of it in this
    // suite: a superset passes `every_external_and_process_local_row_has_at
    // _least_one_claimed_site`, passes the `claimed().len() >= 60` floor,
    // and adds two more failures to a check that already expects a hundred.
    let all = EffectSiteId::all();
    let claimed = EffectSiteId::claimed();
    let legacy = [
        EffectSiteId::Event(EventSite::LegacyOpenLog),
        EffectSiteId::Event(EventSite::LegacyAppend),
    ];
    assert_eq!(
        claimed.len(),
        all.len() - legacy.len(),
        "the claim is the inventory less exactly the legacy sites"
    );
    let missing: Vec<EffectSiteId> = all
        .iter()
        .copied()
        .filter(|site| !claimed.contains(site))
        .collect();
    assert_eq!(missing, legacy.to_vec(), "{missing:?}");
    for site in &claimed {
        assert!(site.scope().is_claimed(), "{site}");
        assert!(all.contains(site), "{site} is claimed and not inventoried");
    }
    // A filter of `all()`, not a second derivation: the survivors keep the
    // inventory's order, so a caller that zips the two lists is not zipping
    // two orders.
    let filtered: Vec<EffectSiteId> = all
        .iter()
        .copied()
        .filter(|site| !legacy.contains(site))
        .collect();
    assert_eq!(claimed, filtered);
}

#[test]
fn the_read_only_sites_are_the_four_the_design_says_perform_no_effect() {
    let read_only: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.is_read_only())
        .map(|site| site.name())
        .collect();
    assert_eq!(
        read_only,
        BTreeSet::from([
            "Worktree.Verify".to_owned(),
            "Event.ProvePrefixStable".to_owned(),
            "Answer.Ingest".to_owned(),
            "Lock.ObserveCleanupHold".to_owned(),
        ]),
        "a read-only observation performs no effect and an effect site is not one"
    );
    // A read-only site still has both hook phases — it is a funnel API and
    // the funnel calls the hooks — but it registers no residue class,
    // because there is nothing for a fault to leave behind.
    for name in &read_only {
        let site = EffectSiteId::from_name(name).expect("named above");
        assert!(site.residue_classes().is_empty(), "{name}");
    }
}

// -----------------------------------------------------------------------
// Sub-effect points
// -----------------------------------------------------------------------

#[test]
fn every_sub_effect_point_supports_the_modes_and_platform_the_design_gives_it() {
    use InjectionMode::{ErrorReturn, Kill};
    use Platform::{Any, Unix, Windows};
    // Written from `command_internal_sub_effects` and
    // `containment_sub_effects`, not read back from `modes()`.
    let expected: &[(SubEffectPoint, &[InjectionMode], Platform)] = &[
        (SubEffectPoint::IdUnread, &[Kill], Any),
        (SubEffectPoint::Written, &[Kill, ErrorReturn], Any),
        (SubEffectPoint::WrittenFull, &[ErrorReturn], Any),
        (SubEffectPoint::Synced, &[Kill, ErrorReturn], Any),
        (SubEffectPoint::Create, &[Kill, ErrorReturn], Any),
        (SubEffectPoint::TruncateTornTail, &[Kill, ErrorReturn], Any),
        (SubEffectPoint::SyncPrefix, &[Kill, ErrorReturn], Any),
        (
            SubEffectPoint::AmbientJobJoined,
            &[Kill, ErrorReturn],
            Windows,
        ),
        (SubEffectPoint::CreatedSuspended, &[Kill], Windows),
        (SubEffectPoint::PrivateJobAssigned, &[Kill], Windows),
        (SubEffectPoint::Resumed, &[Kill], Windows),
        (SubEffectPoint::ReaperStarted, &[Kill], Unix),
        (SubEffectPoint::PreExecPgidAndRegister, &[Kill], Unix),
        (SubEffectPoint::Exec, &[Kill], Unix),
        (SubEffectPoint::Registered, &[Kill], Unix),
    ];
    assert_eq!(expected.len(), SubEffectPoint::ALL.len());
    for (point, modes, platform) in expected {
        assert_eq!(point.modes(), *modes, "{point} modes");
        assert_eq!(point.platform(), *platform, "{point} platform");
        for mode in InjectionMode::ALL {
            assert_eq!(
                point.supports(*mode),
                modes.contains(mode),
                "{point} {mode:?}"
            );
        }
    }
    // Kill is all but universal: a coordinator can die anywhere, so a
    // point that did not support it would generally be one the framework
    // could not model a crash at. `WrittenFull` is the single exception,
    // and it is one because a kill there is already a required coordinate
    // under another point rather than because it cannot happen.
    // `structure` tables "kill entries for Written (torn ...;
    // complete-unsynced ...) and Synced" — two kill entries for an append
    // site — and "error-return entries for Written-partial-then-Err,
    // Written-full-then-flush-Err, and Synced-Err" — three. A kill at
    // `WrittenFull` leaves the complete-unsynced prefix `Written`'s kill
    // entry covers, so declaring the mode would require a third kill entry
    // the design does not table.
    for point in SubEffectPoint::ALL {
        if *point == SubEffectPoint::WrittenFull {
            assert_eq!(point.modes(), &[ErrorReturn]);
            continue;
        }
        assert!(point.supports(Kill), "{point}");
    }
    // Both modes and all three platforms are represented, so the two
    // tables above are crossings rather than constants.
    let modes: BTreeSet<InjectionMode> = SubEffectPoint::ALL
        .iter()
        .flat_map(|point| point.modes().iter().copied())
        .collect();
    assert_eq!(modes.len(), 2);
    let platforms: BTreeSet<Platform> = SubEffectPoint::ALL.iter().map(|p| p.platform()).collect();
    assert_eq!(platforms.len(), 3);
}

#[test]
fn the_sites_that_expose_points_are_the_ones_the_design_names() {
    let expected: &[(&str, &[SubEffectPoint])] = &[
        (
            "Event.OpenLog",
            &[
                SubEffectPoint::Create,
                SubEffectPoint::TruncateTornTail,
                SubEffectPoint::SyncPrefix,
            ],
        ),
        (
            "Event.AppendFirst",
            &[
                SubEffectPoint::Written,
                SubEffectPoint::WrittenFull,
                SubEffectPoint::Synced,
            ],
        ),
        (
            "Event.Append",
            &[
                SubEffectPoint::Written,
                SubEffectPoint::WrittenFull,
                SubEffectPoint::Synced,
            ],
        ),
        (
            "Event.AppendInformational",
            &[
                SubEffectPoint::Written,
                SubEffectPoint::WrittenFull,
                SubEffectPoint::Synced,
            ],
        ),
        ("Object.SnapshotCommitTree", &[SubEffectPoint::IdUnread]),
        ("Object.CandidateCommitTree", &[SubEffectPoint::IdUnread]),
        (
            "Process.Spawn",
            &[
                SubEffectPoint::AmbientJobJoined,
                SubEffectPoint::CreatedSuspended,
                SubEffectPoint::PrivateJobAssigned,
                SubEffectPoint::Resumed,
                SubEffectPoint::ReaperStarted,
                SubEffectPoint::PreExecPgidAndRegister,
                SubEffectPoint::Exec,
                SubEffectPoint::Registered,
            ],
        ),
    ];
    let named: BTreeSet<&str> = expected.iter().map(|(name, _)| *name).collect();
    for (name, points) in expected {
        let site = EffectSiteId::from_name(name).expect("a site the design names");
        assert_eq!(site.sub_effects(), *points, "{name}");
    }
    // Nothing else exposes one. `IdUnread` is "the two commit-tree sites"
    // and no other Object site, because the rest have no post-child prefix
    // the parent can stand in.
    for site in EffectSiteId::all() {
        if !named.contains(site.name().as_str()) {
            assert!(
                site.sub_effects().is_empty(),
                "{site} exposes points the design does not give it"
            );
        }
    }
    // The Legacy sites expose none: they carry no fault-registry
    // requirement, and a point would manufacture one.
    for site in [EventSite::LegacyOpenLog, EventSite::LegacyAppend] {
        assert!(EffectSiteId::Event(site).sub_effects().is_empty());
    }
    // Both injection modes are reachable through a real site, and so is a
    // kill-only point — the crossing the harness and registry range over.
    let append = EffectSiteId::Event(EventSite::AppendFirst);
    assert!(append.exposes(SubEffectPoint::Written, InjectionMode::Kill));
    assert!(append.exposes(SubEffectPoint::Written, InjectionMode::ErrorReturn));

    // `structure` names exactly two kill entries and three error-return
    // entries for an append site, and the three error-return cases are
    // distinct durable shapes: a partial line the next open truncates, a
    // complete unsynced line the barrier makes durable, and a synced line
    // whose sync reported failure. They are three *keys*, so a suite
    // cannot execute one and have the coordinate read as complete, and the
    // format cannot be handed both under one key without refusing the
    // second as a duplicate.
    for site in [
        EventSite::AppendFirst,
        EventSite::Append,
        EventSite::AppendInformational,
    ] {
        let site = EffectSiteId::Event(site);
        let kills: Vec<SubEffectPoint> = site
            .sub_effects()
            .iter()
            .copied()
            .filter(|point| point.supports(InjectionMode::Kill))
            .collect();
        let errors: Vec<SubEffectPoint> = site
            .sub_effects()
            .iter()
            .copied()
            .filter(|point| point.supports(InjectionMode::ErrorReturn))
            .collect();
        assert_eq!(
            kills,
            vec![SubEffectPoint::Written, SubEffectPoint::Synced],
            "{site} kill entries"
        );
        assert_eq!(
            errors,
            vec![
                SubEffectPoint::Written,
                SubEffectPoint::WrittenFull,
                SubEffectPoint::Synced,
            ],
            "{site} error-return entries"
        );
        // And the two written cases are different keys, so a registry
        // holding both is a registry rather than a duplicate.
        assert_ne!(
            EntryPhase::Point {
                point: SubEffectPoint::Written,
                mode: InjectionMode::ErrorReturn,
            },
            EntryPhase::Point {
                point: SubEffectPoint::WrittenFull,
                mode: InjectionMode::ErrorReturn,
            }
        );
    }
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    assert!(commit_tree.exposes(SubEffectPoint::IdUnread, InjectionMode::Kill));
    assert!(!commit_tree.exposes(SubEffectPoint::IdUnread, InjectionMode::ErrorReturn));
    assert!(!commit_tree.exposes(SubEffectPoint::Written, InjectionMode::Kill));
}

// -----------------------------------------------------------------------
// Residue classes
// -----------------------------------------------------------------------

#[test]
fn the_residue_class_is_registered_exactly_where_the_design_registers_it() {
    // "every Object site carries a registered residue class
    // ObjectResidue::Internal", and "the classifier is total over {None,
    // Internal, After} for every Object site and for
    // Worktree.Add/Snapshot.Add".
    let expected: BTreeSet<String> = ObjectSite::ALL
        .iter()
        .map(|site| EffectSiteId::Object(*site).name())
        .chain([
            EffectSiteId::Worktree(WorktreeSite::Add).name(),
            EffectSiteId::Worktree(WorktreeSite::AddStaging).name(),
            EffectSiteId::Snapshot(SnapshotSite::Add).name(),
        ])
        .collect();
    let actual: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| !site.residue_classes().is_empty())
        .map(|site| site.name())
        .collect();
    assert_eq!(actual, expected);
    for name in &actual {
        let site = EffectSiteId::from_name(name).expect("listed above");
        assert_eq!(site.residue_classes(), &[ResidueClass::ObjectInternal]);
        assert!(site.registers(ResidueClass::ObjectInternal), "{name}");
        assert!(
            !site.residue_elements().is_empty(),
            "{name} registers a class with nothing to construct"
        );
    }
    // A class is never an executed hook: its label is fixed, and the
    // classifier outcome it stands for is `Internal` and not the two the
    // classifier can also answer.
    assert_eq!(ResidueClass::ALL.len(), 1);
    assert_eq!(
        ResidueClass::ObjectInternal.label(),
        EvidenceLabel::RecoveryProven
    );
    assert_eq!(
        ResidueClass::ObjectInternal.classified_as(),
        ObjectResidue::Internal
    );
    assert_eq!(
        ObjectResidue::ALL.len(),
        3,
        "the classifier is total over three"
    );
}

#[test]
fn each_site_lists_the_residue_elements_its_own_command_can_leave() {
    use ResidueElement as X;
    // From each transaction's own residue description in the fault matrix.
    // The lists differ by command on purpose: a killed `commit-tree`
    // touches no index, so an `index.lock` in its list would be a residue
    // element nothing could ever construct there.
    let expected: &[(&str, &[ResidueElement])] = &[
        (
            "Object.CandidateStage",
            &[X::UnreferencedObject, X::TemporaryObjectFile, X::IndexLock],
        ),
        (
            "Object.CandidateWriteTree",
            &[X::UnreferencedObject, X::TemporaryObjectFile, X::IndexLock],
        ),
        (
            "Object.SnapshotCommitTree",
            &[X::UnreferencedObject, X::TemporaryObjectFile],
        ),
        (
            "Object.CandidateCommitTree",
            &[X::UnreferencedObject, X::TemporaryObjectFile],
        ),
        (
            "Object.ProposalCherryPick",
            &[
                X::UnreferencedObject,
                X::TemporaryObjectFile,
                X::IndexLock,
                X::CherryPickHead,
                X::MergeHead,
                X::MergeMsg,
                X::SequencerState,
            ],
        ),
        (
            "Object.RepairMaterialize",
            &[
                X::UnreferencedObject,
                X::TemporaryObjectFile,
                X::IndexLock,
                X::CherryPickHead,
            ],
        ),
        ("Worktree.Add", &[X::RegisteredUnpopulatedWorktree]),
        ("Worktree.AddStaging", &[X::RegisteredUnpopulatedWorktree]),
        ("Snapshot.Add", &[X::RegisteredUnpopulatedWorktree]),
    ];
    for (name, elements) in expected {
        let site = EffectSiteId::from_name(name).expect("a site with a residue class");
        assert_eq!(site.residue_elements(), *elements, "{name}");
    }
    // The lists are genuinely different: five distinct list lengths across
    // nine sites, so a `residue_elements` that answered one constant would
    // fail rather than pass.
    let lengths: BTreeSet<usize> = expected
        .iter()
        .map(|(_, elements)| elements.len())
        .collect();
    assert_eq!(lengths, BTreeSet::from([1, 2, 3, 4, 7]), "{lengths:?}");
    // Every element classifies `Internal`; that is what makes the answer a
    // class rather than a list of files.
    assert_eq!(ResidueElement::ALL.len(), 9);
    for element in ResidueElement::ALL {
        assert_eq!(
            element.classifies_as(),
            ObjectResidue::Internal,
            "{element:?}"
        );
    }
    // `ORIG_HEAD` is classifiable and is on no site's construction list:
    // the classifier's definition names it, the synthetic-construction list
    // does not, and this framework does not invent an element for a site to
    // have to build.
    let constructed: BTreeSet<ResidueElement> = EffectSiteId::all()
        .into_iter()
        .flat_map(|site| site.residue_elements().iter().copied())
        .collect();
    assert!(!constructed.contains(&ResidueElement::OrigHead));
    assert_eq!(constructed.len(), 8);
}

#[test]
fn a_residue_class_is_not_a_hook_phase() {
    // The type says so: an `EntryPhase::Residue` has no hook phase, and a
    // hook phase has no residue class. This is the first of the two places
    // the framework refuses to count a class as an execution — the second
    // is the format, below, which refuses the claim even when it is made.
    let class = EntryPhase::Residue {
        class: ResidueClass::ObjectInternal,
    };
    assert_eq!(class.hook_phase(), None);
    assert_eq!(class.residue_class(), Some(ResidueClass::ObjectInternal));
    assert_eq!(class.required_label(), EvidenceLabel::RecoveryProven);
    for phase in [
        EntryPhase::Before,
        EntryPhase::After,
        EntryPhase::Point {
            point: SubEffectPoint::Synced,
            mode: InjectionMode::ErrorReturn,
        },
    ] {
        assert!(phase.hook_phase().is_some(), "{phase}");
        assert_eq!(phase.residue_class(), None, "{phase}");
        assert_eq!(phase.required_label(), EvidenceLabel::ExecutionObserved);
    }
    // A no-execution record is neither: nothing ran, and nothing was left.
    assert_eq!(EntryPhase::NoExecution.hook_phase(), None);
    assert_eq!(EntryPhase::NoExecution.residue_class(), None);
    assert_eq!(
        EntryPhase::NoExecution.required_label(),
        EvidenceLabel::ExecutionObserved
    );
}

#[test]
fn only_the_three_sites_a_fast_sequence_skips_may_record_that_they_did_not_run() {
    let skipped: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.skipped_on_fast_path())
        .map(|site| site.name())
        .collect();
    assert_eq!(
        skipped,
        BTreeSet::from([
            "Worktree.AddStaging".to_owned(),
            "Object.ProposalCherryPick".to_owned(),
            "Ref.PinPrepared".to_owned(),
        ]),
        "`structure` names exactly these three as asserted-not-executed"
    );
}

#[test]
fn the_ledger_rows_hosts_and_classes_are_spelt_as_the_design_spells_them() {
    // Three `name()` functions whose text nothing in this family compared
    // with a literal. Every assertion elsewhere is between two enum values,
    // and the wire forms are serde's own renames, so all three could answer
    // anything: a `ResourceRow` mis-spelt here reaches a reader through a
    // `RegistryError`, a `BijectionFailure` and every assertion message in
    // this file, and the ledger it names is `decisions.resource_accounting`.
    let rows: &[(ResourceRow, &str)] = &[
        (ResourceRow::R9, "R9"),
        (ResourceRow::R10, "R10"),
        (ResourceRow::R11, "R11"),
        (ResourceRow::R12, "R12"),
        (ResourceRow::R17, "R17"),
        (ResourceRow::R18, "R18"),
        (ResourceRow::R19, "R19"),
        (ResourceRow::R21, "R21"),
        (ResourceRow::R22, "R22"),
        (ResourceRow::R23, "R23"),
        (ResourceRow::R24, "R24"),
        (ResourceRow::R25, "R25"),
        (ResourceRow::R26, "R26"),
        (ResourceRow::R27, "R27"),
        (ResourceRow::R28, "R28"),
    ];
    assert_eq!(rows.len(), ResourceRow::ALL.len());
    for (row, spelling) in rows.iter().copied() {
        assert_eq!(row.name(), spelling, "{row:?}");
        // Display is the name and not a second spelling of it.
        assert_eq!(row.to_string(), spelling, "{row:?}");
    }
    let spellings: BTreeSet<&str> = ResourceRow::ALL.iter().map(|row| row.name()).collect();
    assert_eq!(spellings.len(), rows.len(), "two rows share an id");

    // `Host` names reach a reader through every per-host assertion message in
    // this file, and the two are the whole of the type.
    assert_eq!(Host::Windows.name(), "windows");
    assert_eq!(Host::Unix.name(), "unix");
    assert_eq!(Host::Windows.to_string(), "windows");
    assert_eq!(Host::Unix.to_string(), "unix");
    assert_ne!(Host::Windows.name(), Host::Unix.name());

    // The class's name is the classifier outcome it stands for, spelt as the
    // packet spells it, and is what `RegistryError::ResidueClaimsExecution`
    // and `NoSuchResidueClass` put in front of a reader. It is not the wire
    // form, which serde renames.
    assert_eq!(
        ResidueClass::ObjectInternal.name(),
        "ObjectResidue::Internal"
    );
    assert_eq!(
        EntryPhase::Residue {
            class: ResidueClass::ObjectInternal,
        }
        .to_string(),
        "ObjectResidue::Internal",
        "the entry phase displays as the class it is about"
    );
}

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
