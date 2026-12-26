#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// **An intent's removal leaves every other intended checkout reclaimable**
/// (the round-2 regression lens of #308, P2, executed). `alpha`'s worktree has
/// gone, and its intent's removal repairs `bravo`'s torn registration and
/// passes over `charlie`, which no registration binds. At `db67a82b` that
/// repair, `bravo`'s forced removal, ended in `git worktree prune`, which
/// deleted `charlie`'s registration and then the emptied `<common git
/// dir>/worktrees`, and `charlie`'s forced removal refused its checkout on
/// every attempt. Now the empty-`commondir` branch stops at the registration
/// it removed, so the prune that deletes `charlie`'s registration is
/// `charlie`'s own, after its checkout has gone.
#[test]
fn an_intents_removal_repair_leaves_another_intended_checkout_reclaimable() {
    let fixture = Fixture::created("torn-repair-keeps-store");
    let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    fixture
        .manager
        .remove_worktree(&mut NoHooks, &alpha)
        .expect("alpha's worktree");
    let slots = TornBesideUnbound::build(&fixture);

    let repaired = fixture.manager.remove_intent(&mut NoHooks, &alpha);
    slots.assert_charlie_reclaimable(&fixture);
    repaired.expect("alpha's intent goes although bravo's registration is torn");
    assert!(
        !slots.bravo_admin.exists() && !slots.bravo_path.exists(),
        "the repair took bravo's checkout and registration"
    );
    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("bravo's and charlie's intents go");
    assert!(fixture.manager.intents().expect("intents").is_empty());
    fixture
        .manager
        .worktree_records()
        .expect("Git enumerates again");
}

/// **A torn registration's own forced removal leaves every other intended
/// checkout reclaimable**: the same wedge without the repair, through the
/// empty-`commondir` branch, which at `db523cd3` also ended in `git worktree
/// prune`. There `bravo`'s removal deleted its torn registration, and the
/// prune then deleted `charlie`'s and the emptied store, so `charlie`'s
/// removal refused its checkout on every attempt.
#[test]
fn a_torn_registrations_removal_leaves_another_intended_checkout_reclaimable() {
    let fixture = Fixture::created("torn-removal-keeps-store");
    let slots = TornBesideUnbound::build(&fixture);

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &slots.bravo)
        .expect("bravo's forced removal repairs its torn registration");
    assert!(
        !slots.bravo_admin.exists() && !slots.bravo_path.exists(),
        "bravo's checkout and registration are gone"
    );
    slots.assert_charlie_reclaimable(&fixture);
    fixture
        .manager
        .reclaim_intents(&mut NoHooks)
        .expect("bravo's and charlie's intents go");
    assert!(fixture.manager.intents().expect("intents").is_empty());
}

/// The other half of the cancellation clause: "an ephemeral snapshot commit
/// created *before* the intent is left to Git".
#[test]
fn an_ephemeral_snapshot_commit_created_before_the_intent_is_left_to_git() {
    let fixture = Fixture::created("ephemeral-before-intent");
    let (mut hooks, _shared) = harness();
    let tree = git(
        &fixture.base,
        &["rev-parse", &format!("{}^{{tree}}", fixture.head)],
    );

    let commit = fixture
        .manager
        .snapshot_commit_tree(&mut hooks, &tree, &fixture.head)
        .expect("ephemeral commit");
    let slot = Slot::Snapshot {
        name: SnapshotName::gates(0, 1, 1),
    };
    assert!(
        !fixture.manager.intent_path(&slot).exists(),
        "the object exists and nothing durable claims it yet"
    );
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&commit),
        "so it is unreferenced R27 residue: Git's"
    );

    // Nothing reclaims it and nothing may: the resume action is to leave it.
    fixture
        .manager
        .reclaim_intents(&mut hooks)
        .expect("reclaim finds no intent");
    assert!(
        unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&commit),
        "reclaim leaves the object exactly where Git put it"
    );

    // And the full sequence puts the commit-tree before the intent.
    //
    // **On a harness of its own** (`PR5-WORKSPACE-022`). `HookHarness::
    // coverage()` is a *first-observation* log — one entry per `(site,
    // phase)` however many times it fires — and this test has already
    // driven `snapshot_commit_tree` standalone above, through `hooks`. So
    // the entry a `position()` first-match found for
    // `SnapshotCommitTree/After` was that earlier, unrelated invocation,
    // which precedes every event `add_snapshot` emits whatever order
    // `add_snapshot` uses internally: the assertion below passed with the
    // intent written first, which is exactly what it exists to forbid, and
    // the ordering it names was never measured at all. A fresh harness
    // starts empty, so every index below is this call's own. Taking a
    // *mark* into the old log would not have worked either — the second
    // occurrence is not recorded, so there is nothing after the mark.
    let (mut measured, ordering) = harness();
    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut measured,
            &SnapshotName::gates(0, 2, 1),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&fixture.head),
            },
        )
        .expect("snapshot");
    let observed = ordering.lock().expect("harness").coverage().to_vec();
    let index = |site: EffectSiteId, phase: HookPhase| {
        observed
            .iter()
            .position(|seen| seen.site == site && seen.phase == phase)
            .unwrap_or_else(|| panic!("{site} {phase} was never observed inside this add_snapshot"))
    };
    assert!(
        index(
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::After
        ) < index(
            EffectSiteId::Snapshot(SnapshotSite::WriteIntent),
            HookPhase::Before
        ),
        "the ephemeral commit is created before the intent"
    );
    // The fresh harness is load-bearing, so it is checked rather than
    // trusted: this log holds this add's own commit-tree and nothing
    // earlier could have supplied it.
    assert_eq!(
        ordering.lock().expect("harness").count(
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            HookPhase::After
        ),
        1,
        "this add's commit-tree fired exactly once, on a log that began empty"
    );
    assert_eq!(snapshot.ephemeral(), Some(snapshot.head()));
    assert!(
        !unreachable_objects(&fixture.base)
            .expect("fsck")
            .contains(&snapshot.head().to_string()),
        "and the add makes it the snapshot HEAD: R24, no longer R27"
    );
}

/// R7, the add: a sibling whose checkout cannot be read while its removal is
/// in flight does not fail an add. The gate's list and the resolution of every
/// path it names are one registry access, so the read that failed is attempted
/// again, after a wait made through the call's own hooks — R1's guarantee that
/// the coordinator answers its messages for the length of every wait — and the
/// attempt after it reads the sibling as absent. At `f9c88fdb` the gate
/// returned the failed read at once, as `UpstrokeError::Io`, and no wait ran.
/// The gate's access waits to the production deadline (the follow-up B record,
/// `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §9.31,
/// B14), so it asks for the wait after its first failed attempt only if time
/// remains when it reads its clock after that attempt's veto and count. If
/// the deadline has passed by then, wherever the time went (the attempt, its
/// veto, the count, or its thread descheduled), it asks for no wait: it makes
/// its final attempt, or refuses if the failed attempt was already its final
/// one (the record's §9.32 and §9.34).
#[cfg(unix)]
#[test]
fn a_sibling_whose_checkout_cannot_be_read_while_its_removal_is_in_flight_does_not_fail_an_add() {
    let fixture = Fixture::created("r7-sibling-read-add");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let sibling = plant_a_sibling_whose_checkout_cannot_be_read(&fixture, 1);
    let attempted_again = contended_attempts(fixture.manager.common_git_dir());
    let mut hooks = EndsTheSiblingsRemovalAtAPause {
        link: sibling,
        plant_at: None,
        pauses: 0,
    };

    let snapshot = fixture
        .manager
        .add_snapshot(
            &mut hooks,
            &SnapshotName::gates(3, 0, 1),
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect("a sibling's removal in flight does not fail the add");

    assert!(
        hooks.pauses >= 1,
        "the read that failed waited through the call's hooks before it was attempted again"
    );
    assert!(
        contended_attempts(fixture.manager.common_git_dir()) > attempted_again,
        "the registry access answered that it would attempt again"
    );
    assert!(
        fs::symlink_metadata(&hooks.link).is_err(),
        "the sibling's removal ended at the wait"
    );
    assert!(
        snapshot.path().join(".git").is_file(),
        "and the add made its checkout"
    );
}

/// R7, the bound: a sibling whose checkout stays unreadable refuses the add
/// resumably, at the registry access's deadline, as
/// `UpstrokeError::RegistryRefused` carrying the read's own error — never as
/// the raw I/O error, which `f9c88fdb` returned at once. The gate refuses
/// before the add's intent is written, so nothing of the add is left.
#[cfg(unix)]
#[test]
fn a_sibling_whose_checkout_stays_unreadable_refuses_the_add_resumably_and_never_as_io() {
    let fixture = Fixture::created("r7-sibling-read-refused");
    let sibling = plant_a_sibling_whose_checkout_cannot_be_read(&fixture, 1);
    let sibling = sibling
        .file_name()
        .expect("a checkout name")
        .to_string_lossy();
    let name = SnapshotName::gates(3, 0, 1);

    let error = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &name,
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect_err("a sibling that stays unreadable refuses the add");

    let UpstrokeError::RegistryRefused { message } = &error else {
        panic!("the refusal is the registry's, typed and resumable, not {error:?}");
    };
    assert!(
        message.contains(&format!("{sibling}: ")) && message.contains("failed to read"),
        "it carries the read that failed: {message}"
    );
    let slot = Slot::Snapshot { name };
    assert!(
        !fixture.manager.intent_path(&slot).exists() && !fixture.manager.slot_path(&slot).exists(),
        "the gate refused before the add wrote its intent or made its destination"
    );
}

/// R7, the verification's lookup: the same read in `worktree_record`, where a
/// verification looks its slot up among the paths the list names. The sibling's
/// checkout is made unreadable at the verification's `Before` hook, after its
/// gate has passed, and its removal ends at the lookup's first wait: the lookup
/// attempts again and answers for the slot, which is not registered. At
/// `f9c88fdb` the lookup returned the failed read at once, as
/// `UpstrokeError::Io`. The lookup waits to the production deadline (the
/// record's §9.31, B14).
#[cfg(unix)]
#[test]
fn a_sibling_whose_checkout_cannot_be_read_while_its_removal_is_in_flight_does_not_fail_a_verification()
 {
    let fixture = Fixture::created("r7-sibling-read-verify");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let sibling = a_sibling_snapshot(&fixture, 1);
    let slot = fixture.task("alpha", 1);
    let mut hooks = EndsTheSiblingsRemovalAtAPause {
        link: sibling,
        plant_at: Some(EffectSiteId::Worktree(WorktreeSite::Verify)),
        pauses: 0,
    };

    let verified = fixture
        .manager
        .verify_worktree(&mut hooks, &slot, &Quiescence::AtBase(fixture.head.clone()))
        .expect("a sibling's removal in flight does not fail the verification");

    assert_eq!(verified, Err(VerifyFailure::NotRegistered));
    assert!(
        hooks.pauses >= 1,
        "the lookup's read that failed waited through the call's hooks"
    );
    assert!(
        fs::symlink_metadata(&hooks.link).is_err(),
        "the sibling's removal ended at the wait"
    );
}

/// The early review's `R1-REG-1` (the PR11 record, §13, round R1): the removal
/// held the registry lock across the whole funnel, `Before` and `After` hooks
/// included, and `worktree_records` takes the same lock, so an observer that
/// lists the worktrees from either hook waited for ever on the thread that
/// called it. The removal runs on a thread of its own and is waited for a
/// bounded time, so the regression fails here instead of hanging the suite; the
/// thread it would leave blocked holds only this fixture's repository's lock.
#[test]
fn an_observer_lists_the_worktrees_from_both_hooks_of_a_removal() {
    const BOUND: std::time::Duration = std::time::Duration::from_secs(60);

    type Seen = Vec<(HookPhase, Result<usize, String>)>;

    struct Listing {
        manager: WorkspaceManager,
        site: EffectSiteId,
        seen: Seen,
    }

    impl EffectHooks for Listing {
        fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
            if site == self.site {
                let listed = self
                    .manager
                    .worktree_records()
                    .map(|records| records.len())
                    .map_err(|error| error.to_string());
                self.seen.push((phase, listed));
            }
            Injection::Proceed
        }

        fn refusal_cause(&self) -> Option<String> {
            None
        }
    }

    let fixture = Fixture::created("list-from-removal-hooks");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let mut hooks = Listing {
        manager: fixture.manager.clone(),
        site: slot.remove_site(),
        seen: Vec::new(),
    };
    let manager = fixture.manager.clone();
    let (done, finished) = std::sync::mpsc::channel::<(Result<(), String>, Seen)>();
    std::thread::spawn(move || {
        let removed = manager
            .remove_worktree(&mut hooks, &slot)
            .map_err(|error| error.to_string());
        let _ = done.send((removed, hooks.seen));
    });
    let (removed, seen) = finished.recv_timeout(BOUND).unwrap_or_else(|_| {
        panic!(
            "the removal did not return within {BOUND:?}: an observer listing the worktrees from \
             its hook waits on the registry lock its own caller holds"
        )
    });
    removed.expect("the removal completes");
    assert_eq!(
        seen,
        vec![(HookPhase::Before, Ok(2)), (HookPhase::After, Ok(1))],
        "the `Before` hook lists the base checkout and the slot, the `After` hook the base \
         checkout alone"
    );
    assert_eq!(
        fixture.manager.intents().expect("intents").len(),
        1,
        "the removal leaves the slot's intent for its caller to remove"
    );
}

/// An integration snapshot **creates no object**, and two snapshot names in
/// one repository are two live checkouts (`PR5-CONF-007`, `PR5-CONF-008`).
///
/// One function, two clauses of `workspace_candidates`, and neither had a
/// witness — both mutations survived the whole suite:
///
/// * make the `SnapshotInput::Commit` arm fabricate an ephemeral commit and
///   return it as the head, against "integration snapshots check out the
///   proposal or head commit and **create no object**";
/// * ignore the supplied `SnapshotName`, derive one slot from the judged
///   tree and hand back the existing checkout on later calls, against "one
///   snapshot for the gate set and one fresh snapshot per reviewer, **never
///   reused across roles or attempts**".
///
/// The measured cause was the same for both: `SnapshotInput::Commit` and
/// `SnapshotName::review` were **constructed nowhere in the crate**, and
/// `add_snapshot`'s two callers each used a separate fixture, so no fixture
/// ever held two snapshots alive at once. The recorded carry justification
/// said a second live request needed orchestration "PR5's scope stops
/// before"; it is two calls in one fixture, and here they are.
/// `review-common`'s standing ruling is the general form: *"'No production
/// caller' has a shelf life of one slice."*
///
/// The two axes are the *input variant* and the *name*, and this test is one
/// test rather than two because the surviving pair is one function: every
/// other `add_snapshot` call in the tree holds both constant at
/// `Tree`/`gates(0, 1, 1)`.
#[test]
fn snapshots_create_no_object_for_a_commit_and_never_share_a_checkout() {
    let fixture = Fixture::created("snapshot-clauses");
    let common = PathBuf::from(git(
        &fixture.base,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ));

    // (1) The integration case: an existing commit, and no object created.
    let before = loose_objects(&common);
    let integration = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::integration(1),
            &SnapshotInput::Commit(oid(&fixture.head)),
        )
        .expect("Snapshot.WriteIntent + Snapshot.Add");
    assert_eq!(
        integration.head().as_str(),
        fixture.head,
        "an integration snapshot checks out the commit it was given"
    );
    assert_eq!(
        integration.ephemeral(),
        None,
        "…and records no ephemeral commit, because it created none"
    );
    assert_eq!(
        loose_objects(&common),
        before,
        "an integration snapshot created an object; `workspace_candidates` says it \
             checks out the proposal or head commit and **creates no object**"
    );
    assert_eq!(
        git(integration.path(), &["rev-parse", "HEAD"]),
        fixture.head,
        "and the checkout really is at that commit"
    );

    // (2) Two names, one fixture, both alive at once — the shape no fixture
    // in the tree built, and the whole reason the name could be ignored.
    let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    let gates = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 1),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&fixture.head),
            },
        )
        .expect("the gate snapshot");
    let reviewer = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::review(0, 1, 1, 0),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&fixture.head),
            },
        )
        .expect("a reviewer's snapshot on the same judged tree");

    assert_ne!(
        gates.slot(),
        reviewer.slot(),
        "the gate set and a reviewer are different roles and must not share a slot"
    );
    assert_ne!(
        gates.path(),
        reviewer.path(),
        "…and therefore not a checkout either: {} vs {}",
        gates.path().display(),
        reviewer.path().display()
    );
    assert!(
        gates.path().is_dir() && reviewer.path().is_dir(),
        "both snapshots are live at once; that is what 'never reused across roles \
             or attempts' means and what no fixture built"
    );
    // Not merely different names for one directory: each is separately
    // registered, and the kernel agrees they are two.
    assert_ne!(
        git(gates.path(), &["rev-parse", "--absolute-git-dir"]),
        git(reviewer.path(), &["rev-parse", "--absolute-git-dir"]),
        "two registered worktrees, not one directory under two names"
    );

    // The same role at a later attempt is a third, again without reuse.
    let retry = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 1, 2),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&fixture.head),
            },
        )
        .expect("the gate snapshot of the next attempt");
    assert_ne!(
        retry.path(),
        gates.path(),
        "attempt 2's gate snapshot must not be attempt 1's checkout"
    );

    for snapshot in [&integration, &gates, &reviewer, &retry] {
        fixture
            .manager
            .remove_snapshot(&mut NoHooks, snapshot)
            .expect("Snapshot.Remove + Snapshot.RemoveIntent");
    }
}

/// A snapshot input the repository does not resolve to itself is refused by
/// name, before the ephemeral commit and before the intent (PR #130, pass 1).
///
/// `ObjectId` is a spelling, and a ref spelt as hexadecimal of the *other*
/// object format's length is one: measured on git 2.43, in a SHA-256
/// repository `git worktree add --detach <forty hex characters>` follows a
/// branch of that name to wherever it points, and the inverse in a SHA-1
/// repository. The branch here is created at the seed and moved to the head,
/// so that a checkout that followed it would be observable as one at the head.
/// The funnel resolves each id to the object type its role requires and
/// accepts only an answer equal to the input; the refusal carries what Git
/// answered. Witnessed failing with the resolution removed from
/// `add_snapshot` (the head's lexical-only check) in both repositories.
#[test]
fn a_snapshot_input_spelt_as_hexadecimal_of_the_other_formats_length_is_refused_by_name() {
    for (fixture, other_len, own_len) in [
        (Fixture::created("resolve-sha1"), 64, 40),
        (Fixture::created_sha256("resolve-sha256"), 40, 64),
    ] {
        assert_eq!(
            fixture.head.len(),
            own_len,
            "the fixture's object format is pinned"
        );
        let name: String = "0123456789abcdef".chars().cycle().take(other_len).collect();
        git(&fixture.base, &["branch", &name, &fixture.seed]);
        git(&fixture.base, &["branch", "-f", &name, &fixture.head]);
        assert_eq!(
            git(
                &fixture.base,
                &["rev-parse", "--verify", &format!("{name}^{{commit}}")]
            ),
            fixture.head,
            "Git resolves the hexadecimal name to the head the branch was moved to"
        );
        let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
        let common = PathBuf::from(git(
            &fixture.base,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        ));
        let objects_before = loose_objects(&common);
        let worktrees_before = git(&fixture.base, &["worktree", "list", "--porcelain"]);
        let missing: String = "f".repeat(own_len);

        let cases = [
            (
                1,
                SnapshotInput::Commit(oid(&name)),
                SnapshotObject::Commit,
                Some(fixture.head.clone()),
                name.clone(),
            ),
            (
                2,
                SnapshotInput::Tree {
                    tree: oid(&name),
                    parent: oid(&fixture.head),
                },
                SnapshotObject::Tree,
                Some(tree.clone()),
                name.clone(),
            ),
            (
                3,
                SnapshotInput::Tree {
                    tree: oid(&tree),
                    parent: oid(&name),
                },
                SnapshotObject::Parent,
                Some(fixture.head.clone()),
                name.clone(),
            ),
            (
                4,
                SnapshotInput::Commit(oid(&missing)),
                SnapshotObject::Commit,
                None,
                missing.clone(),
            ),
        ];
        for (attempt, input, role, resolved, value) in cases {
            let slot_name = SnapshotName::gates(0, 1, attempt);
            let error = fixture
                .manager
                .add_snapshot(&mut NoHooks, &slot_name, &input)
                .expect_err("an input the repository does not resolve to itself is refused");
            let expected = Refusal::SnapshotInputResolvesElsewhere {
                role,
                value,
                resolved,
                found_type: None,
            };
            assert!(
                matches!(&error, UpstrokeError::Refused { message } if *message == expected.to_string()),
                "{role} at {own_len}: expected `{expected}`, got `{error}`"
            );
            let slot = Slot::Snapshot { name: slot_name };
            assert!(
                !fixture.manager.intent_path(&slot).exists(),
                "{role} at {own_len}: the refusal precedes the intent"
            );
        }
        assert_eq!(
            git(&fixture.base, &["worktree", "list", "--porcelain"]),
            worktrees_before,
            "at {own_len}: nothing was checked out, so nothing followed the branch"
        );
        assert_eq!(
            loose_objects(&common),
            objects_before,
            "at {own_len}: the refusal precedes the ephemeral commit"
        );
    }
}

/// A full id of the repository's own format is accepted, and the snapshot's
/// HEAD is what Git reports for the checkout, in a repository of each object
/// format (PR #130, pass 1). The branch spelt as the head's own id points at
/// the seed: Git resolves the full id to the object, not to the ref, so the
/// snapshot is at the head and not where the branch points.
#[test]
fn a_full_id_of_the_repositorys_own_format_is_accepted_and_the_head_is_what_git_reports() {
    for (fixture, own_len) in [
        (Fixture::created("own-format-sha1"), 40),
        (Fixture::created_sha256("own-format-sha256"), 64),
    ] {
        assert_eq!(
            fixture.head.len(),
            own_len,
            "the fixture's object format is pinned"
        );
        git(&fixture.base, &["branch", &fixture.head, &fixture.seed]);

        let integration = fixture
            .manager
            .add_snapshot(
                &mut NoHooks,
                &SnapshotName::integration(1),
                &SnapshotInput::Commit(oid(&fixture.head)),
            )
            .expect("a full id of the repository's own format is accepted");
        assert_eq!(integration.head().as_str(), fixture.head);
        assert_eq!(
            git(integration.path(), &["rev-parse", "HEAD"]),
            fixture.head,
            "at {own_len}: the checkout is at the object, not where the same-named branch points"
        );
        assert_ne!(fixture.seed, fixture.head, "the branch points elsewhere");

        let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
        let gates = fixture
            .manager
            .add_snapshot(
                &mut NoHooks,
                &SnapshotName::gates(0, 1, 1),
                &SnapshotInput::Tree {
                    tree: oid(&tree),
                    parent: oid(&fixture.head),
                },
            )
            .expect("a tree and parent of the repository's own format are accepted");
        assert_eq!(
            gates.head().as_str().len(),
            own_len,
            "the ephemeral commit is of the repository's format"
        );
        assert_eq!(
            git(gates.path(), &["rev-parse", "HEAD"]),
            gates.head().as_str(),
            "at {own_len}: the snapshot's HEAD is what Git reports for the checkout"
        );
        assert_eq!(gates.ephemeral(), Some(gates.head()));

        for snapshot in [&integration, &gates] {
            fixture
                .manager
                .remove_snapshot(&mut NoHooks, snapshot)
                .expect("Snapshot.Remove + Snapshot.RemoveIntent");
        }
    }
}

/// A snapshot of a tree with a replacement object in place materialises the
/// tree that was judged, not its replacement (PR #130, pass 2's P1).
///
/// `git replace A B` makes Git read `B` wherever `A` is named while
/// `rev-parse` still prints `A`, so `add_snapshot`'s resolve-once check
/// cannot see it: measured on git 2.43, `commit-tree A -p P` records the raw
/// tree `A` and `worktree add --detach` on that commit writes the *contents
/// of `B`*, so gates and reviewers would run over another tree entirely,
/// against `DESIGN.md` §15's exact snapshot. The manager sets
/// `GIT_NO_REPLACE_OBJECTS=1` on every command it runs, so the mechanism is
/// gone rather than detected.
///
/// The assertion is on the materialised bytes and on the recorded commit's
/// raw tree, since the head is unchanged under a tree replacement and a test
/// that read only the head could not see this. Witnessed failing with the
/// environment variable removed from `command`: the checkout holds `B`.
///
/// **The work is in a neutralised child** (PR #271, round 4), for the reason
/// [`quiescence_holds_when_the_recorded_tree_carries_a_replacement`] is: the
/// manager's own `git` children inherit this process's environment, less the
/// work-tree context they shed in a work tree the engine made, the four
/// selectors, and with a relative `GIT_COMMON_DIR` given as the absolute path it
/// names at the started checkout, so an
/// operator's `GIT_NO_REPLACE_OBJECTS=1` -- which is what this pull request
/// makes upstroke's own gates supply -- would hand this witness the very
/// protection it exists to prove the manager installs, and the checkout would
/// hold `A` with the repair removed. The child is where
/// [`assert_replacement_controls_pinned`] can be stated, and it is stated there
/// before anything is measured.
#[test]
fn a_snapshot_ignores_a_replacement_object_and_materialises_the_judged_tree() {
    let status =
        run_replacement_witness_child("workspace_manager::tests::snapshot_replacement_helper");
    assert!(
        status.success(),
        "the child witnesses an exact snapshot over a replaced tree with every \
         ambient control over `refs/replace/*` taken away from it, and ended \
         {status:?}"
    );
}

/// A **role process** inside a snapshot reads the judged tree too (PR #130,
/// pass 3's P1, `PR130-REVIEW3-REPLACEMENT-ISOLATION-STOPS-AT-THE-MANAGER`).
///
/// `a_snapshot_ignores_a_replacement_object_and_materialises_the_judged_tree`
/// pins the snapshot's *filesystem*, and that was the whole of the guarantee:
/// it asserts bytes and the raw commit and never runs a role process, so it
/// could not see that a gate or a reviewer inside the snapshot got the
/// environment its runner composes -- which clears the ambient one -- and read
/// the replacement through Git. Measured on git 2.43 before the repair: `git
/// show HEAD:replaced.txt` printed `B` and `git status --porcelain` reported
/// `M  replaced.txt` against a checkout nothing had touched, so a gate reading
/// the tree through Git judged one tree and a gate reading the filesystem
/// judged another.
///
/// The witness is the production [`HostRunner`] over the production
/// [`WorkspaceManager`] snapshot, because the composition is exactly what was
/// missing: a unit assertion on `compose` alone would not have caught a runner
/// that composed the pair and then dropped it. The base deliberately carries no
/// `GIT_NO_REPLACE_OBJECTS`, so nothing here can pass by inheritance.
///
/// Witnessed failing with the pair removed from `HostEnvironment::compose`:
/// `git show` printed `B`, and `git status --porcelain` printed `M
/// replaced.txt`.
///
/// **The work is in a neutralised child, and it states two preconditions**
/// (PR #271, round 4). Round 3's blocking finding was that this witness -- *the
/// role-process path, which is the core of the finding* -- was the one the
/// round-3 neutraliser was never given: mutating `HostRunner::run` to discard
/// the pair from the composed environment exited `101` normally and **`0`**
/// under `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.useReplaceRefs
/// GIT_CONFIG_VALUE_0=false`. The child closes the enumerated mechanisms and
/// [`assert_replacement_controls_pinned`] states that by name and by
/// measurement; [`assert_a_role_process_sees_replacements`] then measures the
/// one thing a list of names cannot reach, through this witness's own runner.
#[test]
fn a_role_process_in_a_snapshot_reads_the_judged_tree_not_a_replacement() {
    let status =
        run_replacement_witness_child("workspace_manager::tests::role_process_replacement_helper");
    assert!(
        status.success(),
        "the child witnesses a role process reading the judged tree with every \
         ambient control over `refs/replace/*` taken away from it, and ended \
         {status:?}"
    );
}

/// Quiescence answers about the tree the worktree holds, not about whatever
/// `git replace` points that tree at (PR #130, pass 3's P1).
///
/// **The work is in a child process, and the child is why this test exists in
/// this shape** (PR #271, round 1's blocking finding). `quiescence` reaches Git
/// through the free [`read_only_git`], whose child inherits this process's
/// environment; run in-process, `quiescence_replacement_helper` in `tests.rs`
/// passes with the `.env` call
/// removed from [`read_only_git`] whenever the suite itself was started under
/// `GIT_NO_REPLACE_OBJECTS=1` -- measured, exit `0` and all six
/// replacement-focused tests green against unrepaired code. That is the
/// environment this pull request makes both runners supply to gates, so the
/// witness would have false-greened in upstroke's own CI from here on. The child
/// is spawned with the variable *removed*, so its verdict is about what
/// `read_only_git` installs and never about what the machine exported.
///
/// `Quiescence::HoldsTree` is answered by `diff-index --cached --quiet <tree>`,
/// and Git resolves `<tree>` through `refs/replace/*` like any other name:
/// measured on git 2.43, that exit code moves from 0 to 1 the moment a
/// replacement of the recorded tree is installed, and an untouched worktree
/// becomes a `TreeMismatch` that routes to forced removal and a fresh add.
///
/// Witnessed failing with the pair removed from `read_only_git`, once under
/// **each** ambient control the parent neutralises, every one of them exported
/// into that parent: a clean environment; `GIT_NO_REPLACE_OBJECTS=1`;
/// `GIT_CONFIG_COUNT` with `GIT_CONFIG_KEY_0`/`VALUE_0`; those two with no
/// count; `GIT_CONFIG_PARAMETERS`; `GIT_CONFIG_GLOBAL`; `GIT_CONFIG_SYSTEM`; a
/// `GIT_CONFIG_GLOBAL` reaching the same value through `include.path`;
/// `GIT_CONFIG`; a `HOME` carrying `~/.gitconfig`; an `XDG_CONFIG_HOME`
/// carrying `git/config`; and `GIT_REPLACE_REF_BASE`. All twelve exited `101`
/// on `Err(TreeMismatch { expected: "6640fb01...", difference: "1 path(s)
/// differ: b.txt" })` over a worktree nothing had written to -- `b.txt` being
/// what the seed tree the replacement points at does not carry. The same twelve
/// exit `0` against the repaired code.
#[test]
fn quiescence_holds_when_the_recorded_tree_carries_a_replacement() {
    let status =
        run_replacement_witness_child("workspace_manager::tests::quiescence_replacement_helper");
    assert!(
        status.success(),
        "the child witnesses quiescence over a replaced tree with every ambient \
         control over `refs/replace/*` taken away from it, and ended {status:?}"
    );
}

/// A full object id of the wrong type for its role is refused as what it is:
/// the message names the role's object type and what the repository peeled the
/// value to, and never says a full object id is not one (PR #130, pass 2).
///
/// A commit id offered as the `tree` peels to that commit's tree, so the
/// resolve-once check refuses it; the diagnostic at the reviewed head said it
/// "is not a full object id of this repository", which is false of a commit
/// id. Witnessed failing with the message's `{role.object_type()}` replaced by
/// the role's own name, which spells the parent's required type `parent`.
#[test]
fn a_full_id_of_the_wrong_object_type_is_refused_naming_the_type_its_role_requires() {
    let fixture = Fixture::created("wrong-object-type");
    let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    let commit = fixture.head.clone();

    // A commit where a tree is required: it peels to that commit's tree.
    let error = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 2, 1),
            &SnapshotInput::Tree {
                tree: oid(&commit),
                parent: oid(&commit),
            },
        )
        .expect_err("a commit is not a tree");
    let expected = Refusal::SnapshotInputResolvesElsewhere {
        role: SnapshotObject::Tree,
        value: commit.clone(),
        resolved: Some(tree.clone()),
        found_type: None,
    };
    assert!(
        matches!(&error, UpstrokeError::Refused { message } if *message == expected.to_string()),
        "expected `{expected}`, got `{error}`"
    );
    let message = expected.to_string();
    assert!(
        message.contains("does not name a tree of this repository"),
        "the message names the object type the role requires: {message}"
    );
    assert!(
        !message.contains("is not a full object id"),
        "and never calls a full object id something other than one: {message}"
    );

    // A tree where a commit is required cannot be peeled at all: Git exits
    // non-zero with "expected commit type" on stderr rather than the silent
    // exit 1 the lookup reads as absence (measured, git 2.43). That is still
    // the caller offering the wrong kind of object, so it is the same refusal
    // and not a Git error, and it names the type the value does name.
    let error = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 2, 2),
            &SnapshotInput::Tree {
                tree: oid(&tree),
                parent: oid(&tree),
            },
        )
        .expect_err("a tree is not a commit");
    let expected = Refusal::SnapshotInputResolvesElsewhere {
        role: SnapshotObject::Parent,
        value: tree.clone(),
        resolved: None,
        found_type: Some("tree".to_owned()),
    };
    assert!(
        matches!(&error, UpstrokeError::Refused { message } if *message == expected.to_string()),
        "an unpeelable type is this refusal, not a Git error: expected `{expected}`, got \
         `{error}`"
    );
    let message = expected.to_string();
    assert!(
        message.contains("does not name a commit of this repository")
            && message.contains("(it names a tree)"),
        "the parent role requires a commit, and the message says what the value is: {message}"
    );

    // An id of the repository's own format naming no object at all keeps the
    // refusal too, with nothing to say about its type: the repository will not
    // name one.
    let absent = "f".repeat(fixture.head.len());
    let error = fixture
        .manager
        .add_snapshot(
            &mut NoHooks,
            &SnapshotName::gates(0, 2, 3),
            &SnapshotInput::Commit(oid(&absent)),
        )
        .expect_err("no such object");
    let expected = Refusal::SnapshotInputResolvesElsewhere {
        role: SnapshotObject::Commit,
        value: absent,
        resolved: None,
        found_type: None,
    };
    assert!(
        matches!(&error, UpstrokeError::Refused { message } if *message == expected.to_string()),
        "expected `{expected}`, got `{error}`"
    );
    assert!(
        !expected.to_string().contains("it names a"),
        "and claims no type for an object the repository does not have: {expected}"
    );
}

#[test]
fn changed_paths_decode_byte_wise_and_one_undecodable_path_is_repo_wide() {
    let hostile = hooks_and_worktree_helpers::HOSTILE_STATUS_PATHS;
    let mut bytes = Vec::new();
    for (status, path) in hostile {
        bytes.extend_from_slice(&status_record(status, &[path]));
    }
    let decoded = decode_changed_paths(&bytes);
    let paths = decoded.prefixes().expect("every path decoded").to_vec();
    assert_eq!(
        paths.len(),
        hostile.len(),
        "one entry per path, and the count is what says so"
    );
    assert_eq!(
        paths.iter().map(GitPath::as_str).collect::<Vec<_>>().len(),
        paths
            .iter()
            .map(GitPath::as_str)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        "and they are distinct"
    );
    for (_, path) in hostile {
        let expected = std::str::from_utf8(path).expect("fixture is UTF-8");
        assert!(
            paths.iter().any(|seen| seen.as_str() == expected),
            "`{expected}` survived the round trip"
        );
    }

    // One undecodable path makes the whole answer repo-wide, not a
    // silently shorter list.
    let mut poisoned = bytes.clone();
    poisoned.extend_from_slice(&status_record(b"M", &[b"bad/\xff\xfe.rs"]));
    assert!(
        decode_changed_paths(&poisoned).is_repo_wide(),
        "an undecodable path is never dropped: the region becomes repo-wide"
    );
    assert!(
        decode_changed_paths(b"")
            .prefixes()
            .expect("empty")
            .is_empty()
    );
}

/// **Both** endpoints of a detected rename reach the region.
///
/// `path_policy.actual` is "`--name-status` … both rename endpoints", and
/// the old endpoint is the one another owner may hold a lease on: an answer
/// that carries only the destination lets two overlapping edits be admitted
/// at once (`PR5-CORRECTNESS-005`). Copies carry two endpoints for the same
/// reason and are decoded the same way.
///
/// The expected paths are written here, not derived from the record, and
/// the record is written to the grammar in Git's own documentation rather
/// than produced by this decoder's inverse.
#[test]
fn both_endpoints_of_a_rename_or_copy_record_reach_the_region() {
    let bytes = hooks_and_worktree_helpers::rename_and_copy_records();

    let decoded = decode_changed_paths(&bytes);
    let paths: Vec<&str> = decoded
        .prefixes()
        .expect("decoded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    assert_eq!(
        paths,
        vec![
            "archive/auth.rs",
            "src/added.rs",
            "src/auth.rs",
            "src/copy.rs",
            "src/gone.rs",
            "src/lib.rs",
        ],
        "six endpoints from four records: a rename and a copy carry two each"
    );
}

/// A status field this grammar does not recognise makes the region
/// repo-wide rather than shorter.
///
/// `prediction` classifies "unsafe or unparsable forms" as repo-wide, and
/// repo-wide overlaps everything — so the unparsable direction refuses
/// rather than admits. The most important cell is the first: it is exactly
/// what this decoder sees if the invocation ever reverts to `--name-only`,
/// so that regression cannot produce a plausible short answer.
#[test]
fn an_unparsable_status_record_is_repo_wide_and_never_shorter() {
    let cases: &[(&str, Vec<u8>)] = &hooks_and_worktree_helpers::unparsable_status_records();
    for (name, bytes) in cases {
        assert!(
            decode_changed_paths(bytes).is_repo_wide(),
            "{name}: an unparsable record must be repo-wide, not a shorter list"
        );
    }
    assert_eq!(cases.len(), 7, "seven independent unparsable shapes");
}

/// A Git child that **fails** inside a funnel body records `Before` only
/// (`PR5-WORKSPACE-047`).
///
/// `effect_site_inventory.identity`: "each Object site has exactly the
/// parent-executed hook phases `Before` (no object) and `After` (object
/// present and referenced as `row()` states…)". Every failure path the
/// suite drove refused *before* the funnel was entered — slot-name
/// refusals, `AddWithoutIntent`, symbolic-ref, malformed-oid, containment —
/// so no hooks fired at all, and the harness's own `Injection::Error` is
/// applied at a phase rather than to the primitive. The state the sentence
/// is about was therefore never built: `Before` recorded, the primitive
/// failed, `After` not claimed. A funnel that claimed `After` from an
/// unconditional cleanup guard would say an object is present and
/// referenced when the child that would have written it exited non-zero.
///
/// Both funnel shapes are driven: the shared `funnel()` helper, and the
/// hand-rolled `commit_tree` sequence that also carries `IdUnread`.
#[test]
fn a_git_child_that_fails_inside_a_funnel_records_before_and_never_claims_after() {
    /// One failing drive: it runs a Git child that exits non-zero inside a
    /// funnel body and answers whether the call really failed.
    type FailingDrive = Box<dyn Fn(&mut dyn EffectHooks) -> bool>;
    let cases: Vec<(&str, EffectSiteId, FailingDrive)> = vec![
        (
            "the shared funnel (Object.ProposalCherryPick)",
            EffectSiteId::Object(ObjectSite::ProposalCherryPick),
            Box::new(|hooks: &mut dyn EffectHooks| {
                let fixture = Fixture::created("funnel-failure-cherry");
                let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
                fixture
                    .manager
                    .proposal_cherry_pick(hooks, &slot, ABSENT_COMMIT)
                    .is_err()
            }),
        ),
        (
            "the commit-tree sequence (Object.CandidateCommitTree)",
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
            Box::new(|hooks: &mut dyn EffectHooks| {
                let fixture = Fixture::created("funnel-failure-commit");
                fixture
                    .manager
                    .candidate_commit_tree(
                        hooks,
                        ABSENT_COMMIT,
                        &fixture.head,
                        "upstroke: candidate",
                    )
                    .is_err()
            }),
        ),
    ];

    for (what, site, drive) in cases {
        let (mut hooks, shared) = harness();
        assert!(
            drive(&mut hooks),
            "{what}: the child was supposed to fail and did not"
        );
        let harness = shared.lock().expect("harness");
        assert_eq!(
            harness.count(site, HookPhase::Before),
            1,
            "{what}: the funnel was entered, so Before fired once"
        );
        assert_eq!(
            harness.count(site, HookPhase::After),
            0,
            "{what}: the primitive failed, so there is no object present and referenced                  for After to be claiming"
        );
    }
}

/// Two generations of one task key are two different worktrees
/// (`PR5-WORKSPACE-010`).
///
/// `manager`: "detached linked worktrees with durable synced intents
/// (`tasks/k<key>-g<gen>`, `merge/s<seq>`)". Every Task slot in this file
/// is built at a single generation, so the two paths that would collide
/// were never both constructed and dropping `-g<generation>` from
/// `relative()` was invisible. `intent_name` still carried the generation,
/// and it is `intent_name` the round-trip tests exercise — so the
/// injectivity they prove is the file name's, not the worktree path's.
#[test]
fn two_generations_of_one_task_key_are_two_worktrees() {
    let fixture = Fixture::created("generations");
    let first = fixture.task("alpha", 0);
    let second = fixture.task("alpha", 1);

    assert_ne!(
        fixture.manager.slot_path(&first),
        fixture.manager.slot_path(&second),
        "one key at two generations must not name one directory"
    );
    assert!(
        first.relative().ends_with("tasks/kalpha-g0"),
        "the packet spells it tasks/k<key>-g<gen>: {}",
        first.relative().display()
    );
    assert!(
        second.relative().ends_with("tasks/kalpha-g1"),
        "{}",
        second.relative().display()
    );

    // And both really exist at once, which is the state a collision
    // destroys: the second add would land in the first's checkout.
    fixture.add_task(&mut NoHooks, "alpha", 0);
    fixture.add_task(&mut NoHooks, "alpha", 1);
    for slot in [&first, &second] {
        assert_eq!(
            fixture
                .manager
                .quiescence(
                    &fixture.manager.slot_path(slot),
                    &Quiescence::AtBase(fixture.head.clone())
                )
                .expect("verify"),
            Ok(()),
            "{slot:?} is its own quiescent worktree"
        );
    }
    assert_eq!(
        fixture
            .manager
            .worktree_records()
            .expect("records")
            .iter()
            .filter(|record| record.path().starts_with(fixture.manager.execution_root()))
            .count(),
        2,
        "two registrations, not one directory registered twice"
    );
}

/// A task worktree is **detached** even when the commit-ish is a branch
/// name (`PR5-WORKSPACE-012`).
///
/// `git worktree add <path> <sha>` detaches HEAD with or without
/// `--detach`, and every fixture in this file passes a raw 40-hex id — so
/// the flag was behaviour-neutral on everything the suite built, and
/// nothing ever read HEAD's attachment state after an add or enumerated the
/// refs an add created. A branch name is the one commit-ish where the flag
/// decides, and without it `git worktree add` checks the branch out **and
/// locks it to that worktree**, which is the state `integration_ref`'s
/// "never checked out" forbids for the run namespace.
#[test]
fn a_task_worktree_is_detached_even_when_the_base_names_a_branch() {
    let fixture = Fixture::created("detached");
    let slot = fixture.task("alpha", 1);
    let before: BTreeSet<String> = fixture
        .manager
        .refs_under("refs/heads")
        .expect("refs")
        .into_iter()
        .map(|(name, _)| name)
        .collect();

    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, "side")
        .expect("add at a branch NAME, not a sha");

    let path = fixture.manager.slot_path(&slot);
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"]),
        fixture.side,
        "the worktree is at the branch's commit"
    );
    assert_eq!(
        git(&path, &["rev-parse", "--symbolic-full-name", "HEAD"]),
        "HEAD",
        "and its HEAD is detached rather than pointing at refs/heads/side"
    );
    let after: BTreeSet<String> = fixture
        .manager
        .refs_under("refs/heads")
        .expect("refs")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(after, before, "the add created and moved no branch ref");
}

/// The one rule that picks the manifest's entry out of the index's records
/// and out of the directory's ([`name_spelling`]): the exact spelling when it
/// is listed, else the one that differs by ASCII case alone, else nothing —
/// and never an entry under the name. Pinned on every platform, because only a
/// checkout that folds case exercises the variant arm through a capture.
#[test]
fn the_manifests_spelling_is_the_exact_one_when_listed_and_the_case_variant_otherwise() {
    let name = RESOLUTION_MANIFEST.as_bytes();
    let exact: &[u8] = b".upstroke-resolved";
    let variant: &[u8] = b".Upstroke-Resolved";
    let upper: &[u8] = b".UPSTROKE-RESOLVED";
    let under: &[u8] = b".upstroke-resolved/data.txt";
    let under_variant: &[u8] = b".UPSTROKE-RESOLVED/data.txt";
    assert_eq!(name_spelling(&[], name), None);
    assert_eq!(name_spelling(&[under, under_variant], name), None);
    assert_eq!(name_spelling(&[variant], name), Some(variant));
    assert_eq!(name_spelling(&[under_variant, upper], name), Some(upper));
    assert_eq!(
        name_spelling(&[variant, exact], name),
        Some(exact),
        "exact first, whatever the order"
    );
    assert_eq!(name_spelling(&[exact, variant], name), Some(exact));
    assert_eq!(
        name_spelling(&[b".upstroke-resolved.bak", b".upstroke-resolve"], name),
        None
    );
}

/// Each commit-tree site commits onto the **recorded** parent after HEAD
/// has moved (`PR5-WORKSPACE-023`, `PR5-WORKSPACE-042`).
///
/// `snapshots` says "the snapshot funnel first creates an ephemeral commit
/// of that tree on **the recorded parent**", and `candidate` says
/// `parent_sha == base_sha`. Both were asserted against a base the
/// repository's HEAD already equalled, so `commit-tree <tree> -p <recorded>`
/// and a body that had re-read the world produced the same commit. The
/// manipulation is one line — move HEAD — and it is the only one that
/// separates a primitive that honours its argument from one that does not.
#[test]
fn the_commit_tree_sites_use_the_recorded_parent_and_not_current_head() {
    let fixture = Fixture::created("recorded-parent");
    let tree = git(&fixture.base, &["rev-parse", "HEAD^{tree}"]);
    let recorded = fixture.head.clone();

    git(
        &fixture.base,
        &["checkout", "-q", "--detach", &fixture.side],
    );
    assert_eq!(
        git(&fixture.base, &["rev-parse", "HEAD"]),
        fixture.side,
        "HEAD moved off the recorded parent"
    );
    assert_ne!(fixture.side, recorded);

    for (what, commit) in [
        (
            "snapshot",
            fixture
                .manager
                .snapshot_commit_tree(&mut NoHooks, &tree, &recorded)
                .expect("the ephemeral snapshot commit"),
        ),
        (
            "candidate",
            fixture
                .manager
                .candidate_commit_tree(&mut NoHooks, &tree, &recorded, "upstroke: candidate")
                .expect("the candidate commit"),
        ),
    ] {
        let parents = git(
            &fixture.base,
            &["rev-list", "--parents", "-n", "1", &commit],
        );
        let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
        assert_eq!(
            parents,
            vec![recorded.as_str()],
            "{what}: the sole parent is the recorded one, not current HEAD ({})",
            fixture.side
        );
        assert_eq!(
            git(&fixture.base, &["rev-parse", &format!("{commit}^{{tree}}")]),
            tree,
            "{what}: the tree is the supplied one"
        );
    }
}

/// An undecodable byte in a rename **source** makes the region repo-wide
/// (`PR5-WORKSPACE-036`).
///
/// `path_policy.actual`: "both rename endpoints; NUL-delimited bytes;
/// GitPath byte-safe; **undecodable -> repo-wide**". The lane had solid
/// coverage on each axis separately and never their intersection: every
/// rename fixture's four endpoints are valid UTF-8, and every undecodable
/// fixture plants its bad byte in a single-endpoint record. So the one
/// field a source-dropping decoder treats differently was never hostile,
/// and "both endpoints or repo-wide" could not be told from "the
/// destination, plus the source when it happens to decode" — which loses a
/// path another owner may hold a lease on, silently.
#[test]
fn an_undecodable_rename_source_makes_the_region_repo_wide() {
    // A rename whose DESTINATION is perfectly ordinary, so a decoder that
    // returns what it could read returns something plausible.
    let source_bad = status_record(b"R100", &[b"src/\xff\xfe.rs", b"archive/auth.rs"]);
    assert!(
        decode_changed_paths(&source_bad).is_repo_wide(),
        "an undecodable rename source is not a path that may be quietly dropped"
    );

    // The other endpoint, and a copy record, so this is the field rather
    // than the record kind.
    let destination_bad = status_record(b"R100", &[b"src/auth.rs", b"archive/\xff.rs"]);
    assert!(decode_changed_paths(&destination_bad).is_repo_wide());
    let copy_source_bad = status_record(b"C75", &[b"src/\xff.rs", b"copy/auth.rs"]);
    assert!(decode_changed_paths(&copy_source_bad).is_repo_wide());

    // And the same record with both endpoints decodable is NOT repo-wide,
    // so the assertions above are about the undecodable byte rather than
    // about rename records in general.
    let both_fine = status_record(b"R100", &[b"src/auth.rs", b"archive/auth.rs"]);
    let decoded = decode_changed_paths(&both_fine);
    assert!(!decoded.is_repo_wide());
    let paths: Vec<&str> = decoded
        .prefixes()
        .expect("decoded")
        .iter()
        .map(GitPath::as_str)
        .collect();
    assert_eq!(paths, vec!["archive/auth.rs", "src/auth.rs"]);
}

/// A repository at `dir` with one committed file, `f.txt`, which the
/// repository's own configuration then puts under a clean filter that writes
/// `marker`, and which then holds new content of its committed length; its
/// commit.
#[cfg(unix)]
fn a_repository_with_the_planted_filter(dir: &Path, marker: &Path) -> String {
    create_dir(dir);
    git(dir, &["init", "-q"]);
    write_file(&dir.join("f.txt"), b"one\n");
    git(dir, &["add", "f.txt"]);
    git(
        dir,
        &[
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=tests@upstroke.local",
            "commit",
            "-q",
            "-m",
            "one",
        ],
    );
    write_file(&dir.join(".gitattributes"), b"f.txt filter=planted\n");
    git(
        dir,
        &[
            "config",
            "filter.planted.clean",
            &format!("printf 'ran\\n' >> '{}'; cat", marker.display()),
        ],
    );
    // The committed length, or Git sees the change without reading the file.
    write_file(&dir.join("f.txt"), b"two\n");
    git(dir, &["rev-parse", "HEAD"])
}

/// `candidate_stage` holds after the declared resolutions: a conflicted path
/// a repository now stands in, declared resolved, is recorded by the
/// resolution's `git add` as one entry of mode 160000, and the staging stops
/// there, before any Git starts inside the repository, returning
/// `Ok(Some(sentence))` with the path in the sentence. Called directly,
/// because the capture's own question would answer first.
#[cfg(unix)]
#[test]
fn staging_stops_at_a_repository_a_declared_resolution_recorded() {
    let fixture = Fixture::created("stage-resolution-repository");
    let (slot, checkout, _) = a_conflicted_repair_slot(&fixture);
    let marker = fixture.root.join("planted-ran");
    super::fixture::remove_file(&checkout.join("a.txt"));
    a_repository_with_the_planted_filter(&checkout.join("a.txt"), &marker);

    let staged = fixture.manager.candidate_stage(
        &mut NoHooks,
        &slot,
        &[DeclaredResolution {
            path: "a.txt".to_owned(),
            kind: ResolutionKind::Resolved,
        }],
    );
    match staged {
        Ok(Some(sentence)) => {
            assert!(sentence.contains("`a.txt`"), "{sentence}");
        }
        other => panic!("the staging stops at the recorded repository: {other:?}"),
    }
    let recorded = git(&checkout, &["ls-files", "--stage", "--", "a.txt"]);
    assert!(
        recorded.starts_with("160000 "),
        "the resolution's `git add` recorded the repository: {recorded}"
    );
    assert!(
        !marker.exists(),
        "no Git started inside the repository: {}",
        marker.display()
    );
}

/// `candidate_stage` holds with no declared resolution too: an index that
/// records an entry of mode 160000 stops the staging, which returns
/// `Ok(Some(sentence))` with the path in the sentence, and nothing more is
/// staged.
#[test]
fn staging_stops_at_a_recorded_repository_without_a_resolution() {
    let fixture = Fixture::created("stage-recorded-repository");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    git(
        &checkout,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},vendored", fixture.head),
        ],
    );
    write_file(&checkout.join("beside.txt"), b"untracked\n");

    match fixture.manager.candidate_stage(&mut NoHooks, &slot, &[]) {
        Ok(Some(sentence)) => {
            assert!(sentence.contains("`vendored`"), "{sentence}");
        }
        other => panic!("the staging stops at the recorded repository: {other:?}"),
    }
    assert_eq!(
        git(&checkout, &["ls-files", "--", "beside.txt"]),
        "",
        "the untracked file beside it is still not in the index"
    );
}

/// The read of the index's unmerged entries starts Git inside no repository
/// the index records, and still answers a conflict over one by its path.
#[cfg(unix)]
#[test]
fn reading_the_unmerged_entries_enters_no_repository() {
    let fixture = Fixture::created("unmerged-read-repository");
    let recorded = |key: &str, marker: &Path| -> (Slot, PathBuf) {
        let slot = fixture.add_task(&mut NoHooks, key, 1);
        let checkout = fixture.manager.slot_path(&slot);
        let commit = a_repository_with_the_planted_filter(&checkout.join("vendored"), marker);
        git(
            &checkout,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{commit},vendored"),
            ],
        );
        (slot, checkout)
    };

    let plain_marker = fixture.root.join("planted-ran-by-plain-git");
    let (_, plain) = recorded("bravo", &plain_marker);
    let listed = git_out(
        &plain,
        &["diff-files", "--name-status", "--diff-filter=U", "-z"],
    );
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(
        plain_marker.exists(),
        "plain `diff-files` starts Git inside the recorded repository, so the marker \
         measures something"
    );

    let marker = fixture.root.join("planted-ran");
    let (slot, checkout) = recorded("alpha", &marker);
    assert_eq!(
        fixture
            .manager
            .unresolved_conflicts(&slot)
            .expect("the unmerged read"),
        Vec::<String>::new()
    );
    let unpicked = fixture
        .manager
        .proposal_state(&slot, &fixture.head)
        .expect("the proposal's state");
    assert!(
        matches!(unpicked, ProposalState::Unclassified { .. }),
        "nothing was picked here: {unpicked:?}"
    );
    assert!(
        !marker.exists(),
        "the unmerged read started no Git inside the repository: {}",
        marker.display()
    );

    let zero = "0".repeat(fixture.head.len());
    git_with_input(
        &checkout,
        &["update-index", "--index-info"],
        format!(
            "0 {zero}\tvendored\n160000 {} 1\tvendored\n160000 {} 2\tvendored\n\
             160000 {} 3\tvendored\n",
            fixture.seed, fixture.head, fixture.side
        )
        .as_bytes(),
    );
    assert_eq!(
        fixture
            .manager
            .unresolved_conflicts(&slot)
            .expect("the unmerged read"),
        vec!["vendored".to_owned()],
        "a conflict over a recorded repository is still answered by its path"
    );
    match fixture
        .manager
        .proposal_state(&slot, &fixture.head)
        .expect("the proposal's state")
    {
        ProposalState::Conflict { paths } => assert_eq!(
            paths,
            crate::topology::paths::PathSet::Prefixes {
                paths: vec!["vendored".into()],
            },
            "the proposal's state names the same path"
        ),
        other => panic!("a conflict over a recorded repository is a conflict: {other:?}"),
    }
}

/// The read of a slot's unstaged changes starts Git inside no repository the
/// index records, also where the settings on submodules ask for that look. It
/// still sees a commit made there, also where the settings hide it.
#[cfg(unix)]
#[test]
fn reading_the_unstaged_changes_enters_no_repository() {
    let fixture = Fixture::created("unstaged-read-repository");
    let recorded = |key: &str, marker: &Path| -> (PathBuf, String) {
        let slot = fixture.add_task(&mut NoHooks, key, 1);
        let checkout = fixture.manager.slot_path(&slot);
        let commit = a_repository_with_the_planted_filter(&checkout.join("vendored"), marker);
        let entry = format!("160000,{commit},vendored");
        git(&checkout, &["update-index", "--add", "--cacheinfo", &entry]);
        (checkout, commit)
    };
    let ignoring = |checkout: &Path, what: &str| {
        let modules = format!(
            "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n\tignore = {what}\n"
        );
        write_file(&checkout.join(".gitmodules"), modules.as_bytes());
        git(checkout, &["add", ".gitmodules"]);
        git(&fixture.base, &["config", "diff.ignoreSubmodules", what]);
    };
    let plain_status = |checkout: &Path| {
        git(
            checkout,
            &[
                "status",
                "--porcelain=v1",
                "--no-renames",
                "--untracked-files=all",
            ],
        )
    };
    let read = |checkout: &Path| {
        classify(
            EffectSiteId::Object(ObjectSite::CandidateStage),
            &ResidueTarget::new(&fixture.base).at(checkout),
        )
    };

    let plain_marker = fixture.root.join("planted-ran-by-plain-git");
    let (plain, _) = recorded("bravo", &plain_marker);
    ignoring(&plain, "none");
    let seen = plain_status(&plain);
    assert!(
        plain_marker.exists(),
        "plain `git status` starts Git inside the recorded repository, so the marker measures \
         something: {seen}"
    );

    let marker = fixture.root.join("planted-ran");
    let (checkout, commit) = recorded("alpha", &marker);
    ignoring(&checkout, "none");
    let changed_files = read(&checkout);
    assert!(
        !marker.exists(),
        "the read started no Git inside the repository"
    );
    assert_eq!(
        changed_files,
        ObjectResidue::After,
        "`git add -A` could stage nothing here"
    );

    // Neither command reads a file of the repository, so neither runs the filter.
    let vendored = checkout.join("vendored");
    let next = git(
        &vendored,
        &[
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=tests@upstroke.local",
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            &commit,
            "-m",
            "two",
        ],
    );
    git(&vendored, &["update-ref", "HEAD", &next]);
    ignoring(&checkout, "all");
    let new_commit = read(&checkout);
    assert!(!marker.exists(), "nor did the read of the new commit");
    assert_ne!(
        new_commit,
        ObjectResidue::After,
        "a commit the index does not record is not staged yet"
    );
    let hidden = plain_status(&checkout);
    assert!(
        !hidden.contains("M vendored"),
        "plain `git status` leaves that commit out, so the settings hide something: {hidden}"
    );
}

/// `candidate_diff` shows a submodule's change whatever the repository's
/// settings would hide: the removal and the addition of an entry of mode
/// 160000, between two trees written with plain Git, under a gitmodules file
/// that says `ignore = all`, under `diff.ignoreSubmodules` set to `all`, and
/// under `diff.submodule` set to `log` and then to `diff`. Each row starts
/// with the settings of the others unset.
#[test]
fn the_candidate_diff_shows_a_submodules_change_whatever_the_settings_hide() {
    let fixture = Fixture::created("candidate-diff-submodule");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let trees = |gitmodules: &str| -> (String, String) {
        write_file(&checkout.join(".gitmodules"), gitmodules.as_bytes());
        git(&checkout, &["add", ".gitmodules"]);
        git(
            &checkout,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{},vendored", fixture.seed),
            ],
        );
        let with = git(&checkout, &["write-tree"]);
        git(&checkout, &["update-index", "--force-remove", "vendored"]);
        (with, git(&checkout, &["write-tree"]))
    };
    let plain = "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n";
    let ignored =
        "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n\tignore = all\n";
    for (what, gitmodules, setting) in [
        ("the gitmodules file says `ignore = all`", ignored, None),
        (
            "`diff.ignoreSubmodules` is `all`",
            plain,
            Some(("diff.ignoreSubmodules", "all")),
        ),
        (
            "`diff.submodule` is `log`",
            plain,
            Some(("diff.submodule", "log")),
        ),
        (
            "`diff.submodule` is `diff`",
            plain,
            Some(("diff.submodule", "diff")),
        ),
    ] {
        for key in ["diff.ignoreSubmodules", "diff.submodule"] {
            let unset = git_out(&fixture.base, &["config", "--unset-all", key]);
            assert!(
                matches!(unset.status.code(), Some(0 | 5)),
                "{what}: unsetting {key}: {unset:?}"
            );
        }
        if let Some((key, value)) = setting {
            git(&fixture.base, &["config", key, value]);
        }
        let (with, without) = trees(gitmodules);
        for (direction, from, to, line) in [
            ("the removal", &with, &without, "deleted file mode 160000"),
            ("the addition", &without, &with, "new file mode 160000"),
        ] {
            let hidden = git(&checkout, &["diff", from, to, "--"]);
            assert!(
                !hidden.contains(line),
                "{what}, {direction}: plain `git diff` leaves `{line}` out, so the setting \
                 hides something: {hidden}"
            );
            let diff = fixture
                .manager
                .candidate_diff(&slot, from, to)
                .expect("the candidate diff");
            assert!(diff.contains(line), "{what}, {direction}: {diff}");
        }
    }
}

/// `changed_paths` names a submodule's change whatever the repository's
/// settings would hide, as the candidate diff shows it: a base that holds an
/// entry of mode 160000 and a gitmodules file, against an index that no longer
/// holds the entry, and a base without the entry against an index that holds
/// it, all written with plain Git, under a gitmodules file that says `ignore =
/// all` and then under `diff.ignoreSubmodules` set to `all`.
#[test]
fn the_changed_paths_name_a_submodules_change_whatever_the_settings_hide() {
    let fixture = Fixture::created("changed-paths-submodule");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    let entry = format!("160000,{},vendored", fixture.seed);
    let add_the_entry = || {
        git(
            &checkout,
            &["update-index", "--add", "--cacheinfo", entry.as_str()],
        );
    };
    let remove_the_entry = || {
        git(&checkout, &["update-index", "--force-remove", "vendored"]);
    };
    let commit_the_index = |message: &str| -> String {
        let tree = git(&checkout, &["write-tree"]);
        git(
            &checkout,
            &[
                "-c",
                "user.name=upstroke tests",
                "-c",
                "user.email=tests@upstroke.local",
                "commit-tree",
                &tree,
                "-m",
                message,
            ],
        )
    };
    for (what, gitmodules, setting) in [
        (
            "the gitmodules file says `ignore = all`",
            "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n\tignore = all\n",
            None,
        ),
        (
            "`diff.ignoreSubmodules` is `all`",
            "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n",
            Some("all"),
        ),
    ] {
        if let Some(value) = setting {
            git(&fixture.base, &["config", "diff.ignoreSubmodules", value]);
        }
        let named = |direction: &str, base: &str| {
            let hidden = git(&checkout, &["diff", "--cached", "--name-status", base]);
            assert!(
                !hidden.contains("vendored"),
                "{what}, {direction}: plain `git diff --cached --name-status` leaves the path \
                 out, so the setting hides something: {hidden}"
            );
            let captured = fixture
                .manager
                .changed_paths(&slot, base)
                .expect("the changed paths");
            let paths: Vec<&str> = captured
                .prefixes()
                .expect("decoded")
                .iter()
                .map(GitPath::as_str)
                .collect();
            assert_eq!(paths, vec!["vendored"], "{what}, {direction}");
        };
        write_file(&checkout.join(".gitmodules"), gitmodules.as_bytes());
        git(&checkout, &["add", ".gitmodules"]);
        add_the_entry();
        let holding = commit_the_index("a base that holds the entry");
        remove_the_entry();
        named("the removed entry", &holding);
        let lacking = commit_the_index("a base without the entry");
        add_the_entry();
        named("the added entry", &lacking);
        remove_the_entry();
    }
}

/// The switches for the filters and the merge drivers, from the names the
/// configuration lists ([`configured_program_switches`]): a filter's
/// four and a merge driver's one, once for each program whatever keys name it
/// and in a stable order, its name read whole between the key's first and last
/// dot; nothing for a key with one dot or of another section; and a refusal
/// naming the key for a name with an equals sign, which `-c` cannot carry.
/// Pure, so pinned on every platform.
#[test]
fn the_switches_name_each_filter_and_driver_once_and_refuse_an_equals_sign() {
    let filter = |name: &str| -> Vec<String> {
        ["process=", "clean=", "smudge=", "required=false"]
            .iter()
            .flat_map(|setting| ["-c".to_owned(), format!("filter.{name}.{setting}")])
            .collect()
    };
    let driver = |name: &str| -> Vec<String> {
        vec![
            "-c".to_owned(),
            format!(
                "merge.{name}.driver=git merge-file -L ours -L base -L theirs \
                 --marker-size=%L %A %O %B || exit 1"
            ),
        ]
    };
    let switches = |names: &[u8]| -> Vec<String> {
        configured_program_switches(names, &["filter", "merge"])
            .expect("every name here can be switched off")
            .into_iter()
            .map(|switch| switch.into_string().expect("a UTF-8 switch"))
            .collect()
    };

    assert_eq!(
        switches(b"filter.lfs.clean\0filter.lfs.smudge\0filter.lfs.process\0filter.lfs.required\0"),
        filter("lfs"),
        "several keys of one filter give its four switches once"
    );
    assert_eq!(
        switches(
            b"merge.Our Driver.name\0filter.a.b.c.clean\0merge.Our Driver.driver\0\
              filter..smudge\0filter.a.b.c.smudge\0"
        ),
        [filter(""), filter("a.b.c"), driver("Our Driver")].concat(),
        "a name with dots, a name with a space and capitals and an empty name are each read \
         whole and switched off once"
    );
    assert_eq!(
        switches(
            b"merge.conflictstyle\0merge.default\0filter.x\0core.hookspath\0\
              diff.planted.textconv\0remote.origin.url\0\0"
        ),
        Vec::<String>::new(),
        "a key with one dot and a key of another section name no program"
    );
    assert_eq!(switches(b""), Vec::<String>::new(), "nothing is listed");

    for (names, key) in [
        (&b"core.bare\0filter.a=b.clean\0"[..], "filter.a=b.clean"),
        (&b"merge.=.driver\0"[..], "merge.=.driver"),
    ] {
        match configured_program_switches(names, &["filter", "merge"]) {
            Err(UpstrokeError::Refused { message }) => {
                assert!(
                    message.contains(&format!("`{key}`")),
                    "the refusal names the key: {message}"
                );
                assert!(
                    message.contains("equals sign") && message.contains("rename"),
                    "and says why the name cannot be switched off and to rename it: {message}"
                );
            }
            other => panic!("a name with an equals sign is refused: {other:?}"),
        }
    }
}

/// The five hook events a command of the engine can reach, in the order the
/// switches name them.
const HOOK_EVENTS: [&str; 5] = [
    "post-checkout",
    "post-index-change",
    "reference-transaction",
    "prepare-commit-msg",
    "post-commit",
];

/// The arguments an answer about configured hooks begins with, whatever the
/// configuration names: each of [`HOOK_EVENTS`] switched off.
fn events_switched_off() -> Vec<String> {
    HOOK_EVENTS
        .iter()
        .flat_map(|event| ["-c".to_owned(), format!("hook.{event}.enabled=false")])
        .collect()
}

/// The switches for the hooks the configuration names
/// ([`configured_program_switches`] asked for `hook`): the five events first,
/// also where nothing is named, and then one switch for each hook, once
/// whatever keys name it, its name read whole between the key's first and last
/// dot. A key with one dot, a key of another section and a key of a section
/// that was not asked for give nothing, an equals sign in the name included;
/// a hook's own name with an equals sign is refused by its key. Pure, so
/// pinned on every platform.
#[test]
fn the_switches_name_each_configured_hook_once() {
    let hook =
        |name: &str| -> Vec<String> { vec!["-c".to_owned(), format!("hook.{name}.enabled=false")] };
    let answer = |names: &[u8], sections: &[&'static str]| -> Vec<String> {
        configured_program_switches(names, sections)
            .expect("every name asked about here can be switched off")
            .into_iter()
            .map(|switch| switch.into_string().expect("a UTF-8 switch"))
            .collect()
    };

    assert_eq!(
        answer(b"", &["hook"]),
        events_switched_off(),
        "the events are switched off where the configuration names nothing"
    );
    assert_eq!(
        answer(
            b"hook.lint.command\0hook.My Hook.event\0hook.lint.event\0hook.a.b.c.command\0\
              hook..command\0",
            &["hook"]
        ),
        [
            events_switched_off(),
            hook(""),
            hook("My Hook"),
            hook("a.b.c"),
            hook("lint")
        ]
        .concat(),
        "an empty name, a name with a space and capitals and a name with dots are each read \
         whole, and a hook two keys name is switched off once"
    );
    assert_eq!(
        answer(
            b"hook.jobs\0hooks.lint.command\0filter.lfs.clean\0filter.a=b.clean\0\
              merge.ours.driver\0merge.=.driver\0core.hookspath\0\0",
            &["hook"]
        ),
        events_switched_off(),
        "a key with one dot and a key of another section name no hook"
    );
    match configured_program_switches(b"core.bare\0hook.a=b.command\0", &["hook"]) {
        Err(UpstrokeError::Refused { message }) => assert!(
            message.contains("`hook.a=b.command`")
                && message.contains("a hook whose name contains an equals sign")
                && message.contains("rename the hook"),
            "the refusal names the key, says why the hook cannot be switched off and to \
             rename it: {message}"
        ),
        other => panic!("a hook's name with an equals sign is refused: {other:?}"),
    }

    let one_of_each = b"merge.ours.driver\0hook.lint.command\0filter.lfs.clean\0";
    let filters_and_drivers = answer(one_of_each, &["filter", "merge"]);
    let (filter, driver) = filters_and_drivers.split_at(8);
    assert_eq!(
        answer(one_of_each, &["filter", "hook", "merge"]),
        [
            events_switched_off(),
            filter.to_vec(),
            hook("lint"),
            driver.to_vec()
        ]
        .concat(),
        "asked for all three, a filter, a hook and a merge driver each give theirs"
    );
    assert_eq!(
        answer(
            b"hook.lint.command\0hook.a=b.command\0",
            &["filter", "merge"]
        ),
        Vec::<String>::new(),
        "asked for filters and merge drivers alone, a hook's key gives nothing"
    );

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;
        let mut wanted: Vec<OsString> = events_switched_off()
            .into_iter()
            .map(OsString::from)
            .collect();
        wanted.push(OsString::from("-c"));
        wanted.push(OsString::from_vec(b"hook.\xff.enabled=false".to_vec()));
        assert_eq!(
            configured_program_switches(b"hook.\xff.command\0", &["hook"])
                .expect("a name that is no UTF-8 can be switched off on Unix"),
            wanted,
            "a name's bytes are kept as they are"
        );
    }
}

/// Every command of the manager that can reach a hook has the configured
/// hooks switched off, and no other command is changed. With one hook in the
/// managed base's configuration, set after the manager was derived, the
/// arguments [`WorkspaceManager::command`] gives a command are what it is
/// started with, and between those every command has and its own stand: for
/// `add -A` in a slot and for `update-ref` and `worktree add` at the base, the
/// five events and then the hook by its name; for `rev-parse` in the slot and
/// for `worktree list` and `for-each-ref` at the base, nothing. The names a
/// machine's own configuration gives may stand there too, so the hook's switch
/// is looked for among them; at the base they are hooks alone. The base is
/// named as the manager spells it, because a temporary directory can have a
/// second spelling. `worktree` is still seen as the command behind the
/// switches: its environment goes without [`INDEX_SELECTOR`], and that of
/// `update-ref` does not.
#[test]
fn every_command_that_can_reach_a_hook_switches_the_configured_ones_off() {
    let fixture = Fixture::created("hook-switches-by-command");
    let base = fixture.manager.base();
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    git(base, &["config", "hook.mine.command", "true"]);
    git(base, &["config", "hook.mine.event", "post-commit"]);

    let argv = |args: &[&str]| -> Vec<OsString> { args.iter().map(OsString::from).collect() };
    let put_between = |cwd: &Path, args: &[&str]| -> Vec<String> {
        let plain = fixture.manager.command(cwd, &argv(args));
        let plain: Vec<&OsStr> = plain.get_args().collect();
        let prepared = fixture
            .manager
            .prepared(cwd, &argv(args))
            .expect("no name here stops a command");
        let prepared: Vec<&OsStr> = prepared.get_args().collect();
        let (every_commands, own) = plain.split_at(plain.len() - args.len());
        assert!(
            prepared.starts_with(every_commands) && prepared.ends_with(own),
            "`git {}` is started with {prepared:?}, and every command has {every_commands:?}",
            args.join(" ")
        );
        prepared[every_commands.len()..prepared.len() - own.len()]
            .iter()
            .map(|switch| switch.to_str().expect("a UTF-8 switch").to_owned())
            .collect()
    };

    for (cwd, args) in [
        (checkout.as_path(), &["add", "-A"][..]),
        (base, &["update-ref", "refs/heads/moved", "HEAD"][..]),
        (base, &["worktree", "add", "--detach", "beside"][..]),
    ] {
        let what = args.join(" ");
        let switches = put_between(cwd, args);
        assert!(
            switches.starts_with(&events_switched_off()),
            "`git {what}`: the events come first: {switches:?}"
        );
        let named: Vec<&[String]> = switches[2 * HOOK_EVENTS.len()..].chunks(2).collect();
        assert!(
            named.contains(&&["-c".to_owned(), "hook.mine.enabled=false".to_owned()][..]),
            "`git {what}`: the hook is switched off by its name: {switches:?}"
        );
        assert!(
            cwd != base
                || named
                    .iter()
                    .all(|switch| switch.len() == 2 && switch[1].starts_with("hook.")),
            "`git {what}`: at the base hooks alone are switched off: {switches:?}"
        );
    }
    for (cwd, args) in [
        (checkout.as_path(), &["rev-parse", "HEAD"][..]),
        (base, &["worktree", "list", "--porcelain"][..]),
        (base, &["for-each-ref", "refs/heads"][..]),
    ] {
        assert_eq!(
            put_between(cwd, args),
            Vec::<String>::new(),
            "`git {}` reaches no hook and is started as it is",
            args.join(" ")
        );
    }

    let goes_without_the_selector = |args: &[&str]| -> bool {
        fixture
            .manager
            .prepared(base, &argv(args))
            .expect("no name here stops a command")
            .get_envs()
            .any(|(name, value)| name == OsStr::new(INDEX_SELECTOR) && value.is_none())
    };
    assert!(
        goes_without_the_selector(&["worktree", "add", "--detach", "beside"]),
        "a `git worktree` command at the base goes without {INDEX_SELECTOR}"
    );
    assert!(
        !goes_without_the_selector(&["update-ref", "refs/heads/moved", "HEAD"]),
        "and `git update-ref` keeps the one it inherits"
    );
}

/// A hook whose name holds an equals sign, which no switch can carry, stops
/// each command that could run it before Git does anything, on every version
/// of Git, and stops no other. With a hook `a=b` in the managed base's
/// configuration: a ref's move is refused and the ref stands where it stood; a
/// slot's add is refused, after the tries a failed add is given, and nothing
/// stands at its path; in a slot made before, the staging is refused and the
/// index holds the bytes it held, and so is a proposal's pick, and the slot's
/// head stands. Each refusal names the key. The read of the refs succeeds, and
/// with a filter `a=b` in the hook's place so does the ref's move, because at
/// the base a filter's name is not asked about.
#[test]
fn a_hook_named_with_an_equals_sign_stops_the_commands_that_could_run_it() {
    let fixture = Fixture::created("hook-equals-sign");
    let manager = &fixture.manager;
    let base = &fixture.base;
    let made = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = manager.slot_path(&made);
    write_file(&checkout.join("beside.txt"), b"untracked\n");
    let index = PathBuf::from(git(
        &checkout,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    ));
    let index_before = fs::read(&index).expect("the slot's index");
    let slot_head = git(&checkout, &["rev-parse", "HEAD"]);
    let namespace = format!("{RUN_REF_ROOT}/run-1/integration");
    let moved = format!("{namespace}/head");
    git(base, &["update-ref", &moved, &fixture.seed]);
    let unmade = fixture.task("bravo", 1);
    manager
        .write_intent(&mut NoHooks, &unmade)
        .expect("the intent");

    git(base, &["config", "hook.a=b.command", "true"]);
    let move_the_ref = || {
        manager.compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &moved,
            &fixture.seed,
            &fixture.head,
        )
    };
    let refused = |what: &str, outcome: Result<(), UpstrokeError>| {
        let message = match outcome {
            Err(
                UpstrokeError::Refused { message } | UpstrokeError::RegistryRefused { message },
            ) => message,
            other => panic!("{what} is refused: {other:?}"),
        };
        assert!(
            message.contains("`hook.a=b.command`") && message.contains("rename the hook"),
            "{what}: the refusal names the key: {message}"
        );
    };

    refused("the ref's move", move_the_ref());
    assert_eq!(
        manager
            .refs_under(&namespace)
            .expect("the read of the refs"),
        vec![(moved.clone(), fixture.seed.clone())],
        "the ref stands where it stood, and the read of the refs is not stopped"
    );
    refused(
        "the slot's add",
        manager
            .add_worktree(&mut NoHooks, &unmade, &fixture.head)
            .map(|_| ()),
    );
    assert!(
        !manager.slot_path(&unmade).exists(),
        "nothing stands at the path of the slot that was not made"
    );
    refused(
        "the staging",
        manager
            .candidate_stage(&mut NoHooks, &made, &[])
            .map(|_| ()),
    );
    assert_eq!(
        fs::read(&index).expect("the slot's index"),
        index_before,
        "the slot's index holds the bytes it held"
    );
    refused(
        "the proposal's pick",
        manager
            .proposal_cherry_pick(&mut NoHooks, &made, &fixture.side)
            .map(|_| ()),
    );
    assert_eq!(
        git(&checkout, &["rev-parse", "HEAD"]),
        slot_head,
        "the slot's head stands where it stood"
    );

    git(base, &["config", "--unset", "hook.a=b.command"]);
    git(base, &["config", "filter.a=b.clean", "cat"]);
    move_the_ref().expect("a filter's name stops no command at the managed base");
    assert_eq!(
        manager
            .refs_under(&namespace)
            .expect("the read of the refs"),
        vec![(moved, fixture.head.clone())],
        "the ref has moved"
    );
}

/// `git worktree add` runs with the configured hooks switched off by name, on
/// every version of Git: a program Git starts inherits what `-c` set, so the
/// add itself shows its switches. A commit puts one file under the filter
/// `probe`, whose smudge command appends the answer of `git config --get
/// hook.mine.enabled` to a file outside the repository and copies its input.
/// A slot added at that commit leaves `false` there while the configuration
/// names the hook `mine`, and an empty file once it does not. The same run
/// shows that the filters stay on at the managed base.
#[cfg(unix)]
#[test]
fn a_worktree_add_runs_with_the_configured_hooks_switched_off() {
    let fixture = Fixture::created("add-hook-switches");
    let base = &fixture.base;
    git(base, &["checkout", "-q", "--detach", &fixture.head]);
    write_file(&base.join(".gitattributes"), b"probed filter=probe\n");
    write_file(&base.join("probed"), b"probed\n");
    git(base, &["add", "--", ".gitattributes", "probed"]);
    git(base, &["commit", "-q", "-m", "a file under a filter"]);
    let commit = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);

    let answers = fixture.root.join("answers");
    git(
        base,
        &[
            "config",
            "filter.probe.smudge",
            &format!(
                "git config --get hook.mine.enabled >> '{}'; cat",
                answers.display()
            ),
        ],
    );
    git(base, &["config", "hook.mine.command", "true"]);
    git(base, &["config", "hook.mine.event", "post-commit"]);
    task_slot_at(&fixture, "alpha", &commit);
    let answered = fs::read_to_string(&answers).expect("the smudge command ran");
    assert!(
        answered.lines().next().is_some() && answered.lines().all(|line| line == "false"),
        "the hook is switched off in every program the add starts: {answered:?}"
    );

    super::fixture::remove_file(&answers);
    git(base, &["config", "--remove-section", "hook.mine"]);
    task_slot_at(&fixture, "bravo", &commit);
    assert_eq!(
        fs::read_to_string(&answers).expect("the smudge command ran"),
        "",
        "a hook the configuration does not name gets no switch"
    );
}

/// Configure the hook `name` for `event` in the managed base: it appends the
/// event's name to `marker`.
#[cfg(unix)]
fn configure_hook(fixture: &Fixture, name: &str, event: &str, marker: &Path) {
    let command = format!("echo {event} >> '{}'; :", marker.display());
    for (key, value) in [("event", event), ("command", command.as_str())] {
        git(
            &fixture.base,
            &["config", &format!("hook.{name}.{key}"), value],
        );
    }
}

/// No hook the configuration names runs for a command of the engine. One is
/// configured for each of [`HOOK_EVENTS`] and appends its event's name to a
/// marker outside the repository. Its own name differs from the event's,
/// because Git 2.55 refuses a hook that is named like an event. Through the
/// manager two slots are added, a change is staged and written as a
/// candidate's commit, a ref is created, moved and deleted, and a proposal is
/// picked: the marker does not exist afterwards. Then plain Git, in the same
/// repository, stages a file, commits it, adds a worktree and moves a ref: the
/// marker holds all five events.
///
/// Before 2.54 Git runs no configured hook, the marker never exists, and this
/// test shows nothing about the switches;
/// [`every_command_that_can_reach_a_hook_switches_the_configured_ones_off`]
/// and [`a_worktree_add_runs_with_the_configured_hooks_switched_off`] show
/// them on every version.
#[cfg(unix)]
#[test]
fn no_configured_hook_runs_for_an_engine_command() {
    let fixture = Fixture::created("engine-runs-no-hook");
    let manager = &fixture.manager;
    let base = &fixture.base;
    let marker = fixture.root.join("hooks-ran");
    for event in HOOK_EVENTS {
        configure_hook(&fixture, &format!("on-{event}"), event, &marker);
    }

    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    write_file(
        &manager.slot_path(&slot).join("change.txt"),
        b"the candidate's change\n",
    );
    manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the staging");
    let tree = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the tree");
    let candidate = manager
        .candidate_commit_tree(&mut NoHooks, &tree, &fixture.head, "a candidate")
        .expect("the commit");
    let candidates = format!("{RUN_REF_ROOT}/run-1/candidates/kalpha/1");
    manager
        .create_ref_zero_old(
            &mut NoHooks,
            RefSite::CreateCandidates,
            &candidates,
            &fixture.head,
        )
        .expect("the ref is created");
    manager
        .compare_and_swap_ref(
            &mut NoHooks,
            RefSite::CompareAndSwapIntegration,
            &candidates,
            &fixture.head,
            &candidate,
        )
        .expect("the ref moves");
    manager
        .delete_ref_expected_old(
            &mut NoHooks,
            RefSite::DeleteCandidatesRef,
            &candidates,
            &candidate,
        )
        .expect("the ref is deleted");
    let staging = fixture.add_task(&mut NoHooks, "bravo", 1);
    manager
        .proposal_cherry_pick(&mut NoHooks, &staging, &fixture.side)
        .expect("the pick");
    assert!(
        !marker.exists(),
        "a configured hook ran for the engine: {}",
        fs::read_to_string(&marker).unwrap_or_default()
    );

    write_file(&base.join("plain.txt"), b"plain Git's own\n");
    git(base, &["add", "--", "plain.txt"]);
    git(base, &["commit", "-q", "-m", "plain Git's own"]);
    let beside = fixture.root.join("plain-worktree");
    git(
        base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &beside.to_string_lossy(),
        ],
    );
    git(base, &["update-ref", "refs/heads/plain", "HEAD"]);
    if git_version() < (2, 54) {
        assert!(
            !marker.exists(),
            "Git before 2.54 runs no configured hook: {}",
            fs::read_to_string(&marker).unwrap_or_default()
        );
        return;
    }
    let ran = fs::read_to_string(&marker).expect("the hooks ran for plain Git");
    let ran: std::collections::BTreeSet<&str> = ran.lines().collect();
    assert_eq!(
        ran,
        HOOK_EVENTS.into_iter().collect(),
        "each of the five hooks runs for plain Git"
    );
}

/// The limit [`HOOK_EVENTS_SWITCHED_OFF`] states, held by a hook that only a
/// new worktree's configuration names. The managed base's configuration
/// includes a file on the condition that the Git directory lies below the
/// repository's `worktrees`, and that file names a hook for post-index-change,
/// which appends to a marker. So the read of the names at the base, before the
/// add, answers none, and the add itself reaches the hook. On Git 2.54 the
/// hook runs then. From 2.55 on the event is switched off and it does not, and
/// before 2.54 Git runs no configured hook. In the slot that was made, Git
/// reads the hook's name on every version, and an add by plain Git runs the
/// hook from 2.54 on.
#[cfg(unix)]
#[test]
fn a_hook_only_the_new_worktree_names_runs_in_no_add_from_git_2_55_on() {
    let fixture = Fixture::created("hook-named-by-a-new-worktree");
    let base = &fixture.base;
    let marker = fixture.root.join("late-hook-ran");
    let included = fixture.root.join("included");
    let included_name = included.to_string_lossy();
    for (key, value) in [
        ("hook.late.event", "post-index-change".to_owned()),
        (
            "hook.late.command",
            format!("echo ran >> '{}'; :", marker.display()),
        ),
    ] {
        git(base, &["config", "--file", &included_name, key, &value]);
    }
    let worktrees = fixture.manager.common_git_dir().join("worktrees");
    git(
        base,
        &[
            "config",
            &format!("includeIf.gitdir:{}/.path", worktrees.display()),
            &included_name,
        ],
    );
    let named = |directory: &Path| -> String {
        let output = git_out(directory, &["config", "--get", "hook.late.event"]);
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };

    assert_eq!(named(base), "", "the base's configuration names no hook");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    assert_eq!(
        marker.exists(),
        git_version() == (2, 54),
        "on Git 2.54 alone the hook runs while the engine adds the worktree that names it"
    );
    assert_eq!(
        named(&fixture.manager.slot_path(&slot)),
        "post-index-change",
        "the slot's configuration names the hook"
    );

    if marker.exists() {
        super::fixture::remove_file(&marker);
    }
    let beside = fixture.root.join("plain-worktree");
    git(
        base,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &beside.to_string_lossy(),
        ],
    );
    assert_eq!(
        marker.exists(),
        git_version() >= (2, 54),
        "plain Git's add runs the hook from 2.54 on"
    );
}

/// No hook of the user's runs in the Git that `git worktree add` starts, also
/// when `core.unsetEnvVars` names `GIT_CONFIG_PARAMETERS`. Git for Windows then
/// takes that variable, and every `-c` switch with it, out of its environment
/// before it starts `git reset --hard` in the new worktree. The setting stands
/// in the repository's configuration, which outranks the user's. A hook file
/// for post-index-change leaves a file beside itself.
///
/// The engine's add leaves none. The control is the same command without its one
/// switch: there the hook runs. With the setting gone as well it does not, so it
/// is the setting that lets it run.
#[cfg(windows)]
#[test]
fn a_users_list_of_unset_variables_takes_no_switch_from_an_engine_add() {
    let fixture = Fixture::created("unset-env-vars");
    let manager = &fixture.manager;
    let base = manager.base();
    let hooks = manager.common_git_dir().join("hooks");
    let ran = hooks.join("post-index-change.ran");
    write_file(
        &hooks.join("post-index-change"),
        b"#!/bin/sh\necho ran >> \"$0.ran\"\n",
    );
    git(
        base,
        &["config", "core.unsetEnvVars", "GIT_CONFIG_PARAMETERS"],
    );

    fixture.add_task(&mut NoHooks, "alpha", 1);
    assert!(!ran.exists(), "the hook ran for the engine's add");

    let add_without_the_switch = |beside: &str| {
        let own = ["worktree", "add", "--detach", beside].map(OsString::from);
        let command = manager
            .prepared(base, &own)
            .expect("no name here stops a command");
        let mut args: Vec<&str> = command
            .get_args()
            .map(|arg| arg.to_str().expect("a UTF-8 argument"))
            .collect();
        let at = args
            .windows(2)
            .position(|pair| pair == ["-c", "core.unsetEnvVars=PERL5LIB"])
            .expect("the engine's command carries the switch");
        args.drain(at..at + 2);
        git(base, &args);
    };
    add_without_the_switch("../beside-1");
    assert!(
        ran.exists(),
        "without the switch the setting takes the engine's `-c` switches away"
    );
    super::fixture::remove_file(&ran);
    git(base, &["config", "--unset", "core.unsetEnvVars"]);
    add_without_the_switch("../beside-2");
    assert!(!ran.exists(), "without the setting the hook is off");
}

/// One input [`a_pick_in_a_slot_runs_no_configured_filter_and_no_merge_driver`]
/// picks: a file, and its bytes at the base, on our side and on theirs.
#[cfg(unix)]
struct PickInput {
    file: &'static str,
    base: &'static [u8],
    ours: &'static [u8],
    theirs: &'static [u8],
}

/// Both sides change `lines.txt` in different lines, `same.txt` in the same
/// line, and `binary.bin`, which holds a NUL byte.
#[cfg(unix)]
const PICK_INPUTS: [PickInput; 3] = [
    PickInput {
        file: "lines.txt",
        base: b"1\n2\n3\n4\n5\n6\n7\n",
        ours: b"one\n2\n3\n4\n5\n6\n7\n",
        theirs: b"1\n2\n3\n4\n5\n6\nseven\n",
    },
    PickInput {
        file: "same.txt",
        base: b"base\n",
        ours: b"ours\n",
        theirs: b"theirs\n",
    },
    PickInput {
        file: "binary.bin",
        base: b"\0base\n",
        ours: b"\0ours\n",
        theirs: b"\0theirs\n",
    },
];

/// Each of [`PICK_INPUTS`] as `(file, ours, theirs)`: two commits on one base
/// that holds every input's file, each changing that file alone, made in the
/// managed base with plain Git before anything names a program.
#[cfg(unix)]
fn pick_inputs(fixture: &Fixture) -> Vec<(&'static str, String, String)> {
    let base = &fixture.base;
    let commit = |parent: &str, files: &[(&str, &[u8])]| -> String {
        git(base, &["checkout", "-q", "--detach", parent]);
        for &(file, bytes) in files {
            write_file(&base.join(file), bytes);
            git(base, &["add", "--", file]);
        }
        git(base, &["commit", "-q", "-m", "a pick input"]);
        git(base, &["rev-parse", "HEAD"])
    };
    let at_base: Vec<(&str, &[u8])> = PICK_INPUTS
        .iter()
        .map(|input| (input.file, input.base))
        .collect();
    let on = commit(&fixture.seed, &at_base);
    let inputs = PICK_INPUTS
        .iter()
        .map(|input| {
            (
                input.file,
                commit(&on, &[(input.file, input.ours)]),
                commit(&on, &[(input.file, input.theirs)]),
            )
        })
        .collect();
    git(base, &["checkout", "-q", "main"]);
    inputs
}

/// Neither pick starts a program the configuration names: not the clean, the
/// smudge or the required setting of a filter every path is given, and not a
/// merge driver, named once by an attribute and once by `merge.default`.
/// `proposal_cherry_pick` picks in a staging slot and `repair_materialize` in
/// a task's slot, each over every input of [`PICK_INPUTS`]: the different
/// lines merge, and the same line and the NUL byte are a conflict, an error
/// for the proposal and `Materialized::Conflict` for the repair, whose text
/// shows Git's three-way markers. Each planted program appends a line to a
/// marker outside the slots, and none stands after any pick. Every commit and
/// every slot is made first: `git worktree add` runs at the managed base,
/// where no filter and no merge driver is switched off.
#[cfg(unix)]
#[test]
fn a_pick_in_a_slot_runs_no_configured_filter_and_no_merge_driver() {
    struct Pick {
        round: usize,
        file: &'static str,
        theirs: String,
        staging: Slot,
        staged: PathBuf,
        repair: Slot,
        repaired: PathBuf,
    }

    const MERGED: &[u8] = b"one\n2\n3\n4\n5\n6\nseven\n";
    /// The lines of `same.txt`'s conflict: Git's three-way markers, labelled
    /// as the switched-off driver labels them, around the two sides.
    const CONFLICT: [&str; 5] = [
        "<<<<<<< ours",
        "ours",
        "=======",
        "theirs",
        ">>>>>>> theirs",
    ];
    let fixture = Fixture::created("picks-run-no-program");
    let marker = fixture.root.join("planted-ran");
    let inputs = pick_inputs(&fixture);
    let namings = ["an attribute", "`merge.default`"];
    let mut picks = Vec::new();
    for round in 0..namings.len() {
        for (index, (file, ours, theirs)) in inputs.iter().enumerate() {
            let staging = Slot::Staging {
                sequence: u64::try_from(picks.len() + 1).expect("a small sequence"),
            };
            fixture
                .manager
                .write_intent(&mut NoHooks, &staging)
                .expect("the staging intent");
            let staged = fixture
                .manager
                .add_worktree(&mut NoHooks, &staging, ours)
                .expect("the staging worktree");
            let (repair, repaired, _) =
                task_slot_at(&fixture, &format!("pick{round}{index}"), ours);
            picks.push(Pick {
                round,
                file,
                theirs: theirs.clone(),
                staging,
                staged,
                repair,
                repaired,
            });
        }
    }

    let planted =
        |what: &str, then: &str| format!("printf '{what}\\n' >> '{}'; {then}", marker.display());
    for (key, value) in [
        ("filter.planted.clean", planted("clean", "cat")),
        ("filter.planted.smudge", planted("smudge", "cat")),
        ("filter.planted.required", "true".to_owned()),
        ("merge.planted.driver", planted("driver", "exit 1")),
    ] {
        git(&fixture.base, &["config", key, &value]);
    }
    let attributes = fixture
        .manager
        .common_git_dir()
        .join("info")
        .join("attributes");
    for (round, naming) in namings.iter().enumerate() {
        if round == 0 {
            write_file(&attributes, b"* filter=planted merge=planted\n");
        } else {
            write_file(&attributes, b"* filter=planted\n");
            git(&fixture.base, &["config", "merge.default", "planted"]);
        }
        for pick in picks.iter().filter(|pick| pick.round == round) {
            let what = format!("{}, the driver named by {naming}", pick.file);
            let proposal =
                fixture
                    .manager
                    .proposal_cherry_pick(&mut NoHooks, &pick.staging, &pick.theirs);
            let materialized =
                fixture
                    .manager
                    .repair_materialize(&mut NoHooks, &pick.repair, &pick.theirs);
            if pick.file == "lines.txt" {
                assert!(
                    proposal.is_ok(),
                    "{what}: the proposal merges: {proposal:?}"
                );
                assert!(
                    matches!(materialized, Ok(Materialized::Clean)),
                    "{what}: the repair merges: {materialized:?}"
                );
                for checkout in [&pick.staged, &pick.repaired] {
                    assert_eq!(
                        fs::read(checkout.join(pick.file)).expect("the merged file"),
                        MERGED,
                        "{what}: the different lines merge in {}",
                        checkout.display()
                    );
                }
            } else {
                assert!(
                    matches!(proposal, Err(UpstrokeError::Git { .. })),
                    "{what}: the proposal's conflict is an error: {proposal:?}"
                );
                assert!(
                    matches!(materialized, Ok(Materialized::Conflict)),
                    "{what}: the repair's conflict is materialized: {materialized:?}"
                );
                if pick.file == "same.txt" {
                    for checkout in [&pick.staged, &pick.repaired] {
                        let text = fs::read_to_string(checkout.join(pick.file))
                            .expect("the conflicted file");
                        let lines: Vec<&str> = text.lines().collect();
                        assert!(
                            CONFLICT.iter().all(|line| lines.contains(line)),
                            "{what}: the conflict in {} shows the three-way markers: {text}",
                            checkout.display()
                        );
                    }
                }
            }
            assert!(
                !marker.exists(),
                "{what}: a planted program ran: {}",
                fs::read_to_string(&marker).unwrap_or_default()
            );
        }
    }
}

/// No read that asks whether a slot's index differs from `HEAD` starts a diff
/// program the configuration names: not a text conversion, not a driver's
/// external diff and not `diff.external`, each planted alone as a program that
/// appends a line to a marker outside the slots and then says that nothing
/// changed. In a task's slot `repair_materialize` still sees its clean pick,
/// `index_differs_from_head` says there is a change, and `proposal_state`
/// reports one where a `CHERRY_PICK_HEAD` stands; in a staging slot the
/// proposal's pick succeeds; and no marker stands. From Git 2.50 on the
/// control shows the hazard: the plain read starts the program and answers
/// that nothing changed. Every commit and every slot is made before the first
/// setting.
#[cfg(unix)]
#[test]
fn the_index_reads_of_a_slot_start_no_configured_diff_program() {
    let fixture = Fixture::created("index-reads-no-program");
    let marker = fixture.root.join("planted-ran");
    let planted = format!("printf 'ran\\n' >> '{}'; :", marker.display());
    let ways: [&[(&str, &str)]; 3] = [
        &[("diff.planted.textconv", &planted)],
        &[
            ("diff.planted.command", &planted),
            ("diff.planted.trustExitCode", "true"),
        ],
        &[("diff.external", &planted), ("diff.trustExitCode", "true")],
    ];
    let theirs = commit_changing_a(&fixture, &fixture.head, "theirs\n", "theirs");
    let slots: Vec<_> = (1..)
        .zip(ways)
        .map(|(sequence, way)| {
            let repair = task_slot_at(&fixture, &format!("way{sequence}"), &fixture.head);
            let staging = Slot::Staging { sequence };
            fixture
                .manager
                .write_intent(&mut NoHooks, &staging)
                .expect("the staging intent");
            fixture
                .manager
                .add_worktree(&mut NoHooks, &staging, &fixture.head)
                .expect("the staging worktree");
            (way, repair, staging)
        })
        .collect();
    let info = fixture.manager.common_git_dir().join("info");
    write_file(&info.join("attributes"), b"* diff=planted\n");

    for (way, (repair, checkout, entry), staging) in slots {
        let (named, _) = way[0];
        for (key, value) in way {
            git(&fixture.base, &["config", key, value]);
        }
        let materialized = fixture
            .manager
            .repair_materialize(&mut NoHooks, &repair, &theirs);
        assert!(
            matches!(materialized, Ok(Materialized::Clean)),
            "{named}: the repair's pick is a change: {materialized:?}"
        );
        assert!(
            index_differs_from_head(fixture.manager.base(), &checkout).expect("the index read"),
            "{named}: the index differs from HEAD"
        );
        write_file(
            &entry.join("CHERRY_PICK_HEAD"),
            format!("{theirs}\n").as_bytes(),
        );
        let state = fixture
            .manager
            .proposal_state(&repair, &fixture.head)
            .expect("the classifier reads the slot");
        assert!(
            matches!(
                &state,
                ProposalState::Unclassified { detail }
                    if detail.ends_with("the index differs from HEAD")
            ),
            "{named}: the picked change is no empty pick: {state:?}"
        );
        let proposal = fixture
            .manager
            .proposal_cherry_pick(&mut NoHooks, &staging, &theirs);
        assert!(
            proposal.is_ok(),
            "{named}: the proposal's pick: {proposal:?}"
        );
        assert!(
            !marker.exists(),
            "{named}: no read of the engine starts the program"
        );

        if git_version() >= (2, 50) {
            let plain = git_out(&checkout, &["diff", "--cached", "--quiet"]);
            assert!(
                plain.status.success() && marker.exists(),
                "{named}: the plain read starts the program and takes its word: {plain:?}"
            );
            super::fixture::remove_file(&marker);
        }
        for (key, _) in way {
            git(&fixture.base, &["config", "--unset", key]);
        }
    }
}

/// The engine's two picks name their strategy and the proposal signs nothing,
/// so no setting decides either: with `commit.gpgSign` on and `gpg.program` a
/// planted executable, the proposal's pick succeeds, its commit carries no
/// signature and the program never ran; and with `pull.twohead` set to
/// `ours`, which a pick without a strategy takes, the proposal's tree holds the
/// candidate's change and the repair's materialization is
/// `Materialized::Clean`. Every slot is made before the settings.
#[cfg(unix)]
#[test]
fn the_engines_picks_take_their_strategy_and_signing_from_no_setting() {
    let fixture = Fixture::created("picks-take-no-setting");
    let marker = fixture.root.join("planted-ran");
    let signer = fixture.root.join("planted-gpg");
    let staging_at_head = |sequence: u64| -> (Slot, PathBuf) {
        let staging = Slot::Staging { sequence };
        fixture
            .manager
            .write_intent(&mut NoHooks, &staging)
            .expect("the staging intent");
        let checkout = fixture
            .manager
            .add_worktree(&mut NoHooks, &staging, &fixture.head)
            .expect("the staging worktree at the head");
        (staging, checkout)
    };
    let (signing, _) = staging_at_head(1);
    let (twohead, twohead_checkout) = staging_at_head(2);
    let (repair, repaired, _) = task_slot_at(&fixture, "alpha", &fixture.head);
    executable(
        &signer,
        &format!(
            "#!/bin/sh\nprintf 'gpg\\n' >> '{}'\nexit 1\n",
            marker.display()
        ),
    );

    git(&fixture.base, &["config", "commit.gpgSign", "true"]);
    git(
        &fixture.base,
        &["config", "gpg.program", &signer.to_string_lossy()],
    );
    let proposal = fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &signing, &fixture.side)
        .expect("the pick signs nothing, so the signing program fails nothing");
    let raw = git(&fixture.base, &["cat-file", "commit", &proposal]);
    assert!(
        !raw.contains("gpgsig"),
        "the proposal carries no signature: {raw}"
    );
    assert!(
        !marker.exists(),
        "the signing program ran: {}",
        fs::read_to_string(&marker).unwrap_or_default()
    );
    git(&fixture.base, &["config", "--unset", "commit.gpgSign"]);

    git(&fixture.base, &["config", "pull.twohead", "ours"]);
    let proposal = fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &twohead, &fixture.side)
        .expect("the pick under `pull.twohead`");
    assert_eq!(
        git(
            &fixture.base,
            &["cat-file", "-p", &format!("{proposal}:c.txt")]
        ),
        "side",
        "the proposal's tree holds the candidate's change"
    );
    assert_eq!(
        fs::read_to_string(twohead_checkout.join("c.txt"))
            .ok()
            .as_deref(),
        Some("side\n"),
        "and so does its checkout"
    );
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &repair, &fixture.side)
            .expect("the materialization under `pull.twohead`"),
        Materialized::Clean,
        "the repair's materialization stages the candidate's change"
    );
    assert_eq!(
        fs::read_to_string(repaired.join("c.txt")).ok().as_deref(),
        Some("side\n"),
        "and its checkout holds it"
    );
}

/// The bytes [`filter_brought_back`] commits `docs/a` with.
#[cfg(unix)]
const COMMITTED: &[u8] = b"committed\n";

/// The bytes a slot of [`filter_brought_back`] writes into `docs/a`: other
/// bytes of the same length, because Git sees a change of size without
/// reading the file, and so without starting a filter over it.
#[cfg(unix)]
const REWRITTEN: &[u8] = b"rewritten\n";

#[cfg(unix)]
const _: () = assert!(COMMITTED.len() == REWRITTEN.len());

/// What [`filter_brought_back`] made.
#[cfg(unix)]
struct BroughtBack {
    fixture: Fixture,
    /// Where a planted filter appends a line each time it runs: in the
    /// fixture's root, outside every slot.
    marker: PathBuf,
    /// The slot made for each key, with its checkout, in the keys' order.
    slots: Vec<(Slot, PathBuf)>,
}

/// The set-up the tests below share, made before anything names a filter.
///
/// A commit on the fixture's head whose `docs/.gitattributes` says `* -filter`
/// beside `docs/a` ([`COMMITTED`]), made in the managed base with plain Git,
/// and a task slot at that commit for each of `keys`. In each slot the slot's
/// own files bring the filter `name` back over `docs/a`: the committed
/// attributes file is deleted from the disk, a root `.gitattributes` says
/// `docs/* filter=<name>`, and `docs/a` holds [`REWRITTEN`]. Measured on Git
/// 2.43.0 and 2.54.0, the staging there runs the filter `name` over the file.
/// Each test configures the filter itself, afterwards.
#[cfg(unix)]
fn filter_brought_back(tag: &str, name: &str, keys: &[&str]) -> BroughtBack {
    let fixture = Fixture::created(tag);
    let base = &fixture.base;
    git(base, &["checkout", "-q", "--detach", &fixture.head]);
    write_file(&base.join("docs").join(".gitattributes"), b"* -filter\n");
    write_file(&base.join("docs").join("a"), COMMITTED);
    git(base, &["add", "--", "docs"]);
    git(
        base,
        &["commit", "-q", "-m", "every filter switched off in docs"],
    );
    let commit = git(base, &["rev-parse", "HEAD"]);
    git(base, &["checkout", "-q", "main"]);
    let slots = keys
        .iter()
        .map(|key| {
            let (slot, checkout, _) = task_slot_at(&fixture, key, &commit);
            let attributes = checkout.join("docs").join(".gitattributes");
            assert!(attributes.exists(), "the slot checks the attributes out");
            super::fixture::remove_file(&attributes);
            write_file(
                &checkout.join(".gitattributes"),
                format!("docs/* filter={name}\n").as_bytes(),
            );
            write_file(&checkout.join("docs").join("a"), REWRITTEN);
            (slot, checkout)
        })
        .collect();
    let marker = fixture.root.join("planted-ran");
    BroughtBack {
        fixture,
        marker,
        slots,
    }
}

#[cfg(unix)]
impl BroughtBack {
    /// A planted filter's command: it appends `what` to the marker and copies
    /// its input.
    fn planted(&self, what: &str) -> String {
        format!("printf '{what}\\n' >> '{}'; cat", self.marker.display())
    }

    /// No planted filter has run by the end of `what`.
    fn assert_no_filter_ran(&self, what: &str) {
        assert!(
            !self.marker.exists(),
            "{what}: a planted filter ran: {}",
            fs::read_to_string(&self.marker).unwrap_or_default()
        );
    }

    /// `candidate_stage` with no resolution in the first slot succeeds, no
    /// planted filter runs, and the index holds `docs/a`'s bytes as they stand
    /// on the disk.
    fn assert_stages_unfiltered(&self, what: &str) {
        let (slot, checkout) = &self.slots[0];
        self.fixture
            .manager
            .candidate_stage(&mut NoHooks, slot, &[])
            .unwrap_or_else(|error| panic!("{what}: the staging failed: {error:?}"));
        self.assert_no_filter_ran(what);
        let staged = git_out(checkout, &["cat-file", "blob", ":docs/a"]);
        assert!(
            staged.status.success(),
            "{what}: the index holds no `docs/a`: {}",
            String::from_utf8_lossy(&staged.stderr)
        );
        assert_eq!(
            staged.stdout,
            fs::read(checkout.join("docs").join("a")).expect("the file on the disk"),
            "{what}: the index holds the file's bytes as they stand on the disk"
        );
    }
}

/// Set the modification time of the file at `path` to `seconds` after the
/// epoch, as the parent module's `age_tracked_file` sets one. This file may
/// not name `OpenOptions`, and on Unix a handle opened for reading is enough:
/// the file's owner may set its times.
#[cfg(unix)]
fn date_file(path: &Path, seconds: u64) {
    fs::File::open(path)
        .and_then(|file| {
            file.set_times(
                fs::FileTimes::new()
                    .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)),
            )
        })
        .unwrap_or_else(|error| panic!("dating {}: {error}", path.display()));
}

/// **The staging runs no filter a slot's own files bring back**
/// ([`filter_brought_back`]): `candidate_stage` with no resolution, under a
/// clean command, under a clean command with `required` set too, and under a
/// `process` command, each configured in the repository once its slot is
/// made. Each staging succeeds, no planted filter runs, and the index holds
/// `docs/a`'s bytes as they stand on the disk.
#[cfg(unix)]
#[test]
fn staging_runs_no_filter_an_attribute_brings_back() {
    for (round, (what, settings)) in [
        ("a clean command", &["clean"][..]),
        (
            "a clean command with `required` set",
            &["clean", "required"][..],
        ),
        ("a process command", &["process"][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let set_up =
            filter_brought_back(&format!("stage-brings-back-{round}"), "planted", &["alpha"]);
        for setting in settings {
            let value = if *setting == "required" {
                "true".to_owned()
            } else {
                set_up.planted(setting)
            };
            git(
                &set_up.fixture.base,
                &["config", &format!("filter.planted.{setting}"), &value],
            );
        }
        set_up.assert_stages_unfiltered(what);
    }
}

/// **Writing the tree runs no filter over a file dated in the future.** With
/// `docs/a`'s modification time in the future before the staging, `write-tree`
/// runs the filter once more after the staging has (measured on Git 2.43.0
/// and 2.54.0). In [`filter_brought_back`]'s slot, the file dated in 2035 and
/// a clean command configured, `candidate_stage` and then
/// `candidate_write_tree` succeed, no planted filter runs, and the written
/// tree holds the file's bytes.
#[cfg(unix)]
#[test]
fn writing_the_tree_runs_no_filter_over_a_file_dated_in_the_future() {
    /// 2035-01-01T00:00:00Z.
    const IN_2035: u64 = 2_051_222_400;
    let set_up = filter_brought_back("write-tree-brings-back", "planted", &["alpha"]);
    let (slot, checkout) = &set_up.slots[0];
    let file = checkout.join("docs").join("a");
    date_file(&file, IN_2035);
    git(
        &set_up.fixture.base,
        &["config", "filter.planted.clean", &set_up.planted("clean")],
    );

    set_up.assert_stages_unfiltered("the staging of a file dated in 2035");
    let tree = set_up
        .fixture
        .manager
        .candidate_write_tree(&mut NoHooks, slot)
        .expect("the tree is written");
    set_up.assert_no_filter_ran("the tree's writing");
    let written = git_out(
        &set_up.fixture.base,
        &["cat-file", "blob", &format!("{tree}:docs/a")],
    );
    assert!(
        written.status.success(),
        "the written tree holds no `docs/a`: {}",
        String::from_utf8_lossy(&written.stderr)
    );
    assert_eq!(
        written.stdout,
        fs::read(&file).expect("the file on the disk"),
        "the written tree holds the bytes of {}",
        file.display()
    );
}

/// **A filter named only in the slot's own configuration is switched off.**
/// With `extensions.worktreeConfig` on, the clean command is set with `git
/// config --worktree` in [`filter_brought_back`]'s slot alone, which Git
/// reads in the slot and not in the managed base. The staging succeeds and no
/// planted filter runs.
#[cfg(unix)]
#[test]
fn a_filter_named_only_in_the_slots_own_configuration_is_switched_off() {
    let set_up = filter_brought_back("worktree-config-brings-back", "planted", &["alpha"]);
    let (_, checkout) = &set_up.slots[0];
    let command = set_up.planted("clean");
    git(
        &set_up.fixture.base,
        &["config", "extensions.worktreeConfig", "true"],
    );
    git(
        checkout,
        &["config", "--worktree", "filter.planted.clean", &command],
    );
    assert_eq!(
        git(checkout, &["config", "--get", "filter.planted.clean"]),
        command,
        "the slot's configuration names the filter"
    );
    assert_eq!(
        git_out(
            &set_up.fixture.base,
            &["config", "--get", "filter.planted.clean"]
        )
        .status
        .code(),
        Some(1),
        "and the managed base's does not"
    );

    set_up.assert_stages_unfiltered("the staging under the slot's own configuration");
}

/// **A name with an equals sign stops the command before Git runs it.** A
/// filter named `a=b`, which `-c` cannot switch off, with a clean command, in
/// [`filter_brought_back`]'s slot: `candidate_stage` is refused with a
/// message naming the key, no planted filter runs, and the slot's index holds
/// the bytes it held before.
#[cfg(unix)]
#[test]
fn a_name_with_an_equals_sign_stops_the_command_before_git_runs() {
    let set_up = filter_brought_back("equals-sign-brings-back", "a=b", &["alpha"]);
    let (slot, checkout) = &set_up.slots[0];
    git(
        &set_up.fixture.base,
        &["config", "filter.a=b.clean", &set_up.planted("clean")],
    );
    let index = PathBuf::from(git(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    ));
    let before = fs::read(&index).expect("the slot's index");

    match set_up
        .fixture
        .manager
        .candidate_stage(&mut NoHooks, slot, &[])
    {
        Err(UpstrokeError::Refused { message }) => assert!(
            message.contains("`filter.a=b.clean`"),
            "the refusal names the key: {message}"
        ),
        other => panic!("a filter named with an equals sign refuses the staging: {other:?}"),
    }
    set_up.assert_no_filter_ran("the refused staging");
    assert_eq!(
        fs::read(&index).expect("the slot's index"),
        before,
        "the index {} is as it was",
        index.display()
    );
}

/// **A read in a slot runs no configured filter.** In two slots of
/// [`filter_brought_back`], plain Git stages the slots' files while nothing
/// names a filter, and `docs/a` is then dated in 2001: its content is what the
/// index records and its time is not. With a clean command configured, plain
/// Git's `status` in the second slot runs the filter over the file, which is
/// the premise; `read_only_git` in the first (`ReadAt::WorkTree`), with
/// `status --porcelain`, succeeds, runs no planted filter, and lists the file
/// as `M  docs/a`: changed in the index against the commit, and unchanged in
/// the work tree.
#[cfg(unix)]
#[test]
fn a_read_in_a_slot_runs_no_configured_filter() {
    /// 2001-09-09T01:46:40Z.
    const IN_2001: u64 = 1_000_000_000;
    let set_up = filter_brought_back("read-brings-back", "planted", &["alpha", "bravo"]);
    for (_, checkout) in &set_up.slots {
        git(checkout, &["add", "-A"]);
        date_file(&checkout.join("docs").join("a"), IN_2001);
    }
    git(
        &set_up.fixture.base,
        &["config", "filter.planted.clean", &set_up.planted("clean")],
    );
    let (_, read) = &set_up.slots[0];
    let (_, premise) = &set_up.slots[1];

    git(premise, &["status", "--porcelain"]);
    assert!(
        set_up.marker.exists(),
        "plain Git's `status` runs the filter over the file, or the read below measures nothing"
    );
    super::fixture::remove_file(&set_up.marker);

    let output = read_only_git(
        ReadAt::WorkTree {
            checkout: &set_up.fixture.base,
        },
        read,
        &["status", "--porcelain"],
    )
    .expect("the read starts");
    assert!(
        output.status.success(),
        "the read succeeds: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    set_up.assert_no_filter_ran("the read");
    let listed = String::from_utf8_lossy(&output.stdout);
    assert!(
        listed.lines().any(|line| line == "M  docs/a"),
        "the file's staged change is listed, and its content is what the index records, so \
         the read lists no change in the work tree: {listed}"
    );
}

/// The variable naming the file an `inherited_git_config_staging_helper`
/// child writes at its end.
#[cfg(unix)]
const INHERITED_GIT_CONFIG_DONE: &str = "UPSTROKE_INHERITED_GIT_CONFIG_HELPER_DONE";

/// **The names are read whatever `GIT_CONFIG` is inherited.** An inherited
/// `GIT_CONFIG` makes `git config`, alone among Git's commands, read and write
/// only the file it names, so a read of the names that kept it would list
/// that file's keys and not the repository's. `inherited_git_config_staging_helper`
/// runs with the variable naming an empty file, given by its absolute path,
/// and does what [`staging_runs_no_filter_an_attribute_brings_back`] does
/// with a clean command, and then what
/// [`a_read_in_a_slot_runs_no_configured_filter`] does. A test name that
/// matches nothing succeeds too, so the helper is named by its full path and
/// writes a file at its end, and this test asserts that the file stands. The
/// child is given a commit identity as well: the fixture's `git config
/// user.*` writes go into the named file, and the child's global
/// configuration is pinned empty.
#[cfg(unix)]
#[test]
fn the_names_are_read_whatever_git_config_variable_is_inherited() {
    let tree = scratch("inherited-git-config");
    let inherited = tree.path().join("inherited.gitconfig");
    write_file(&inherited, b"");
    assert!(
        inherited.is_absolute(),
        "the inherited file is named by an absolute path: {}",
        inherited.display()
    );
    let done = tree.path().join("helper-done");
    let status = super::fixture::run_challenged_replacement_witness_child(
        "workspace_manager::tests::snapshots_and_diffs::inherited_git_config_staging_helper",
        &[
            ("GIT_CONFIG", inherited.into_os_string()),
            (INHERITED_GIT_CONFIG_DONE, done.clone().into_os_string()),
            ("GIT_AUTHOR_NAME", OsString::from("upstroke tests")),
            ("GIT_AUTHOR_EMAIL", OsString::from("tests@upstroke.local")),
            ("GIT_COMMITTER_NAME", OsString::from("upstroke tests")),
            (
                "GIT_COMMITTER_EMAIL",
                OsString::from("tests@upstroke.local"),
            ),
        ],
    );
    assert!(status.success(), "the helper ended {status:?}");
    assert!(
        done.exists(),
        "the helper never reached its end, so it measured nothing"
    );
}

/// `value` as a Git configuration file spells it, for any value without a
/// newline: in double quotes, each backslash and double quote escaped.
#[cfg(unix)]
fn config_quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The child of [`the_names_are_read_whatever_git_config_variable_is_inherited`],
/// under the inherited `GIT_CONFIG`. In the second and the third slot, plain
/// Git first stages the slot's files while nothing names a filter, and
/// `docs/a` is then dated in 2001. `git config` would write the filter's
/// setting into the file that variable names, so the setting is appended to
/// the repository's own configuration file as text: `git config --file` reads
/// it back from there, and a plain `git config` lists no such name. Then the
/// staging of [`staging_runs_no_filter_an_attribute_brings_back`] in the
/// first slot, and the read of [`a_read_in_a_slot_runs_no_configured_filter`]
/// with its premise: plain Git's `status` in the third slot, and
/// `read_only_git` in the second. The file [`INHERITED_GIT_CONFIG_DONE`]
/// names is written last, after both.
///
/// `#[ignore]`-guarded for the reason `REPLACEMENT_WITNESS` is.
#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn inherited_git_config_staging_helper() {
    if std::env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    let done = PathBuf::from(
        std::env::var_os(INHERITED_GIT_CONFIG_DONE).expect("the file this child writes last"),
    );
    assert!(
        std::env::var_os("GIT_CONFIG").is_some(),
        "this child inherits a `GIT_CONFIG`"
    );
    /// 2001-09-09T01:46:40Z.
    const IN_2001: u64 = 1_000_000_000;
    let set_up = filter_brought_back(
        "inherited-git-config-staging",
        "planted",
        &["alpha", "bravo", "charlie"],
    );
    for (_, slot_checkout) in set_up.slots.iter().skip(1) {
        git(slot_checkout, &["add", "-A"]);
        date_file(&slot_checkout.join("docs").join("a"), IN_2001);
    }
    let (_, checkout) = &set_up.slots[0];
    let command = set_up.planted("clean");
    let config = set_up.fixture.manager.common_git_dir().join("config");
    let mut text = fs::read(&config).expect("the repository's own configuration");
    text.extend_from_slice(
        format!(
            "[filter \"planted\"]\n\tclean = {}\n",
            config_quoted(&command)
        )
        .as_bytes(),
    );
    write_file(&config, &text);
    assert_eq!(
        git(
            checkout,
            &[
                "config",
                "--file",
                &config.to_string_lossy(),
                "--get",
                "filter.planted.clean"
            ]
        ),
        command,
        "the repository's own configuration names the filter"
    );
    assert_eq!(
        git_out(checkout, &["config", "--get", "filter.planted.clean"])
            .status
            .code(),
        Some(1),
        "and a `git config` that obeys the inherited variable lists no such name"
    );

    set_up.assert_stages_unfiltered("the staging under an inherited `GIT_CONFIG`");

    let (_, read) = &set_up.slots[1];
    let (_, premise) = &set_up.slots[2];
    git(premise, &["status", "--porcelain"]);
    assert!(
        set_up.marker.exists(),
        "plain Git's `status` runs the filter over the file under the inherited `GIT_CONFIG` \
         too, or the read below measures nothing"
    );
    super::fixture::remove_file(&set_up.marker);

    let output = read_only_git(
        ReadAt::WorkTree {
            checkout: &set_up.fixture.base,
        },
        read,
        &["status", "--porcelain"],
    )
    .expect("the read starts");
    assert!(
        output.status.success(),
        "`read_only_git` under an inherited `GIT_CONFIG` succeeds: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    set_up.assert_no_filter_ran("`read_only_git` under an inherited `GIT_CONFIG`");
    write_file(&done, b"done\n");
}
