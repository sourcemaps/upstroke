#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_reclaim_removes_a_registered_but_unpopulated_worktree() {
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

pub(super) fn run_a_torn_registration_behind_another_intent_does_not_wedge_the_reclaim() {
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

pub(super) fn run_a_torn_reclaim_stopped_at_any_phase_converges_on_the_next() {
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

pub(super) fn run_an_intents_removal_repairs_a_torn_registration_another_intent_names() {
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

pub(super) fn run_an_intents_removal_leaves_its_own_slots_torn_registration_to_its_removal() {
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

pub(super) fn run_verifying_a_slot_whose_own_registration_is_torn_repairs_it_and_reports_it_unregistered()
 {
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
