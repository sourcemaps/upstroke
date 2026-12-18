#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(in super::super) fn run_a_checkouts_deletion_is_made_durable_before_its_intent_is_removed() {
    use crate::topology::effects::{LockSite, SnapshotSite};
    for (outcome, alpha) in [
        (RunOutcome::Complete, AlphaEnd::Published),
        (RunOutcome::Halted, AlphaEnd::Queued),
    ] {
        let planted = plant_finished_run_with(
            &format!("scrub-durable-{}", outcome_short(&outcome)),
            outcome.clone(),
            alpha,
            FinishedResidue {
                snapshot: true,
                staging: true,
                prepared_pin: true,
            },
        );
        let fixture = &planted.fixture;
        let plain = |path: &Path| -> PathBuf {
            let shown = path.to_string_lossy();
            PathBuf::from(shown.strip_prefix(r"\\?\").unwrap_or(&shown))
        };
        let canonical = |path: &Path| {
            plain(&std::fs::canonicalize(path).expect("the checkout exists before the resume"))
        };
        let parent_of =
            |checkout: &Path| canonical(checkout.parent().expect("a slot has a parent directory"));
        let slots = [
            (
                "beta's task worktree",
                EffectSiteId::Worktree(WorktreeSite::Remove),
                EffectSiteId::Worktree(WorktreeSite::RemoveIntent),
                parent_of(&planted.beta_worktree),
                canonical(&planted.beta_worktree),
            ),
            (
                "the snapshot",
                EffectSiteId::Snapshot(SnapshotSite::Remove),
                EffectSiteId::Snapshot(SnapshotSite::RemoveIntent),
                parent_of(planted.snapshot.as_deref().expect("planted")),
                canonical(planted.snapshot.as_deref().expect("planted")),
            ),
            (
                "the staging worktree",
                EffectSiteId::Worktree(WorktreeSite::RemoveStaging),
                EffectSiteId::Worktree(WorktreeSite::RemoveStagingIntent),
                parent_of(planted.staging.as_deref().expect("planted")),
                canonical(planted.staging.as_deref().expect("planted")),
            ),
        ];
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let harness = harness();
        let mut hooks = BarrierHooks::armed(
            &harness,
            (EffectSiteId::Lock(LockSite::Release), HookPhase::After),
            Injection::Proceed,
        );
        let (result, _) = resume_with(fixture, &mut hooks, &given);
        let text = message(&result.expect_err("the resume finalizes then refuses"));
        assert!(text.contains("already finished as"), "{outcome:?}: {text}");
        let timeline = hooks.timeline();
        let records = hooks.ledger_records();
        let position = |site: EffectSiteId, phase: HookPhase| {
            timeline
                .iter()
                .position(|seen| seen.site == site && seen.phase == phase)
                .unwrap_or_else(|| {
                    panic!("{outcome:?}: `{site}`/{phase} was not reached: {timeline:?}")
                })
        };
        for (label, remove, remove_intent, parent, checkout) in &slots {
            let before = position(*remove, HookPhase::Before);
            let after = position(*remove, HookPhase::After);
            let intent = position(*remove_intent, HookPhase::Before);
            assert!(
                before < after && after < intent,
                "{outcome:?}/{label}: the removal's two phases precede the intent's removal: \
                 {timeline:?}"
            );
            let synced_at = |index: usize| {
                timeline[index]
                    .synced_dirs
                    .iter()
                    .any(|dir| plain(dir) == *parent)
            };
            assert!(
                !synced_at(before),
                "{outcome:?}/{label}: the checkout's directory was not yet synced when its \
                 removal began: {:?}",
                timeline[before].synced_dirs
            );
            assert!(
                synced_at(after),
                "{outcome:?}/{label}: the checkout's directory ({}) was synced inside the \
                 removal's site, before its after phase — the deletion durable before the funnel \
                 returned: {:?}",
                parent.display(),
                timeline[after].synced_dirs
            );
            assert!(
                synced_at(intent),
                "{outcome:?}/{label}: and therefore before the intent that names the checkout \
                 was removed"
            );
            let barrier = records
                .iter()
                .find(|record| {
                    record.step == crate::util::DurableStep::SyncedDirectory
                        && plain(&record.path) == *parent
                        && record
                            .entry
                            .as_ref()
                            .is_some_and(|entry| plain(&entry.path) == *checkout)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{outcome:?}/{label}: the checkout's directory was synced with the \
                         checkout itself observed in the statement before the barrier: {records:?}"
                    )
                });
            assert_eq!(
                barrier.entry.as_ref().map(|entry| entry.present),
                Some(false),
                "{outcome:?}/{label}: at the instant of the barrier the checkout was already \
                 gone — the sync followed the deletion, not the other way round"
            );
        }
        assert_finalized(&planted, &outcome, "after the resume");
    }
}

pub(in super::super) fn run_a_failed_checkout_barrier_is_retried_before_its_intent_is_removed() {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("checkout-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let parent = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let fault = crate::util::fail_barriers_at(&parent);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error =
                message(&result.expect_err(
                    "the checkout's directory barrier refuses, and the resume ends there",
                ));
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic, \
                 the checkout's deletion unproven — absence is not proof: {error}"
            );
            assert!(
                !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the checkout is gone, its deletion unproven"
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the barrier holds"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the barrier holds"),
        );
    }
}

pub(in super::super) fn run_an_absent_checkout_retries_its_parent_barrier() {
    let planted = plant_finished_run("absent-checkout-barrier", RunOutcome::Complete);
    let manager = planted.fixture.manager();
    let parent = planted
        .beta_worktree
        .parent()
        .expect("a checkout has a parent directory")
        .to_path_buf();
    let fault = crate::util::fail_barriers_at(&parent);
    let mut hooks = crate::workspace_manager::NoHooks;
    let first = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err("the first removal deletes the checkout and its barrier refuses"),
    );
    assert!(first.contains("injected barrier fault"), "{first}");
    assert!(
        !planted.beta_worktree.exists(),
        "the checkout is gone, its deletion unproven"
    );
    let second = message(
        &manager
            .remove_worktree_proving(
                &mut hooks,
                &planted.beta_slot,
                crate::workspace_manager::WriterProof::NoWriterAlive,
            )
            .expect_err(
                "the retry meets an absent checkout and takes the barrier again: absence is not \
                 proof that the first attempt finished",
            ),
    );
    assert!(second.contains("injected barrier fault"), "{second}");
    assert!(
        manager
            .intents()
            .expect("intents")
            .contains(&planted.beta_slot),
        "the intent stands: nothing has removed it"
    );
    drop(fault);
    manager
        .remove_worktree_proving(
            &mut hooks,
            &planted.beta_slot,
            crate::workspace_manager::WriterProof::NoWriterAlive,
        )
        .expect("with the barrier holding, the absent checkout's removal converges");
}

pub(in super::super) fn run_a_failed_execution_root_barrier_is_retried_before_the_intent_is_removed()
 {
    for outcome in [RunOutcome::Complete, RunOutcome::Halted] {
        let planted = plant_finished_run(
            &format!("root-barrier-retry-{}", outcome_short(&outcome)),
            outcome.clone(),
        );
        let fixture = &planted.fixture;
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);
        let tasks = planted
            .beta_worktree
            .parent()
            .expect("a checkout has a parent directory")
            .to_path_buf();
        let root = fixture.manager().execution_root().to_path_buf();
        {
            let fault = crate::util::fail_barriers_at(&tasks);
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result.expect_err("the first resume removes the checkout and its barrier refuses"),
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}: {error}"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}: the run's cleanup lease is still held"
            );
            drop(fault);
        }
        assert!(
            !planted.beta_worktree.exists(),
            "{outcome:?}: the checkout is gone, its deletion unproven"
        );
        crate::workspace_manager::fixture::remove_dir(&tasks);
        let fault = crate::util::fail_barriers_at(&root);
        for attempt in 1..=2 {
            let (result, _) = resume(fixture, &harness(), &given);
            let error = message(
                &result
                    .expect_err("the execution root's barrier refuses, and the resume ends there"),
            );
            assert!(
                fixture
                    .manager()
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
                "{outcome:?}, attempt {attempt}: the intent that names the checkout stands until \
                 the root's barrier holds — a barrier whose error was discarded would have let the \
                 intent go: {error}"
            );
            assert!(
                error.contains("injected barrier fault"),
                "{outcome:?}, attempt {attempt}: the resume ends at the barrier's own diagnostic: \
                 {error}"
            );
            assert!(
                !tasks.exists() && !planted.beta_worktree.exists(),
                "{outcome:?}, attempt {attempt}: the slot directory and the checkout are absent \
                 throughout"
            );
            assert!(
                wait_for_cleanup_hold_release(&fixture.public()),
                "{outcome:?}, attempt {attempt}: the run's cleanup lease is still held"
            );
        }
        drop(fault);
        let (result, _) = resume(fixture, &harness(), &given);
        let text = message(&result.expect_err("with the barrier holding, finalize then refuse"));
        assert!(
            text.contains("already finished as") && text.contains("finalized"),
            "{outcome:?}: {text}"
        );
        assert_finalized(
            &planted,
            &outcome,
            &format!("{outcome:?}: after the root's barrier holds"),
        );
    }
}
