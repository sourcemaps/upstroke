#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_a_slot_name_at_the_old_maximum_still_lands_its_intent() {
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

pub(super) fn run_an_add_without_a_durable_intent_refuses_and_leaves_nothing_registered() {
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

pub(super) fn run_the_intent_is_durable_before_the_add_and_reclaim_removes_it() {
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

pub(super) fn run_the_intent_and_its_directory_are_synced_before_the_add_begins() {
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
