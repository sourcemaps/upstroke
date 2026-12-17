#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The two commit-tree funnels had no [`Primitive`] variant, so no in-funnel
/// walk ran for them: `revalidate` proved the managed base a real directory
/// *before* the `Before` hook and nothing proved it again, and a base
/// exchanged for a link at the hook was followed — the commit landing in the
/// repository the link named. They are in the table now, and the walk they
/// inherit refuses the exchange.
///
/// Witnessed against the unrepaired code: with the `revalidate_acted_through`
/// call removed from `commit_tree`, `snapshot_commit_tree` returns `Ok` and
/// the object it names is one the victim holds and the managed repository
/// does not.
///
/// **The base is named in the spelling the manager holds, not the fixture's.**
/// `derive` stores `canonical_prefix(base)` and the walk refuses `&self.base`,
/// so the canonical spelling is the one the refusal carries, while the
/// fixture's is whatever `std::env::temp_dir()` answered. The two differ
/// wherever the temporary directory is spelled through something
/// canonicalization resolves, and there a comparison with the fixture's
/// spelling fails however right the refusal is. The hosted `windows-latest`
/// lane's `TEMP` is `C:\Users\RUNNER~1\…`, an 8.3 alias, and this test failed
/// on that lane in merge-queue run 36173430383, whose log ends before any
/// panic text; `a_base_derived_from_its_8dot3_spelling_is_refused_under_the_spelling_the_manager_holds`
/// builds that case on a lane whose `TEMP` is spelled long.
#[test]
fn the_commit_tree_funnels_refuse_a_base_exchanged_at_the_before_hook() {
    for (site, label) in [
        (ObjectSite::SnapshotCommitTree, "snapshot"),
        (ObjectSite::CandidateCommitTree, "candidate"),
    ] {
        let fixture = Fixture::created(&format!("commit-tree-base-{label}"));
        let victim = victim_clone(&fixture, "victim-repo");
        let objects_before = all_objects(&victim);

        let error = exchange_the_base_at_a_commit_tree_funnel(
            &fixture,
            &fixture.manager,
            &fixture.base,
            site,
            &victim,
        );
        assert_the_refusal_names_the_held_base(label, &fixture.manager, &error);
        assert_eq!(
            all_objects(&victim),
            objects_before,
            "{label}: no object was written into the repository the link named"
        );
    }
}

/// The staging name carries no part of the record's name, so a slot at the
/// old maximum still lands: a 207-byte task key gives a 224-byte intent name,
/// and the previous `.<intent>.<ULID>.tmp` staging name was 256 bytes, one
/// over `NAME_MAX`.
#[test]
fn a_slot_name_at_the_old_maximum_still_lands_its_intent() {
    let fixture = Fixture::created("long-key");
    let key = "a".repeat(207);
    let slot = fixture.task(&key, 1);
    assert_eq!(
        slot.intent_name().len(),
        224,
        "the premise: the intent name is at the old maximum"
    );
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("a valid slot name at the old maximum lands");
    assert!(fixture.manager.intent_path(&slot).is_file());
    assert_eq!(
        fixture.manager.intents().expect("intents"),
        vec![slot],
        "and the record is listed"
    );
}

#[test]
fn a_root_inside_a_repository_worktree_refuses() {
    let fixture = Fixture::new("root-inside");
    // The private root *is* the repository checkout: the execution root
    // would then live inside a worktree of the repository it manages.
    let error = WorkspaceManager::derive(
        &fixture.base,
        &fixture.base,
        "01KZSWEEP00000000000000003",
        "inc-1",
    )
    .expect_err("a root inside a repository worktree refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("inside the repository worktree"),
        "the refusal must name its reason: {message}"
    );
}

#[test]
fn a_foreign_repository_worktree_inside_the_root_refuses() {
    let fixture = Fixture::created("worktree-inside");
    let intruder = fixture.manager.execution_root().join("intruder");
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &intruder.to_string_lossy(),
            &fixture.head,
        ],
    );
    let error = fixture
        .manager
        .revalidate()
        .expect_err("a foreign worktree inside the root refuses");
    let message = refusal_of(&error);
    assert!(
        message.contains("is inside it"),
        "the refusal must name its reason: {message}"
    );

    // And the manager's own slots are not foreign, which is the half a
    // literal reading of the sentence would get wrong.
    git(
        &fixture.base,
        &["worktree", "remove", "--force", &intruder.to_string_lossy()],
    );
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    fixture
        .manager
        .revalidate()
        .expect("the manager's own worktree is not a foreign one");
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slot)
        .expect("remove");
}

/// The census's own positive control (§12: "every census … carries a positive
/// control that injects one violation and sees the expected failure").
///
/// The violation is the thing `every_slot_taking_primitive_refuses_a_hostile_slot_name`
/// in `tests.rs` exists to catch: a slot-taking
/// fallible `pub fn` that no arm names. The two negative cases are the two
/// shapes that reach the split needle without being code — a block comment
/// and a raw string literal, both of which can carry a real newline followed
/// by four spaces — and they are why the scan blanks before counting.
#[test]
fn the_slot_primitive_scan_reads_code_and_never_prose() {
    let code = "\n    pub fn newly_added(&self, slot: &Slot) -> Result<(), UpstrokeError> {\n        Ok(())\n    }\n";

    let (found, seen) = slot_taking_fallible_primitives_in(code);
    assert_eq!(seen, 1, "the scan examined the injected signature");
    assert!(
        found.contains("newly_added"),
        "the injected violation must be reported, or this census cannot fail: {found:?}"
    );

    for (what, prose) in [
        ("a block comment", format!("/*{code}*/\n")),
        (
            "a raw string literal",
            format!("const S: &str = r\"{code}\";\n"),
        ),
    ] {
        let (found, seen) = slot_taking_fallible_primitives_in(&prose);
        assert_eq!(
            (found.len(), seen),
            (0, 0),
            "{what} is prose, not a method of this module: {found:?}"
        );
    }
}

/// `slice_contract.invariants_introduced[1]`: "worktree and snapshot
/// intents **synced before** the add".
///
/// `WriteIntent` and `Add` are separate sites — each carries its own hooks
/// and the cancellation clause is stated per clause — so no single funnel
/// body can order them. That makes the ordering a *caller's* obligation,
/// and an unchecked obligation is one the first schema-4 caller in PR7–PR10
/// can drop silently: the add succeeds, and the worktree it created is
/// invisible to `reclaim_intents`, which walks intents. The second half of
/// this test is the consequence the refusal exists to prevent.
#[test]
fn an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered() {
    let fixture = Fixture::created("add-without-intent");
    let slots = [
        fixture.task("alpha", 1),
        Slot::Staging { sequence: 7 },
        Slot::Snapshot {
            name: SnapshotName::gates(0, 1, 1),
        },
    ];
    assert_eq!(
        slots
            .iter()
            .map(Slot::add_site)
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "one slot per add site: Worktree.Add, Worktree.AddStaging, Snapshot.Add"
    );

    for slot in &slots {
        let path = fixture.manager.slot_path(slot);
        let error = fixture
            .manager
            .add_worktree(&mut NoHooks, slot, &fixture.head)
            .expect_err("an add with no durable intent refuses");
        let message = refusal_of(&error);
        assert!(
            message.contains("durable intent"),
            "the refusal must name its reason: {message}"
        );
        assert!(!path.exists(), "and no worktree directory was created");
        assert!(
            fixture
                .manager
                .worktree_records()
                .expect("records")
                .iter()
                .all(|record| record.path() != path),
            "and nothing was registered with Git either"
        );

        // The same add, with the intent durable, succeeds — so the refusal
        // is about the ordering and not about the slot.
        fixture
            .manager
            .write_intent(&mut NoHooks, slot)
            .expect("intent");
        fixture
            .manager
            .add_worktree(&mut NoHooks, slot, &fixture.head)
            .expect("the same add once the intent is durable");
        assert!(path.exists());
    }

    // And the reason: every worktree the manager created is reachable from
    // an intent, so reclaim finds all three.
    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("reclaim");
    assert_eq!(
        reclaimed.slots.iter().collect::<BTreeSet<_>>(),
        slots.iter().collect::<BTreeSet<_>>(),
        "reclaim walks intents, so an add without one would leave a worktree it never sees"
    );
    for slot in &slots {
        assert!(!fixture.manager.slot_path(slot).exists());
    }
}

#[test]
fn a_symbolic_ref_is_refused_without_touching_the_victim() {
    let fixture = Fixture::created("symbolic-ref");
    git(
        &fixture.base,
        &["symbolic-ref", "refs/upstroke/sym", "refs/heads/main"],
    );
    let before = git(&fixture.base, &["rev-parse", "refs/heads/main"]);

    for attempt in [
        fixture.manager.create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            "refs/upstroke/sym",
            &fixture.head,
        ),
        fixture.manager.delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            "refs/upstroke/sym",
            &fixture.head,
        ),
        // The CAS arm, which `ref_rules` names beside the other two and
        // which this loop did not drive. `--no-deref` on all three
        // invocations is unreachable defence in depth *because* this guard
        // runs first, so the guard is the thing that has to be complete —
        // and it was covering two of the three primitives it protects.
        fixture.manager.compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            "refs/upstroke/sym",
            &fixture.head,
            &fixture.seed,
        ),
    ] {
        let message = refusal_of(&attempt.expect_err("a symbolic ref refuses"));
        assert!(
            message.contains("symbolic ref") && message.contains("INV-17"),
            "the refusal must name its reason: {message}"
        );
    }
    assert_eq!(
        git(&fixture.base, &["rev-parse", "refs/heads/main"]),
        before,
        "and the victim is untouched"
    );
    assert_eq!(
        git(&fixture.base, &["symbolic-ref", "refs/upstroke/sym"]),
        "refs/heads/main",
        "and the symbolic ref itself is untouched"
    );
}

#[test]
fn a_checked_out_ref_is_refused_before_any_publication() {
    let fixture = Fixture::created("checked-out");
    let message = refusal_of(
        &fixture
            .manager
            .assert_publishable("refs/heads/main")
            .expect_err("a checked-out ref refuses"),
    );
    assert!(
        message.contains("checked out in the worktree"),
        "the refusal must name its reason: {message}"
    );
    fixture
        .manager
        .assert_publishable("refs/heads/upstroke/run-1")
        .expect("a ref no worktree has checked out is publishable");
}

/// A compare-and-swap honours the **caller's recorded** expected-old, not
/// a fresh reading of the ref (`PR5-WORKSPACE-030`).
///
/// `invariants[16].recovery`: "symbolic or **substituted** refs refuse".
/// The suite owns a "wrong expected-old refuses" assertion but drives it
/// through `delete_ref_expected_old`, never through the CAS; and the CAS's
/// two production callers both pass the true current value, so a body that
/// replaced the caller's recorded SHA with a fresh reread produced the
/// identical argument every time it ran. The distinguishing manipulation is
/// a **third** SHA substituted between the caller recording expected-old
/// and the swap — under it, a self-oracle sees its own reading as current
/// and overwrites another writer's value.
#[test]
fn a_compare_and_swap_refuses_a_ref_substituted_since_the_caller_recorded_it() {
    let fixture = Fixture::created("cas-substituted");
    let name = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateIntegration,
            name,
            &fixture.head,
        )
        .expect("create");
    // What the caller recorded, before anyone else touched the ref.
    let recorded = fixture.head.clone();

    // A third value, from a writer this caller never saw.
    git(&fixture.base, &["update-ref", name, &fixture.side]);
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.side.clone()),
        "the ref really was substituted"
    );
    assert_ne!(recorded, fixture.side);

    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &recorded,
            &fixture.seed,
        )
        .expect_err("a substituted ref refuses the swap");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.side.clone()),
        "and the other writer's value is untouched: {error}"
    );

    // The same swap against the true current value succeeds, so the
    // refusal above is about the substitution and not about the primitive.
    fixture
        .manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.side,
            &fixture.seed,
        )
        .expect("expected-old matching the current value swaps");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.seed.clone())
    );
}

/// CAS-1 (the follow-up B record, `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`,
/// §9.21): a compare-and-swap's publishability re-check
/// waits through the call's own hooks. `integrate::publish` hands the swap the
/// topology coordinator's hooks, whose wait answers the coordinator's messages
/// (§9.13, R1). At `4253b2ca` the re-check asked the hook-less
/// `assert_publishable`, so its waits slept on the calling thread, and the
/// tear, which only a wait made through the hooks mends here, held the swap to
/// its deadline. The re-check waits to the production deadline (the record's
/// §9.31, B14), so it asks for the wait after its first failed attempt only
/// if time remains when it reads its clock after that attempt's veto and
/// count. If the deadline has passed by then, wherever the time went (the
/// attempt, its veto, the count, or its thread descheduled), it asks for no
/// wait: it makes its final attempt, or refuses if the failed attempt was
/// already its final one (the record's §9.32 and §9.34).
#[test]
fn a_swaps_publishability_recheck_waits_through_the_calls_hooks() {
    let fixture = Fixture::created("cas1-recheck-waits");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let (name, admin) = an_integration_ref_beside_a_torn_registration(&fixture);
    let mut hooks = WaitsOutATear::mending(admin);
    let slept = super::fixture::slept_pauses();

    fixture
        .manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.head,
            &fixture.seed,
        )
        .expect("the re-check passes once a wait made through the call's hooks mended the tear");

    assert!(
        hooks.pauses >= 1,
        "the re-check met the tear and waited through the call's hooks"
    );
    assert_eq!(
        super::fixture::slept_pauses(),
        slept,
        "no wait of the re-check slept on the calling thread"
    );
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.seed.clone()),
        "and the swap moved the ref"
    );
}

/// CAS-1, the stop: a wait of the re-check that ends its access ends the swap
/// there, with the wait's own error, before the swap's funnel opens, so the
/// ref is not moved. The topology coordinator's wait ends so once a shutdown
/// it answered has ended its command (§9.16, I2-1). At `4253b2ca` the
/// re-check never reached the hooks, and the swap refused at the access's
/// deadline with the registry's error instead. The re-check waits to the
/// production deadline (the record's §9.31, B14), so it reaches the wait that
/// ends it only if time remains when it reads its clock after its first failed
/// attempt's veto and count. If the deadline has passed by then, wherever the
/// time went (the attempt, its veto, the count, or its thread descheduled), no
/// wait is asked for: the final attempt is made, or was the failed one, and if
/// it fails the access refuses without the wait (the record's §9.32 and §9.34).
#[test]
fn a_wait_that_ends_a_swaps_publishability_recheck_moves_no_ref() {
    const ENDS: &str = "the command ended while the re-check waited";
    let fixture = Fixture::created("cas1-recheck-ends");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let (name, admin) = an_integration_ref_beside_a_torn_registration(&fixture);
    let mut hooks = WaitsOutATear {
        ends: Some(ENDS),
        ..WaitsOutATear::mending(admin)
    };

    let error = fixture
        .manager
        .compare_and_swap_ref(
            &mut hooks,
            RefSite::CompareAndSwapIntegration,
            name,
            &fixture.head,
            &fixture.seed,
        )
        .expect_err("a wait that ends the access ends the swap");

    assert!(
        matches!(&error, UpstrokeError::Refused { message } if message == ENDS),
        "the swap ends with the wait's own error: {error:?}"
    );
    assert_eq!(hooks.pauses, 1, "the access stopped at its first wait");
    assert!(
        hooks.phases.is_empty(),
        "the swap's funnel never opened: {:?}",
        hooks.phases
    );
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and the ref is where it was"
    );
}

/// CAS-1's census (the record's §9.21): no function of this module that takes
/// hooks reaches a registry wait that sleeps by default. Every wait of a
/// registry access a call makes goes through the hooks the caller passed,
/// which the topology coordinator makes answer its messages (§9.13, R1). At
/// `4253b2ca` it named one function, `compare_and_swap_ref`, whose
/// publishability re-check asked the hook-less `assert_publishable`.
#[test]
fn no_function_that_takes_hooks_reaches_a_registry_wait_that_sleeps_by_default() {
    let sources = this_modules_sources();
    let files: BTreeSet<&Path> = sources.iter().map(|(file, _)| file.as_path()).collect();
    assert!(
        files.contains(Path::new("workspace_manager.rs")),
        "the census reads the parent: {files:?}"
    );
    for child in ["hooks", "worktree", "snapshot_ref", "object", "residue"] {
        assert!(
            files.contains(child_module_path(child).as_path()),
            "the census reads the declared child `{child}`: {files:?}"
        );
    }
    assert!(
        !files.contains(child_module_path("tests").as_path())
            && !files.contains(child_module_path("fixture").as_path()),
        "a test-only child is not production code: {files:?}"
    );
    let texts: Vec<&str> = sources.iter().map(|(_, text)| text.as_str()).collect();
    let census = hooks_routing_census(&texts);
    assert!(
        census.read > 200,
        "the census read this module's functions rather than nothing: {}",
        census.read
    );
    for hookless in [
        "revalidate",
        "worktree_records",
        "assert_publishable",
        "proposal_state",
        "changed_paths",
        "commit_parent",
        "commit_tree_sha",
        "quiescence",
    ] {
        assert!(
            census.sleeping.contains(hookless),
            "the census reads `{hookless}`, a hook-less entry point it exists to keep out of \
             every call that takes hooks, as reaching a sleeping wait: {:?}",
            census.sleeping
        );
    }
    for hooked in [
        "compare_and_swap_ref",
        "write_intent",
        "add_worktree",
        "remove_worktree",
        "assert_publishable_pausing",
        "funnel_lending",
    ] {
        assert!(
            census.hooked.contains(hooked),
            "the census reads `{hooked}` as taking hooks"
        );
    }
    assert!(
        census.violations.is_empty(),
        "these functions take hooks and reach a registry wait that sleeps by default, so on the \
         topology coordinator that wait sleeps on its thread: {:?}",
        census.violations
    );
}

/// The census's own positive control (§12): the violation it exists for, put
/// back into the live source, and two more shapes; and the same violation as
/// prose, which it does not count.
#[test]
fn the_hooks_routing_census_reports_a_swap_that_drops_its_hooks() {
    let sources = this_modules_sources();
    let routed = "        self.assert_publishable_pausing(hooks, refname)?;\n        \
                  refuse_new(refname, new)?;\n";
    let texts: Vec<String> = sources
        .iter()
        .map(|(file, text)| {
            if file == Path::new("workspace_manager/refs.rs") {
                assert_eq!(
                    text.matches(routed).count(),
                    1,
                    "the swap's routed re-check is spelt once in the live source"
                );
                text.replacen(
                    routed,
                    "        self.assert_publishable(refname)?;\n        refuse_new(refname, new)?;\n",
                    1,
                )
            } else {
                text.clone()
            }
        })
        .collect();
    let dropped: Vec<&str> = texts.iter().map(String::as_str).collect();
    assert_eq!(
        hooks_routing_census(&dropped).violations,
        BTreeSet::from(["compare_and_swap_ref".to_owned()]),
        "the swap that asks the hook-less check is reported, and nothing else"
    );

    let through_a_helper = "impl M {\n    fn checked(&self) -> R {\n        self.revalidate()\n    }\n    pub fn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n        self.checked()?;\n        funnel(hooks, S, || Ok(()))\n    }\n    pub fn revalidate(&self) -> R {\n        self.revalidate_with(&mut sleep_for)\n    }\n}\n";
    assert_eq!(
        hooks_routing_census(&[through_a_helper]).violations,
        BTreeSet::from(["primitive".to_owned()]),
        "a hook-less wait reached through a helper is reported at the function that took hooks"
    );
    let handed_none = "fn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n    self.revalidate_pausing(&mut NoHooks)?;\n    funnel(hooks, S, || Ok(()))\n}\n";
    assert_eq!(
        hooks_routing_census(&[handed_none]).violations,
        BTreeSet::from(["primitive".to_owned()]),
        "a pausing twin handed no hooks is reported"
    );
    let the_seam = "fn registry_pause(&mut self, pause: Duration) -> R {\n    super::sleep_for(pause)\n}\nfn primitive(&self, hooks: &mut dyn EffectHooks) -> R {\n    self.revalidate_with(&mut |pause| hooks.registry_pause(pause))\n}\n";
    assert!(
        hooks_routing_census(&[the_seam]).violations.is_empty(),
        "a wait asked of the caller's hooks is the routing itself, whatever their default does"
    );

    for (what, prose) in [
        ("a block comment", format!("/*\n{handed_none}*/\n")),
        (
            "a raw string literal",
            format!("const S: &str = r\"{handed_none}\";\n"),
        ),
    ] {
        let census = hooks_routing_census(&[prose.as_str()]);
        assert!(
            census.violations.is_empty() && census.read == 0,
            "{what} is prose, not a function of this module: {:?}",
            census.violations
        );
    }
}

/// The direct-ref reader refuses a **symbolic ref that resolves to the
/// expected object** (`PR5-WORKSPACE-031`).
///
/// `ref_rules`: "all refs **direct** … symbolic refs refused". Every call
/// of `direct_ref_target` in this file is on a ref the fixture created with
/// `create_ref_zero_old`, so the reader was never once pointed at a
/// symbolic ref; the one test that builds a symbolic ref reads its victim
/// back through a raw `git symbolic-ref` helper instead. The case that
/// separates a non-dereferencing `show-ref --verify` from a dereferencing
/// `rev-parse --verify` is exactly the one never constructed: an indirection
/// that yields the **right** object, and so hides itself.
#[test]
fn a_symbolic_ref_that_resolves_to_the_expected_object_is_still_refused() {
    let fixture = Fixture::created("symbolic-reader");
    let direct = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    let symbolic = "refs/upstroke/runs/run-1/integration";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            direct,
            &fixture.head,
        )
        .expect("create the direct ref");
    git(&fixture.base, &["symbolic-ref", symbolic, direct]);
    assert_eq!(
        git(&fixture.base, &["rev-parse", "--verify", symbolic]),
        fixture.head,
        "dereferencing yields exactly the object a caller expects, which is what              makes this the hiding case"
    );

    let error = refusal_of(
        &fixture
            .manager
            .direct_ref_target(symbolic)
            .expect_err("a symbolic ref is not a direct one, whatever it resolves to"),
    );
    assert!(
        error.contains("symbolic"),
        "the refusal must name its reason: {error}"
    );
    // And the direct ref beside it still reads back, so the reader has not
    // simply stopped working.
    assert_eq!(
        fixture.manager.direct_ref_target(direct).expect("read"),
        Some(fixture.head.clone())
    );
}

#[test]
fn refs_are_created_zero_old_and_moved_or_deleted_only_expected_old() {
    let fixture = Fixture::created("ref-rules");
    let name = "refs/upstroke/runs/run-1/candidates/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, name, &fixture.head)
        .expect("zero-old creation");
    assert_eq!(
        fixture
            .manager
            .direct_ref_target(name)
            .expect("read the ref"),
        Some(fixture.head.clone())
    );

    fixture
        .manager
        .create_ref_zero_old(&mut NoHooks, RefSite::CreateCandidates, name, &fixture.seed)
        .expect_err("zero-old refuses a ref that already exists");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and leaves it where it was"
    );

    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            name,
            &fixture.seed,
        )
        .expect_err("a wrong expected-old refuses");
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and leaves it where it was"
    );

    fixture
        .manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            name,
            &fixture.head,
        )
        .expect("the right expected-old deletes");
    assert_eq!(fixture.manager.direct_ref_target(name).expect("read"), None);
}

/// The trap this project's guard exists for: a fix that introduces a
/// defect. `git update-ref -d <ref> 0{40}` **succeeds and deletes**,
/// because the null id means "must not exist"; a primitive that passed it
/// through would perform an unconditional delete under a name that
/// promises expected-old.
#[test]
fn the_null_object_id_is_never_an_expected_old_value() {
    let fixture = Fixture::created("null-old");
    let name = "refs/upstroke/runs/run-1/candidate-prepared/kalpha/1";
    fixture
        .manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::PinCandidatePrepared,
            name,
            &fixture.head,
        )
        .expect("pin");

    for null in ["0".repeat(40), "0".repeat(64)] {
        let message = refusal_of(
            &fixture
                .manager
                .delete_ref_expected_old(&mut NoHooks, RefSite::DeleteCandidatePin, name, &null)
                .expect_err("the null expected-old refuses"),
        );
        assert!(
            message.contains("null object id") && message.contains("INV-17"),
            "the refusal must name its reason: {message}"
        );
    }
    assert_eq!(
        fixture.manager.direct_ref_target(name).expect("read"),
        Some(fixture.head.clone()),
        "and the pin is still there"
    );

    // The measurement this refusal is derived from: raw Git really does
    // delete on the null id, so the refusal is guarding a live hazard and
    // not a hypothetical one.
    let raw = git_out(
        &fixture.base,
        &["update-ref", "--no-deref", "-d", name, &"0".repeat(40)],
    );
    assert!(
        raw.status.success()
            && fixture
                .manager
                .direct_ref_target(name)
                .expect("read")
                .is_none(),
        "raw `git update-ref -d <ref> 0{{40}}` deletes unconditionally; that is why the \
             primitive refuses it"
    );
}

/// The other side of the same trap (`PR126-OBJECT-NEW-SIDE-ACCEPTS-NULL-ID`):
/// a null **new** value means "must not exist afterwards", so raw Git turns a
/// compare-and-swap whose expected-old matches into a delete, and a create of
/// an absent ref into a success that creates nothing. Both primitives refuse
/// it before the mutating `update-ref`, at both hash lengths whatever the
/// repository's format (the refusal is on the value, and the symbolic-ref
/// and checked-out checks that run before it read Git without mutating), and
/// the raw measurement is executed in a repository of each format, with the
/// null id spelt at that format's length, so the refusal guards a live hazard
/// and not a hypothetical one.
#[test]
fn the_null_object_id_is_never_a_new_value_through_create_or_compare_and_swap() {
    for fixture in [
        Fixture::created("null-new-sha1"),
        Fixture::created_sha256("null-new-sha256"),
    ] {
        null_new_value_refuses_and_raw_git_would_not(&fixture);
    }
}

#[test]
fn a_malformed_object_id_never_reaches_the_ref_command() {
    let fixture = Fixture::created("malformed-oid");
    for hostile in ["--delete", "", "refs/heads/main", "zzzz", &"a".repeat(39)] {
        let message = refusal_of(
            &fixture
                .manager
                .create_ref_zero_old(
                    &mut NoHooks,
                    RefSite::CreateIntegration,
                    "refs/heads/upstroke/run-1",
                    hostile,
                )
                .expect_err("a malformed object id refuses"),
        );
        assert!(
            message.contains("full hexadecimal object id"),
            "the refusal must name its reason for `{hostile}`: {message}"
        );
    }
    assert_eq!(
        fixture
            .manager
            .direct_ref_target("refs/heads/upstroke/run-1")
            .expect("read"),
        None
    );
}

/// The integration ref checked out in a **second linked worktree** refuses
/// (`PR5-WORKSPACE-032`).
///
/// `integration_ref`: "never checked out; `assert_publishable()` before
/// every prepare/CAS/recovery". The one test of the refusal asks about
/// `refs/heads/main`, which is checked out in the *primary* worktree — so
/// truncating the scan to the first worktree record still refused it, and
/// the negative case is a ref checked out nowhere. A linked worktree is
/// exactly the shape this manager creates for its own work, so it is the
/// one that had to be built.
#[test]
fn an_integration_ref_checked_out_in_a_second_worktree_is_refused() {
    let fixture = Fixture::created("checked-out-elsewhere");
    let refname = "refs/heads/upstroke/run-1";
    git(&fixture.base, &["branch", "upstroke/run-1", &fixture.head]);
    fixture
        .manager
        .assert_publishable(refname)
        .expect("checked out nowhere yet");

    let elsewhere = fixture.root.join("elsewhere");
    git(
        &fixture.base,
        &[
            "worktree",
            "add",
            "-q",
            &elsewhere.to_string_lossy(),
            "upstroke/run-1",
        ],
    );
    assert_eq!(
        git(&elsewhere, &["symbolic-ref", "-q", "--", "HEAD"]),
        refname,
        "the second worktree really has the integration ref checked out"
    );
    assert!(
        fixture.manager.worktree_records().expect("records").len() >= 2,
        "and it is not the first record, which a truncated scan would still see"
    );

    let message = refusal_of(
        &fixture
            .manager
            .assert_publishable(refname)
            .expect_err("a ref checked out in a linked worktree refuses"),
    );
    assert!(
        message.contains("checked out in the worktree"),
        "the refusal must name its reason: {message}"
    );
}

/// **The hook-order assertion this test used to end with is gone,
/// deliberately.** It read `HookHarness::coverage()` — a *first-observation*
/// log — for the index of `Worktree.WriteIntent/After` and of
/// `Worktree.Add/Before`, and asserted the first came earlier. `write_intent` and `add_worktree` are two
/// separate calls this test makes in that order, so the log records them in
/// that order whatever either funnel does, and no edit to either could have
/// moved it: the assertion restated the test's own script. It is the
/// `PR5-WORKSPACE-022` shape, recorded on
/// `snapshots_and_diffs::an_ephemeral_snapshot_commit_created_before_the_intent_is_left_to_git`,
/// where a *fresh* harness fixed it because there both events happen inside
/// one `add_snapshot` call. Here nothing does, so the claim lives where it is
/// enforced rather than merely performed:
/// `an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered` for
/// the ordering, and `the_intent_and_its_directory_are_synced_before_the_add_begins`
/// for what "durable" means at the moment the add begins. What stays here is
/// what this fixture can still witness: the intent is a durable file while no
/// worktree exists — the interrupted-add prefix the name is about — and
/// reclaim removes it.
#[test]
fn the_intent_is_durable_before_the_add_and_reclaim_removes_it() {
    let fixture = Fixture::created("intent-order");
    let slot = fixture.task("alpha", 1);

    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    assert!(
        fixture.manager.intent_path(&slot).is_file(),
        "the intent is durable before the add is issued"
    );
    assert!(
        !fixture.manager.slot_path(&slot).exists(),
        "and the worktree does not exist yet — this is the interrupted-add prefix"
    );

    // The cancellation clause, exactly: "an interrupted worktree or
    // snapshot add leaves a durable intent that reclaim removes."
    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("reclaim");
    assert_eq!(reclaimed.slots, vec![slot.clone()]);
    assert!(!fixture.manager.intent_path(&slot).exists());
    assert!(fixture.manager.intents().expect("intents").is_empty());
}

/// The intent is **synced** — file and containing directory — before the
/// add's first hook (`PR5-WORKSPACE-015`, `PR5-WORKSPACE-016`).
///
/// `invariants_introduced[1]` is "worktree and snapshot intents **synced**
/// before add": `the_intent_is_durable_before_the_add_and_reclaim_removes_it`
/// above checks only that a written intent exists and is reclaimed without
/// calling `add_worktree`, whereas `LedgerAtAdd` in this test observes the
/// durability ledger at `Worktree.Add`'s `Before` hook (and
/// `super::a_refusal_at_the_adds_before_hook_leaves_the_filesystem_untouched`
/// exercises a refused `Worktree.Add` `Before` hook). Existence and sync are
/// different claims, and an unsynced file satisfies an existence-only check as
/// well as a synced one: with both `sync_all` calls deleted from
/// `write_synced`, every assertion in this file still passed. The observer
/// below crosses the two axes the lane had separately — the hook order, and
/// the durability ledger — by reading the ledger *at* the add's `Before` hook
/// rather than afterwards.
#[test]
fn the_intent_and_its_directory_are_synced_before_the_add_begins() {
    /// Snapshots the durability ledger at the first `Worktree.Add` Before.
    struct LedgerAtAdd {
        inner: HarnessEffects,
        at_add: Option<Vec<crate::util::DurableRecord>>,
    }

    impl EffectHooks for LedgerAtAdd {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == EffectSiteId::Worktree(WorktreeSite::Add)
                && phase == HookPhase::Before
                && self.at_add.is_none()
            {
                self.at_add = Some(self.inner.ledger().records());
            }
            self.inner.phase(site, phase)
        }

        fn durability_ledger(&self) -> DurabilityLedger {
            self.inner.durability_ledger()
        }

        fn refusal_cause(&self) -> Option<String> {
            self.inner.refusal_cause()
        }
    }

    let fixture = Fixture::created("intent-durability");
    let slot = fixture.task("alpha", 1);
    let intent = fixture.manager.intent_path(&slot);
    let intents_dir = intent
        .parent()
        .expect("the intents directory")
        .to_path_buf();
    let mut hooks = LedgerAtAdd {
        inner: HarnessEffects::new(Arc::new(Mutex::new(HookHarness::new()))).recording_durability(),
        at_add: None,
    };

    fixture
        .manager
        .write_intent(&mut hooks, &slot)
        .expect("intent");
    fixture
        .manager
        .add_worktree(&mut hooks, &slot, &fixture.head)
        .expect("add");

    let at_add = hooks
        .at_add
        .expect("the add's Before hook never fired, so nothing here is measured");
    let steps: Vec<DurableStep> = at_add.iter().map(|record| record.step).collect();
    // The staged file, its rename, and the directory entry: both halves of
    // `write_synced`'s durability contract, on every platform
    // (`PR5-CONF-013`). This used to fork on `cfg!(unix)` because a
    // directory fsync was held not to be a call this crate could make on
    // Windows; `util::fsync_dir` makes it.
    let expected = vec![
        DurableStep::SyncedFile,
        DurableStep::Renamed,
        DurableStep::SyncedDirectory,
    ];
    assert_eq!(
        steps, expected,
        "the durability sequence complete at the moment the add begins: {at_add:?}"
    );
    // The staged name is unique per call and never the published one; what
    // is pinned is where it lived and that it is gone once published.
    let staged = &at_add[0].path;
    assert!(
        staged.parent() == Some(intents_dir.as_path())
            && staged != &intent
            && staged
                .extension()
                .is_some_and(|extension| extension == "tmp")
            && !staged.exists(),
        "the sync is of the staged intent, in the intents directory, under a name that is \
         not the published one and is gone once published: {}",
        staged.display()
    );
    assert_eq!(
        at_add[0].len,
        fs::metadata(&intent).expect("the intent").len(),
        "the whole intent file was synced, not a prefix of it"
    );
    assert!(at_add[0].len > 0, "the intent has bytes at all");
    assert_eq!(
        at_add[1].path, intent,
        "the rename lands on the intent name"
    );
    // **On every platform, like the step list above.** `write_synced` ends in
    // `sync_directory(parent, ledger)` and `sync_directory` records the path
    // it was handed, so there is nothing platform-shaped left in what is
    // recorded — the `cfg` here was the last residue of the fork the step
    // list already lost (`PR5-CONF-013`), and it left the Windows leg unable
    // to see a barrier taken against the wrong path. It also needed a
    // `let _ = &intents_dir;` to keep the binding used, which is a §7 discard
    // standing in for a missing assertion.
    assert_eq!(
        at_add[2].path, intents_dir,
        "the directory sync is of the directory the rename changed"
    );
}

/// `snapshots`: "an interrupted add leaves a registered-but-unpopulated
/// worktree that the intent-based reclaim removes and prunes".
///
/// The residue is constructed the way `git worktree add` leaves it — the
/// registration plus the `initializing` lock Git itself holds for the whole
/// of the add — because measured, `git worktree prune` **skips** a locked
/// entry and `git worktree remove --force` refuses one. A reclaim that did
/// not clear the lock would leave exactly the residue `cleanup` promises
/// never blocks it.
#[test]
fn reclaim_removes_a_registered_but_unpopulated_worktree() {
    let fixture = Fixture::created("unpopulated");
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture.manager.slot_path(&slot);
    register_unpopulated(&fixture, &path);

    assert!(
        fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(WorktreeRecord::is_initializing),
        "the fixture must really build the residue it is about"
    );
    assert_eq!(
        fixture
            .manager
            .quiescence(&path, &Quiescence::AtBase(fixture.head.clone()))
            .expect("verify"),
        Err(VerifyFailure::Unpopulated)
    );

    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("reclaim");
    assert!(
        !fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .any(|record| record.path().ends_with("kalpha-g1")),
        "the registration is pruned"
    );
    assert!(!path.exists());
    assert!(!fixture.manager.intent_path(&slot).exists());
}

/// **One torn registration does not wedge the reclaim of the intents that
/// sort before it** (`PR5-RD-002`, fixture V8).
///
/// Every `remove_intent` revalidates through Git's enumeration, and at
/// `db523cd3` only the torn slot's own forced removal repaired what makes that
/// enumeration die. Reclaimed slot by slot, `alpha`'s intent was removed before
/// `bravo`'s worktree, so the reclaim refused there on every attempt — the
/// intents stayed `[alpha, bravo]` and `bravo` untouched — and never reached
/// the removal that would have repaired the store. The single-slot torn-registration tests
/// in `tests.rs` build one slot each, which a reclaim reaches first in either order,
/// so none of them could see it. The intent removal's own repair
/// (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`) is pinned by
/// `an_intents_removal_repairs_a_torn_registration_another_intent_names`; this
/// reclaim reaches every torn registration through its slot's own removal
/// first, as the phase order below pins.
#[test]
fn a_torn_registration_behind_another_intent_does_not_wedge_the_reclaim() {
    let fixture = Fixture::created("torn-behind-another");
    let torn = TornBehindAnother::build(&fixture);

    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("one torn registration does not wedge the reclaim of the others");
    assert_eq!(
        reclaimed.slots,
        vec![torn.alpha.clone(), torn.bravo.clone()]
    );
    torn.assert_reclaimed(&fixture);
}

/// A reclaim of fixture V8 stopped at any phase of any of its funnels leaves no
/// checkout or registration without its intent, and the next reclaim converges
/// from it.
///
/// The stop is an error return at the phase, which leaves on disk what a kill
/// at that phase leaves: `Before` is consulted before the primitive runs and
/// `After` once it has returned, and nothing between the stop and the
/// reclaim's return writes. What it does not model is a power loss, which the
/// removal funnel's own barrier answers for the checkout. The phase log of the
/// reclaim that ran to the end pins the order that reaches the torn
/// registration before any enumeration: every worktree's removal, then every
/// intent's.
#[test]
fn a_torn_reclaim_stopped_at_any_phase_converges_on_the_next() {
    struct StopAt {
        stop: usize,
        seen: Vec<(EffectSiteId, HookPhase)>,
    }

    impl EffectHooks for StopAt {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            self.seen.push((site, phase));
            if self.seen.len() == self.stop {
                Injection::Error
            } else {
                Injection::Proceed
            }
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let mut stop = 0;
    let completed = loop {
        stop += 1;
        assert!(
            stop <= 32,
            "a reclaim of two intents consults a bounded number of phases"
        );
        let fixture = Fixture::created(&format!("torn-reclaim-stop-{stop}"));
        let torn = TornBehindAnother::build(&fixture);
        let mut hooks = StopAt {
            stop,
            seen: Vec::new(),
        };
        let stopped = fixture.manager.reclaim_intents(&mut hooks);
        for (slot, path, admin) in [
            (&torn.alpha, &torn.alpha_path, &torn.alpha_admin),
            (&torn.bravo, &torn.bravo_path, &torn.bravo_admin),
        ] {
            if path.exists() || admin.exists() {
                assert!(
                    fixture.manager.intent_path(slot).exists(),
                    "stopped at phase {stop}: {} outlives its intent",
                    path.display()
                );
            }
        }
        fixture
            .manager
            .reclaim_intents(&mut NoHooks)
            .expect("the next reclaim converges wherever the last one stopped");
        torn.assert_reclaimed(&fixture);
        if stopped.is_ok() {
            break hooks.seen;
        }
    };
    let remove = EffectSiteId::Worktree(WorktreeSite::Remove);
    let remove_intent = EffectSiteId::Worktree(WorktreeSite::RemoveIntent);
    assert_eq!(
        completed,
        vec![
            (remove, HookPhase::Before),
            (remove, HookPhase::After),
            (remove, HookPhase::Before),
            (remove, HookPhase::After),
            (remove_intent, HookPhase::Before),
            (remove_intent, HookPhase::After),
            (remove_intent, HookPhase::Before),
            (remove_intent, HookPhase::After),
        ],
        "every worktree is removed before any intent"
    );
}

/// **An intent's removal repairs a torn registration another intent names**
/// (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`): fixture V8 removed slot by slot, the
/// order every reclaim loop of the engine takes — `alpha`'s worktree, then
/// `alpha`'s intent, then `bravo`'s pair.
///
/// At `dfab458b` `alpha`'s intent removal refused on Git's enumeration dying
/// on `bravo`'s `commondir`, on every attempt, and nothing reached `bravo`'s
/// forced removal. Now it runs that forced removal itself and asks Git again:
/// `bravo`'s checkout and registration go, and `bravo`'s intent is left for
/// `bravo`'s own step, whose forced removal then finds nothing to remove and
/// converges — the state the repair leaves, taken up.
#[test]
fn an_intents_removal_repairs_a_torn_registration_another_intent_names() {
    let fixture = Fixture::created("torn-repaired-by-intent-removal");
    let torn = TornBehindAnother::build(&fixture);

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &torn.alpha)
        .expect("alpha's worktree");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &torn.alpha)
        .expect("alpha's intent goes although bravo's registration is torn");
    assert!(
        !torn.bravo_admin.exists() && !torn.bravo_path.exists(),
        "bravo's torn registration went, through bravo's forced removal, with its checkout"
    );
    assert!(
        fixture.manager.intent_path(&torn.bravo).exists(),
        "and bravo's intent stays for bravo's own step"
    );
    assert!(!fixture.manager.intent_path(&torn.alpha).exists());
    let records = fixture
        .manager
        .worktree_records()
        .expect("Git enumerates again");
    assert!(
        records
            .iter()
            .all(|record| !record.path().ends_with("kbravo-g1")),
        "bravo is no longer registered: {records:?}"
    );

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &torn.bravo)
        .expect("bravo's forced removal converges with nothing left to remove");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &torn.bravo)
        .expect("and bravo's intent goes");
    torn.assert_reclaimed(&fixture);
}

/// **The repair never takes the registration of the slot whose intent is
/// being removed.** That intent goes next, so a checkout whose registration
/// went with it would be residue no reclaim finds: nothing names it any more.
/// The slot's own torn registration keeps the enumeration's refusal, the
/// checkout keeps the intent that names it, and the slot's forced removal is
/// what repairs it. It holds at `dfab458b` too, where the intent removal
/// repaired nothing.
#[test]
fn an_intents_removal_leaves_its_own_slots_torn_registration_to_its_removal() {
    let fixture = Fixture::created("torn-own-slot");
    let torn = TornBehindAnother::build(&fixture);
    let admin_before = tree_bytes(&torn.bravo_admin);
    let checkout_before = tree_bytes(&torn.bravo_path);

    let message = refusal_of(
        &fixture
            .manager
            .remove_intent(&mut NoHooks, &torn.bravo)
            .expect_err("bravo's own torn registration keeps the enumeration's refusal"),
    );
    assert!(
        message.contains("commondir"),
        "the refusal is Git's enumeration dying on bravo's registration: {message}"
    );
    assert_eq!(
        tree_bytes(&torn.bravo_admin),
        admin_before,
        "bravo's registration is untouched"
    );
    assert_eq!(
        tree_bytes(&torn.bravo_path),
        checkout_before,
        "and so is its checkout"
    );
    assert!(
        fixture.manager.intent_path(&torn.bravo).exists(),
        "and the intent that names the checkout stays"
    );
    assert_enumeration_dies_on(&fixture, &torn.bravo_admin);

    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("the reclaim converges from it");
    torn.assert_reclaimed(&fixture);
}

/// **Verifying a slot whose own registration is torn repairs it, and the
/// slot reads as unregistered** (`PR5-RD-002-ENGINE-RECLAIM-LOOPS`). A resume
/// verifies an open generation's worktree before it reuses or recreates it,
/// and the add a killed conductor tore may be that generation's own.
/// At `dfab458b` the verification's revalidation refused on Git's enumeration
/// dying on it, on every attempt. Now the slot's forced removal runs first —
/// its checkout and registration go, its intent stays — the verification
/// reports [`VerifyFailure::NotRegistered`], and the forced removal and fresh
/// add its caller then makes converge on a worktree that verifies.
#[test]
fn verifying_a_slot_whose_own_registration_is_torn_repairs_it_and_reports_it_unregistered() {
    let fixture = Fixture::created("torn-verified");
    let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let path = fixture.manager.slot_path(&alpha);
    let admin = tear_registration(&fixture.manager, &path);
    assert_enumeration_dies_on(&fixture, &admin);
    let at_base = Quiescence::AtBase(fixture.head.clone());

    let verified = fixture
        .manager
        .verify_worktree(&mut NoHooks, &alpha, &at_base)
        .expect("the verification repairs the torn registration rather than refusing");
    assert_eq!(verified, Err(VerifyFailure::NotRegistered));
    assert!(
        !path.exists() && !admin.exists(),
        "the slot's forced removal took its checkout and its registration"
    );
    assert!(
        fixture.manager.intent_path(&alpha).exists(),
        "and left the intent that names the slot"
    );
    fixture
        .manager
        .worktree_records()
        .expect("Git enumerates again");

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &alpha)
        .expect("the caller's forced removal finds nothing to remove");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &alpha, &fixture.head)
        .expect("and its fresh add succeeds");
    assert_eq!(
        fixture
            .manager
            .verify_worktree(&mut NoHooks, &alpha, &at_base)
            .expect("verify"),
        Ok(()),
        "the recreated worktree verifies"
    );
}
