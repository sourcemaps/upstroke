use super::*;

pub(super) fn run_regions_overlap_component_wise_and_repo_wide_overlaps_everything() {
    let sensitive = PathPolicy {
        case_fold: false,
        ..path_policy()
    };
    let folding = path_policy();

    for (left, right, overlaps) in [
        ("src/foo", "src/foo", true),
        ("src/foo", "src/foo/bar.rs", true),
        ("src/foo/bar.rs", "src/foo", true),
        ("src/foo", "src/foobar", false),
        ("src/foobar", "src/foo", false),
        ("src/foo", "src/bar", false),
        ("src", "docs", false),
        ("src/foo/", "src/foo", true),
        ("", "src/foo", true),
    ] {
        assert_eq!(
            regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &sensitive),
            overlaps,
            "`{left}` against `{right}`"
        );
    }

    for (left, right) in [("src/Zebra", "src/zebra"), ("src/ÜBER", "src/über")] {
        assert!(
            !regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &sensitive),
            "`{left}` and `{right}` are two files where case is significant"
        );
        assert!(
            regions_overlap(&prefixes(&[left]), &prefixes(&[right]), &folding),
            "`{left}` and `{right}` are one file where it is not"
        );
    }

    for other in [PathSet::RepoWide, prefixes(&[]), prefixes(&["src/foo"])] {
        assert!(regions_overlap(&PathSet::RepoWide, &other, &folding));
        assert!(regions_overlap(&other, &PathSet::RepoWide, &folding));
    }
    assert!(!regions_overlap(
        &prefixes(&[]),
        &prefixes(&["src/foo"]),
        &folding
    ));

    assert!(regions_overlap(
        &prefixes(&["docs", "src/foo"]),
        &prefixes(&["build.rs", "src/foo/bar.rs"]),
        &folding
    ));
}

pub(super) fn run_an_ordinary_candidate_waits_for_any_lineage_and_a_member_only_for_older_ones() {
    let policy = path_policy();
    let mut leases = LeaseTable::new();
    leases.grant(
        LeaseOwner::Lineage { root: ZETA },
        prefixes(&["src/shared"]),
    );
    leases.grant(LeaseOwner::Lineage { root: MID }, prefixes(&["src/shared"]));
    assert_eq!(leases.lineage(ZETA).expect("older").age, 0);
    assert_eq!(leases.lineage(MID).expect("younger").age, 1);

    let entry = |lineage_root: Option<TaskKey>| QueueEntry {
        candidate: candidate_of(ALPHA, 0),
        paths: prefixes(&["src/shared/thing.rs"]),
        lineage_root,
        verification_deferred: false,
        defers: 0,
        sequence: None,
    };
    let never_parked = |_: TaskKey| false;

    assert_eq!(
        CandidateQueue::ineligible(&entry(None), &never_parked, &leases, &policy),
        Some(Ineligible::InsideLineage { root: ZETA }),
        "an ordinary candidate waits for the oldest lineage it overlaps"
    );
    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(ZETA)), &never_parked, &leases, &policy),
        None,
        "the oldest lineage's own member is not held back by the lineage it belongs to"
    );
    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(MID)), &never_parked, &leases, &policy),
        Some(Ineligible::BehindOlderLineage { root: ZETA }),
        "a younger lineage's member waits for the older one"
    );

    assert_eq!(
        CandidateQueue::ineligible(&entry(Some(ZETA)), &|key| key == ALPHA, &leases, &policy),
        Some(Ineligible::AwaitingInput)
    );
    let deferred = QueueEntry {
        verification_deferred: true,
        ..entry(Some(ZETA))
    };
    assert_eq!(
        CandidateQueue::ineligible(&deferred, &never_parked, &leases, &policy),
        Some(Ineligible::VerificationDeferred)
    );

    let elsewhere = QueueEntry {
        paths: prefixes(&["docs/guide.md"]),
        ..entry(None)
    };
    assert_eq!(
        CandidateQueue::ineligible(&elsewhere, &never_parked, &leases, &policy),
        None
    );
}

pub(super) fn run_a_lineage_lease_only_ever_grows_and_a_released_one_is_gone() {
    let policy = path_policy();
    let mut leases = LeaseTable::new();
    leases.widen_lineage(ZETA, &prefixes(&["src/a"]));
    leases.widen_lineage(ZETA, &prefixes(&["src/b", "src/a"]));
    let held = leases.lineage(ZETA).expect("the lineage");
    let mut paths: Vec<&str> = held
        .paths
        .prefixes()
        .expect("bounded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        vec!["src/a", "src/b"],
        "widening is a union, not an append"
    );

    leases.widen_lineage(ZETA, &PathSet::RepoWide);
    assert!(
        leases
            .lineage(ZETA)
            .expect("the lineage")
            .paths
            .is_repo_wide()
    );
    leases.widen_lineage(ZETA, &prefixes(&["src/a"]));
    assert!(
        leases
            .lineage(ZETA)
            .expect("the lineage")
            .paths
            .is_repo_wide()
    );

    let mut table = LeaseTable::new();
    let owner = LeaseOwner::Generation {
        key: ZETA,
        generation: GenerationId(0),
    };
    table.grant(owner, prefixes(&["src/foo"]));
    assert!(!table.overlaps_another(owner, &prefixes(&["src/foo/bar.rs"]), &policy));
    assert!(table.overlaps_another(
        LeaseOwner::Generation {
            key: ALPHA,
            generation: GenerationId(0)
        },
        &prefixes(&["src/foo/bar.rs"]),
        &policy
    ));
    assert!(!table.any_candidate_or_lineage());
    table.grant(
        LeaseOwner::Candidate {
            key: ZETA,
            generation: GenerationId(0),
        },
        prefixes(&["src/foo"]),
    );
    assert!(table.any_candidate_or_lineage());
    table.release(LeaseOwner::Candidate {
        key: ZETA,
        generation: GenerationId(0),
    });
    assert!(!table.any_candidate_or_lineage());
    table.release(LeaseOwner::Lineage { root: MID });
    assert!(!table.holds(LeaseOwner::Lineage { root: MID }));
}

pub(super) fn run_a_generations_holding_decides_the_disposition_its_settlements_record() {
    for (lease, survives, expected) in [
        (
            GenerationLease::Own,
            true,
            LeaseDisposition::PredictedRetained,
        ),
        (
            GenerationLease::Own,
            false,
            LeaseDisposition::PredictedReleased,
        ),
        (
            GenerationLease::InheritedLineage { root: ZETA },
            true,
            LeaseDisposition::LineageHeld,
        ),
        (
            GenerationLease::InheritedLineage { root: ZETA },
            false,
            LeaseDisposition::LineageHeld,
        ),
    ] {
        assert_eq!(lease.expected(survives), expected, "{lease:?} / {survives}");
    }
}

pub(super) fn run_a_predicted_region_is_the_literal_prefix_of_every_hint() {
    let registry = started().registry().expect("started").clone();
    let zeta = registry.get(ZETA).expect("zeta");
    assert_eq!(
        predicted_region(zeta),
        prefixes(&["src/Zebra"]),
        "a trailing separator is not part of the prefix"
    );
    let alpha = registry.get(ALPHA).expect("alpha");
    assert_eq!(
        predicted_region(alpha),
        prefixes(&["src/alpha"]),
        "the literal prefix stops at the first metacharacter"
    );
    let mid = registry.get(MID).expect("mid");
    assert_eq!(predicted_region(mid), prefixes(&["src/mid", "build.rs"]));

    let mut hintless = zeta.clone();
    hintless.spec.path_hints.clear();
    assert!(predicted_region(&hintless).is_repo_wide());
    for unsafe_hint in ["*.rs", "**/mod.rs", "/", "{a,b}/c"] {
        let mut entry = zeta.clone();
        entry.spec.path_hints = vec![unsafe_hint.to_owned()];
        assert!(
            predicted_region(&entry).is_repo_wide(),
            "`{unsafe_hint}` bounds nothing and must classify repo-wide"
        );
    }
    let mut windows = zeta.clone();
    windows.spec.path_hints = vec!["src\\Zebra\\mod.rs".to_owned()];
    assert!(
        predicted_region(&windows).is_repo_wide(),
        "a backslash is an escape under the frozen grammar on one platform and a separator on \
         the other, so a hint carrying one bounds nothing either way"
    );
}
