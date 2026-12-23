#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_every_resume_that_recreates_an_open_generation_leaves_one_intent_its_own() {
    use crate::engine::topology::dispatch::{OpenGeneration, Reuse, task_slot, verify_or_recreate};
    use crate::engine::topology::seams::NoTopologyHooks;
    use crate::topology::events::CommitSha;

    let fixture = Fixture::created("resume-intents");
    let open = OpenGeneration {
        key: TaskKey(0),
        generation: GenerationId(1),
        base: CommitSha(fixture.head.clone()),
        slot: task_slot(TaskKey(0), GenerationId(1)),
        source: None,
    };
    let dispatched = add_tracked(&fixture, &fixture.manager, &open.slot);
    assert_eq!(intent_names(&fixture.manager).len(), 1, "the premise");

    let mut counts = Vec::new();
    let mut resumed = Vec::new();
    for incarnation in ["inc-2", "inc-3", "inc-4"] {
        let resumer = of_incarnation(&fixture, incarnation);
        let reuse = verify_or_recreate(
            &resumer,
            &mut NoTopologyHooks::new(),
            &open,
            &open.quiescence(),
        )
        .expect("the resume recreates the open generation");
        assert_eq!(
            reuse,
            Reuse::Recreated {
                failure: VerifyFailure::NotRegistered
            },
            "{incarnation}: a fresh incarnation has no instance of its own to reuse"
        );
        assert!(
            healthy_instance(&resumer, &open.slot, &fixture.head),
            "{incarnation}: the generation's worktree is its own, at the recorded base"
        );
        let census = instance_census(&resumer);
        counts.push(census.2.len());
        resumed.push((incarnation, resumer, census));
    }
    assert_eq!(
        counts,
        vec![1, 1, 1],
        "every resume reclaims the earlier incarnations' intents before it creates its own"
    );
    for (incarnation, resumer, (entries, registered, intents)) in &resumed {
        let tag = resumer.instance_tag().as_str();
        let own = format!("_{tag}");
        assert!(
            entries
                .iter()
                .chain(registered)
                .all(|name| name.ends_with(&own))
                && intents
                    .iter()
                    .all(|name| name.ends_with(&format!("{own}.intent"))),
            "{incarnation}: after its resume only its own instance and intent remain: \
             {entries:?} / {registered:?} / {intents:?}"
        );
    }
    assert!(
        !dispatched.checkout.exists() && !dispatched.admin.exists() && !dispatched.intent.exists(),
        "nothing of the dispatching incarnation's instance is left"
    );
}

pub(super) fn run_a_torn_registration_an_earlier_incarnation_left_is_repaired_with_its_slot() {
    let fixture = Fixture::created("instance-torn-earlier");
    let earlier = of_incarnation(&fixture, "inc-0");
    let alpha = fixture.task("alpha", 1);
    let beta = fixture.add_task(&mut NoHooks, "beta", 1);
    let torn = add_tracked(&fixture, &earlier, &alpha);
    tear_registration(&fixture.manager, &torn.checkout);
    assert_enumeration_dies_on(&fixture, &torn.admin);

    fixture
        .manager
        .remove_worktree(&mut NoHooks, &beta)
        .expect("beta's removal binds by gitdir and lists nothing");
    fixture
        .manager
        .remove_intent(&mut NoHooks, &beta)
        .expect("beta's intent removal repairs the earlier torn registration first");
    assert!(!torn.admin.exists() && !torn.checkout.exists());
    assert!(
        torn.intent.exists(),
        "the repair removes the checkout and the registration and leaves the intent, for the \
         step that owns the slot"
    );
    fixture
        .manager
        .worktree_records()
        .expect("Git enumerates again");
}

pub(super) fn run_a_torn_earlier_instances_repair_leaves_the_successors_live_instance_of_its_slot()
{
    for torn in [false, true] {
        let shape = if torn { "torn" } else { "whole" };
        let fixture = Fixture::created(&format!("instance-beside-live-{shape}"));
        let earlier = of_incarnation(&fixture, "inc-0");
        let alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let beta = fixture.add_task(&mut NoHooks, "beta", 1);
        let live = fixture.manager.slot_path(&alpha);
        let live_admin = super::fixture::registration_of(&fixture.manager, &live);
        let paid = live.join("paid-edits.txt");
        write_file(&paid, b"the successor's paid edits\n");

        let dead = earlier.slot_path(&alpha);
        late_add(&fixture, &dead);
        let dead_admin = if torn {
            let admin = tear_registration(&fixture.manager, &dead);
            assert_enumeration_dies_on(&fixture, &admin);
            admin
        } else {
            super::fixture::registration_of(&fixture.manager, &dead)
        };
        assert!(
            !earlier.intent_path(&alpha).exists(),
            "{shape}: the late add wrote no intent"
        );

        fixture
            .manager
            .remove_worktree(&mut NoHooks, &beta)
            .expect("beta's removal binds by gitdir and lists nothing");
        fixture
            .manager
            .remove_intent(&mut NoHooks, &beta)
            .expect("beta's intent removal, past the repair when there is a tear");
        assert_eq!(
            fs::read(&paid).ok().as_deref(),
            Some(b"the successor's paid edits\n".as_slice()),
            "{shape}: PAID EDITS LOST: the successor's checkout was removed"
        );
        assert!(
            live_admin.is_dir(),
            "{shape}: REGISTRATION LOST: the successor's instance is no longer registered"
        );
        assert!(
            fixture.manager.intent_path(&alpha).exists(),
            "{shape}: the successor's intent stays"
        );
        assert_eq!(
            fixture
                .manager
                .verify_worktree(
                    &mut NoHooks,
                    &alpha,
                    &Quiescence::AtBase(fixture.head.clone())
                )
                .expect("verify"),
            Ok(()),
            "{shape}: the successor's instance still verifies as its own"
        );
        assert_eq!(
            !dead.exists() && !dead_admin.exists(),
            torn,
            "{shape}: the repair removes the torn instance, and only a repair removes one"
        );
        fixture
            .manager
            .worktree_records()
            .expect("Git enumerates again");
    }
}

pub(super) fn run_p2_instances_of_killed_incarnations_in_other_processes_are_reclaimed_by_the_resume()
 {
    let fixture = Fixture::created("p2-killed-incarnations");
    let root = fixture.root.clone();
    for (incarnation, phase, slot) in [
        ("inc-a", "before", "task"),
        ("inc-b", "after", "task"),
        ("inc-c", "after", "snapshot"),
        ("inc-d", "before", "snapshot"),
    ] {
        let status = run_kill_child_within(
            "workspace_manager::tests::instance_kill_child",
            &[
                (INSTANCE_KILL_ROOT, root.as_os_str()),
                (INSTANCE_KILL_INCARNATION, OsStr::new(incarnation)),
                (INSTANCE_KILL_PHASE, OsStr::new(phase)),
                (INSTANCE_KILL_SLOT, OsStr::new(slot)),
            ],
            std::time::Duration::from_secs(60),
        )
        .unwrap_or_else(|| panic!("the {incarnation} child ended within its bound"));
        assert!(
            died_by_abort(&status),
            "the {incarnation} child died by abort at its {phase} phase: {status:?}"
        );
    }
    let alpha = fixture.task("alpha", 1);
    let snapshot = Slot::Snapshot {
        name: SnapshotName::integration(7),
    };
    for (slot, incarnation) in [(&alpha, "inc-b"), (&snapshot, "inc-c")] {
        assert!(
            of_incarnation(&fixture, incarnation)
                .slot_path(slot)
                .join(".git")
                .exists(),
            "the premise: {incarnation}'s add finished before it died"
        );
    }

    for slot in fixture.manager.intents().expect("intents") {
        reclaim_slot(&fixture.manager, &slot).expect("the resume's walk");
    }
    fixture
        .manager
        .write_intent(&mut NoHooks, &alpha)
        .expect("the open generation's intent");
    fixture
        .manager
        .add_worktree(&mut NoHooks, &alpha, &fixture.head)
        .expect("the open generation, as the resume's own");
    assert_only_own_instances(&fixture.manager, "after the resume's walk");

    scrub_kind(&fixture.manager, &mut NoHooks, tasks_only).expect("the task scrub");
    fixture
        .manager
        .remove_staging_leftovers(&mut NoHooks)
        .expect("the staging leftovers");
    assert!(
        fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect("finalization's last step"),
        "the root is removed"
    );
    let (entries, registered, intents) = instance_census(&fixture.manager);
    assert!(
        entries.is_empty() && registered.is_empty() && intents.is_empty(),
        "{entries:?} / {registered:?} / {intents:?}"
    );
}

#[cfg(unix)]
pub(super) fn run_p3_a_late_add_released_after_the_successors_walk_is_found_and_removed() {
    let fixture = Fixture::created("p3-late-add");
    let hold = fixture.root.join("hold");
    create_dir(&hold);
    let stub_dir = fixture.root.join("stub");
    create_dir(&stub_dir);
    let stub = stub_dir.join("git");
    write_file(
        &stub,
        b"#!/bin/sh\n\
          case \" $* \" in\n\
          *\" worktree add \"*)\n\
          if mkdir \"$UPSTROKE_PR330_LATE_ADD_HOLD/claimed\" 2>/dev/null; then\n\
          : > \"$UPSTROKE_PR330_LATE_ADD_HOLD/held\"\n\
          n=0\n\
          while [ ! -e \"$UPSTROKE_PR330_LATE_ADD_HOLD/release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n+1)); done\n\
          fi ;;\n\
          esac\n\
          exec \"$UPSTROKE_PR330_LATE_ADD_REAL_GIT\" \"$@\"\n",
    );
    super::fixture::set_mode(&stub, 0o755);
    let real = real_git();
    let mut path = std::ffi::OsString::from(stub_dir.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let child = {
        let (root, hold, real, path) = (
            fixture.root.clone(),
            hold.clone(),
            real.clone(),
            path.clone(),
        );
        std::thread::spawn(move || {
            crate::agent::proc::test_support::run_test_isolated(
                "workspace_manager::tests::late_add_child",
                &[
                    (LATE_ADD_ROOT, root.as_os_str()),
                    (LATE_ADD_HOLD, hold.as_os_str()),
                    (LATE_ADD_REAL_GIT, real.as_os_str()),
                    ("PATH", path.as_os_str()),
                ],
                WITNESS_BOUND,
            )
        })
    };
    await_marker(&hold.join("held"), "the dead add reaching its Git");

    let slot = fixture.task("alpha", 1);
    let (_, c2) = (fixture.head.clone(), fixture.head.clone());
    let checkout = successor_takes_the_slot(&fixture.manager, &slot, &c2);
    write_file(&hold.join("release"), b"");
    let ended = child.join().expect("the child's thread");
    assert!(
        ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("late add: added"),
        "the dead add ran late and recreated its instance: {ended}"
    );
    let dead = of_incarnation(&fixture, "inc-0");
    let late = dead.slot_path(&slot);
    assert!(late.join(".git").exists(), "the late add's checkout");
    let late_admin = super::fixture::registration_of(&fixture.manager, &late);
    assert!(
        !dead.intent_path(&slot).exists(),
        "and no intent: the walk removed it"
    );
    assert_successor_intact(&fixture.manager, &checkout, &c2);
    assert_eq!(
        fixture.manager.intents().expect("intents"),
        vec![slot.clone()]
    );

    assert!(
        !fixture
            .manager
            .remove_execution_root(&mut NoHooks, RootRemoval::AtFinalization)
            .expect("finalization's last step"),
        "the successor's own checkout keeps the root"
    );
    assert!(
        !late.exists() && !late_admin.exists(),
        "the sweep removed the late instance"
    );
    assert_successor_intact(&fixture.manager, &checkout, &c2);
}
