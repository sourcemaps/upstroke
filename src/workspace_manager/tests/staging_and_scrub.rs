#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// R-O1, the replacement for `finalize.rs:421-422`'s first history: the task
/// scrub, then the snapshot scrub, with no injection, on the frozen fixture
/// and on its second-incarnation twin.
#[test]
fn r_o1_a_cross_kind_scrub_leaves_no_instance_of_either_slot_registered() {
    for earlier in [false, true] {
        let fixture = Fixture::created(&format!("r-o1-{earlier}"));
        let instances = CrossKindInstances::build(&fixture, earlier);
        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
                .expect("a torn snapshot registration does not wedge the task scrub"),
            1
        );
        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, snapshots_only)
                .expect("the snapshot scrub converges"),
            1
        );
        instances.assert_converged(&fixture);
    }
}

/// R-O2 on the frozen `CrossKind` fixture: one instance of alpha, its own.
#[test]
fn r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_one_instance_of_alpha()
 {
    stop_a_cross_kind_scrub_at_every_phase(false);
}

/// R-O2 on the second fixture: an earlier incarnation's instance of alpha too.
#[test]
fn r_o2_a_cross_kind_scrub_stopped_at_any_phase_converges_with_no_instance_registered_with_an_earlier_incarnations_instance()
 {
    stop_a_cross_kind_scrub_at_every_phase(true);
}

/// R-O3, the replacement for `finalize.rs:456`
/// (`scrub_slots_converges_past_a_torn_registration_of_the_kind_it_reclaims`):
/// alpha's and bravo's task `g1`, bravo's torn and sorting second; the task
/// scrub returns 2, Git lists no instance of either, and alpha's own
/// administrative directory, captured before the scrub, is gone — which the
/// frozen test does not assert, and which its suffix predicate cannot see
/// under per-incarnation names.
#[test]
fn r_o3_a_task_scrub_past_a_torn_registration_leaves_no_instance_registered() {
    for earlier in [false, true] {
        let fixture = Fixture::created(&format!("r-o3-{earlier}"));
        let alpha = fixture.task("alpha", 1);
        let bravo = fixture.task("bravo", 1);
        let mut tracked = vec![add_tracked(&fixture, &fixture.manager, &alpha)];
        if earlier {
            let earlier = of_incarnation(&fixture, "inc-0");
            tracked.push(add_tracked(&fixture, &earlier, &alpha));
        }
        let mut torn = add_tracked(&fixture, &fixture.manager, &bravo);
        torn.admin = tear_registration(&fixture.manager, &torn.checkout);
        assert_enumeration_dies_on(&fixture, &torn.admin);
        tracked.push(torn);
        assert_eq!(
            fixture.manager.intents().expect("intents"),
            vec![alpha.clone(), bravo.clone()],
            "the torn slot sorts second, behind an intent the scrub reaches first"
        );

        assert_eq!(
            scrub_kind(&fixture.manager, &mut NoHooks, tasks_only)
                .expect("one torn registration does not wedge the scrub of the others"),
            2
        );
        assert!(fixture.manager.intents().expect("intents").is_empty());
        for tracked in &tracked {
            assert!(
                !tracked.checkout.exists() && !tracked.admin.exists() && !tracked.intent.exists(),
                "{} is reclaimed with its registration and its intent",
                tracked.checkout.display()
            );
        }
        for slot in [&alpha, &bravo] {
            assert!(
                registered_instances_of(&fixture.manager, slot).is_empty(),
                "Git lists no instance of {slot:?}"
            );
        }
    }
}

/// `T-DISPATCH`'s recreate on resume, through the production path
/// (`verify_or_recreate`): the dispatching incarnation leaves its open
/// generation with its intent and its instance, and three fresh incarnations
/// resume it in turn. Each finds no instance of its own, recreates the
/// generation as its own, and leaves exactly one intent of it in the intents
/// directory, its own: every earlier incarnation's intent is reclaimed before
/// the replacement is created (erratum E-FUC-3's item 3; the follow-up C record,
/// `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`, §4.5).
/// At `83516466` the recreate removed the earlier instances' checkouts and
/// registrations and kept their intents, so the counts were 2, 3 and 4 (the
/// follow-up C record, §6.10).
#[test]
fn every_resume_that_recreates_an_open_generation_leaves_one_intent_its_own() {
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

/// T-RR1 (follow-up C record, `48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`,
/// §5.2, FUC-D4-RERERE): with rerere enabled, a recorded resolution
/// and auto-update, the repair materialization's pick reads `Conflict` with
/// Git's markers in the file, `rr-cache` is the same names, sizes and bytes
/// before and after, and no `MERGE_RR` exists in the slot's git dir: the pick
/// neither read nor wrote the repository's shared rerere state.
#[test]
fn t_rr1_the_repair_pick_neither_replays_nor_records_a_rerere_resolution() {
    let fixture = Fixture::created("rerere-repair");
    let recorded = record_a_resolution(&fixture);
    let slot = fixture.task("alpha", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &recorded.main)
        .expect("the repair slot at main");
    let before = tree_bytes(&recorded.rr_cache);
    let materialized = fixture
        .manager
        .repair_materialize(&mut NoHooks, &slot, &recorded.side)
        .expect("the pick runs");
    assert_eq!(
        materialized,
        Materialized::Conflict,
        "Git's own conflict, unresolved"
    );
    let content = fs::read_to_string(path.join("r.txt")).expect("the conflicted file");
    assert!(
        content.contains("<<<<<<<") && !content.contains("line 5 resolved"),
        "Git's markers, not the user's recorded resolution: {content}"
    );
    assert_eq!(
        tree_bytes(&recorded.rr_cache),
        before,
        "rr-cache is untouched"
    );
    assert!(
        !slot_git_dir(&fixture, &slot).join("MERGE_RR").exists(),
        "and the slot's git dir has no MERGE_RR"
    );
}

/// T-RR2: the same for the proposal pick and the state it leaves.
#[test]
fn t_rr2_the_proposal_pick_neither_replays_nor_records_a_rerere_resolution() {
    let fixture = Fixture::created("rerere-proposal");
    let recorded = record_a_resolution(&fixture);
    let slot = Slot::Staging { sequence: 1 };
    fixture
        .manager
        .write_intent(&mut NoHooks, &slot)
        .expect("intent");
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &slot, &recorded.main)
        .expect("the staging slot at main");
    let before = tree_bytes(&recorded.rr_cache);
    fixture
        .manager
        .proposal_cherry_pick(&mut NoHooks, &slot, &recorded.side)
        .expect_err("the pick conflicts");
    assert!(
        matches!(
            fixture
                .manager
                .proposal_state(&slot, &recorded.main)
                .expect("the state the pick left"),
            ProposalState::Conflict { .. }
        ),
        "the proposal reads Git's conflict, not a resolution staged behind it"
    );
    let content = fs::read_to_string(path.join("r.txt")).expect("the conflicted file");
    assert!(
        content.contains("<<<<<<<") && !content.contains("line 5 resolved"),
        "{content}"
    );
    assert_eq!(
        tree_bytes(&recorded.rr_cache),
        before,
        "rr-cache is untouched"
    );
    assert!(!slot_git_dir(&fixture, &slot).join("MERGE_RR").exists());
}

/// The plan of a torn registration's repair reads every instance of every
/// slot: an earlier incarnation's add killed while it wrote `commondir` left
/// its registration torn, so Git's enumeration dies on it, and another slot's
/// intent removal — whose revalidation runs that enumeration — repairs it
/// through the torn slot's own removal and then succeeds. A plan that read
/// only this incarnation's instance of each slot found nothing to repair, and
/// the removal refused on every attempt.
#[test]
fn a_torn_registration_an_earlier_incarnation_left_is_repaired_with_its_slot() {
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

/// The torn-registration repair removes only the instance its plan proved
/// torn. The successor runs `alpha` and has written its paid edits there; a
/// dead incarnation's late add recreates its own instance of `alpha`, with no
/// intent, beside it. Then the successor retires the unrelated slot `beta`,
/// and its intent removal revalidates through Git's enumeration.
///
/// - **Whole**, the control, first: the late add's registration is whole,
///   nothing is repaired, and the retirement of `beta` touches no instance of
///   `alpha`.
/// - **Torn**: the late add's registration is left as a kill leaves it, so
///   the enumeration dies on it and the repair runs. It removes the dead
///   instance's checkout and registration and nothing else: the successor's
///   checkout, its registration, its intent and its paid edits stay, its
///   instance still verifies, and Git enumerates again. A repair that removed
///   every instance of the torn instance's slot deleted the successor's live
///   worktree (executed at `83516466`, the follow-up C record, §6.10).
#[test]
fn a_torn_earlier_instances_repair_leaves_the_successors_live_instance_of_its_slot() {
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

/// P-2 (§4.6): child processes, each a dead incarnation of the run under its
/// own fixed incarnation id, are killed inside the add in turn — before Git
/// ran and after it finished — and the parent then resumes as a further
/// incarnation. After its walk the census lists only the parent's own
/// instances; after finalization it lists none, and the root is removed.
#[test]
fn p2_instances_of_killed_incarnations_in_other_processes_are_reclaimed_by_the_resume() {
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
            .remove_execution_root(&mut NoHooks)
            .expect("finalization's last step"),
        "the root is removed"
    );
    let (entries, registered, intents) = instance_census(&fixture.manager);
    assert!(
        entries.is_empty() && registered.is_empty() && intents.is_empty(),
        "{entries:?} / {registered:?} / {intents:?}"
    );
}

/// P-3 (§4.3, through the production funnels): a dead incarnation's add is
/// held before its Git runs, in a process of its own. The successor's walk
/// reclaims the slot (the dead intent; nothing else exists yet), adds its own
/// instance and writes the paid edits; the add is released and its Git
/// recreates the dead instance — checkout and registration, no intent. The
/// successor's instance is untouched; `intents()` reaches the late instance;
/// the final sweep removes it and keeps the successor's, whose checkout keeps
/// the root.
#[cfg(unix)]
#[test]
fn p3_a_late_add_released_after_the_successors_walk_is_found_and_removed() {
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
            .remove_execution_root(&mut NoHooks)
            .expect("finalization's last step"),
        "the successor's own checkout keeps the root"
    );
    assert!(
        !late.exists() && !late_admin.exists(),
        "the sweep removed the late instance"
    );
    assert_successor_intact(&fixture.manager, &checkout, &c2);
}

/// FUC-D5-WINPATHBYTES, natively: under a private root whose name carries
/// two `é`, a task instance whose `$GIT_DIR` Git for Windows would be handed
/// is 221 UTF-8 bytes — 217 ASCII characters and the two `é`, 219 characters
/// — is refused at once, before any registry access: no destination is
/// made and nothing is registered. One byte less, 220, is added.
#[cfg(windows)]
#[test]
fn a_git_dir_over_the_byte_budget_is_refused_before_any_registry_access_on_windows() {
    use crate::runner::host::GitdirRule;

    let fixture = Fixture::created("winpathbytes");
    let private = fixture.root.join("p\u{e9}\u{e9}");
    create_dir(&private);
    let manager =
        WorkspaceManager::derive(&fixture.base, &private, super::fixture::RUN_ID, "inc-1")
            .expect("derive under the accented private root");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let root = manager
        .execution_root()
        .to_str()
        .expect("the execution root is UTF-8")
        .len();
    // `<root>/tasks/k<key>-g1_<tag>/.git`, as Git for Windows renders it.
    let fixed = root + "/tasks/k".len() + "-g1_".len() + InstanceTag::LEN + "/.git".len();
    let task = |bytes: usize| {
        let key = "a".repeat(
            bytes
                .checked_sub(fixed)
                .filter(|length| *length > 0)
                .unwrap_or_else(|| panic!("the fixture's root ({root} bytes) leaves no key")),
        );
        fixture.task(&key, 1)
    };
    let rendered = |slot: &Slot| {
        let git_dir = manager.slot_path(slot).join(".git");
        String::from_utf8(GitdirRule::Windows.spelling(git_dir.to_str().expect("UTF-8").as_bytes()))
            .expect("UTF-8")
    };

    let over = task(221);
    let spelled = rendered(&over);
    assert_eq!(
        (spelled.len(), spelled.chars().count()),
        (221, 219),
        "{spelled}"
    );
    manager
        .write_intent(&mut NoHooks, &over)
        .expect("the intent");
    let store = manager.common_git_dir().join("worktrees");
    let registered_before = fs::read_dir(&store).map_or(0, |entries| entries.count());
    let message = match manager.add_worktree(&mut NoHooks, &over, &fixture.head) {
        Err(UpstrokeError::Refused { message }) => message,
        other => panic!("the add is refused by its budget: {other:?}"),
    };
    assert!(
        message.contains("221 bytes") && message.contains("220"),
        "{message}"
    );
    assert!(
        !manager.slot_path(&over).exists(),
        "no destination was made: the refusal came before the registry phase"
    );
    assert_eq!(
        fs::read_dir(&store).map_or(0, |entries| entries.count()),
        registered_before,
        "and nothing was registered"
    );

    let at = task(220);
    assert_eq!(rendered(&at).len(), 220);
    manager.write_intent(&mut NoHooks, &at).expect("the intent");
    let added = manager
        .add_worktree(&mut NoHooks, &at, &fixture.head)
        .expect("a 220-byte $GIT_DIR is within Git for Windows' budget");
    assert!(added.join(".git").exists());
}

/// T-C1-READERS, the manager's reader: closure 1's predicate (#329's follow-up B record,
/// `48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §8.4) over every construction `fixture::registration_constructions` makes —
/// whole; each name of the entry removed, or the first three empty; the `.git`
/// removed, a directory or no pointer; an entry outside the store; `commondir`
/// or `gitdir` naming another repository or checkout; relative pointers; a link
/// in place of `index`. The topology twin is run over the same constructions
/// beside it (`dispatch::tests`).
#[test]
fn closure_one_reader_answers_every_registration_construction_as_the_check_states() {
    let fixture = Fixture::created("f-readers-manager");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let cases: Vec<(String, Result<(), String>)> =
        super::fixture::registration_constructions(&fixture)
            .into_iter()
            .map(|construction| {
                let found = super::fixture::manager_registration_found(
                    &construction.checkout,
                    &common,
                    &super::ComposedCommonDir::Unknown,
                );
                let outcome = match (construction.expected, &found) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(words), Err(text)) if text.contains(words) => Ok(()),
                    (expected, found) => Err(format!("expected {expected:?}, found {found:?}")),
                };
                (construction.label.to_owned(), outcome)
            })
            .collect();
    assert!(cases.len() >= 15, "every construction was made");
    report_cases(&cases);
}

/// T-C1-CLS-MGR's control: with the registration whole, the same pick is
/// classified as the conflict on `a.txt`, at C and under F.
#[test]
fn a_staging_conflict_in_a_whole_registration_is_classified_as_the_conflict() {
    let fixture = Fixture::created("f-cls-whole");
    let (staging, _, _, head) = a_conflicted_staging_pick_on_an_empty_head(&fixture);
    match fixture.manager.proposal_state(&staging, &head) {
        Ok(ProposalState::Conflict { paths }) => {
            assert!(format!("{paths:?}").contains("a.txt"), "{paths:?}");
        }
        other => panic!("the genuine conflict: {other:?}"),
    }
}

/// T-C1-P1-DIFF's control: in a whole registration a diff against a tree that
/// is not an object is the Git error it was, at C and under F.
#[test]
fn a_candidate_diff_failing_in_a_whole_registration_stays_a_git_error() {
    let fixture = Fixture::created("f-diff-whole");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let absent = "0123456789abcdef0123456789abcdef01234567";
    match fixture.manager.candidate_diff(&slot, &fixture.seed, absent) {
        Err(UpstrokeError::Git { .. }) => {}
        other => panic!("the Git error, unrefused: {other:?}"),
    }
}

/// T-C1-P1-OWNERR's control: in a whole registration the function's own Git
/// error is returned unrefused, at C and under F.
#[test]
fn a_materializations_own_git_error_in_a_whole_registration_stays_a_git_error() {
    let fixture = Fixture::created("f-ownerr-whole");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    match fixture.manager.repair_materialize(
        &mut NoHooks,
        &slot,
        "0123456789abcdef0123456789abcdef01234567",
    ) {
        Err(UpstrokeError::Git { message }) => {
            assert!(message.contains("left no unmerged entry"), "{message}");
        }
        other => panic!("the function's own Git error: {other:?}"),
    }
}

/// T-C1-ANS-MATERIALIZE's controls: with the registration whole the three
/// shapes are observed as they are, at C and under F.
#[test]
fn a_materialization_in_a_whole_registration_observes_conflict_empty_and_clean() {
    let fixture = Fixture::created("f-materialize-whole");
    let ours = commit_changing_a(&fixture, &fixture.seed, "ours\n", "ours");
    let theirs = commit_changing_a(&fixture, &fixture.seed, "theirs\n", "theirs");
    let (conflict, _, _) = task_slot_at(&fixture, "conflict", &ours);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &conflict, &theirs)
            .expect("the conflict is a result"),
        Materialized::Conflict
    );
    let (present, _, _) = task_slot_at(&fixture, "present", &fixture.side.clone());
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &present, &fixture.side)
            .expect("an already-present change"),
        Materialized::Empty
    );
    let empty = git(
        &fixture.base,
        &["hash-object", "-t", "tree", "-w", "/dev/null"],
    );
    let head = git(
        &fixture.base,
        &[
            "commit-tree",
            &empty,
            "-p",
            &fixture.seed,
            "-m",
            "an empty head",
        ],
    );
    let (applies, _, _) = task_slot_at(&fixture, "applies", &head);
    assert_eq!(
        fixture
            .manager
            .repair_materialize(&mut NoHooks, &applies, &fixture.side)
            .expect("a change that applies"),
        Materialized::Clean
    );
}

/// T-ENV-MGR, the integration correction's manager face (F): a `worktrees`
/// store linked into another repository, under an inherited
/// `GIT_COMMON_DIR` naming the run's common directory (R-C-REGISTRY's part 2),
/// keeps the manager's guarded reads and its kept-instance guard whole. C4's
/// layout inherits the absolute value. C5's inherits a relative one, derived
/// here from the actual paths, with the base as deep below the root as the
/// manager's work trees (PROP:2129), and this test asserts that the value names
/// the run's common directory from the base and from the slot the child adds.
/// The same C4 layout with nothing inherited is refused by the guarded read,
/// the original rule. With nothing inherited `derive` refuses a link already
/// in place (R-C-REGISTRY part 1's start refusal, which
/// [`derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited`]
/// witnesses), so in that sequence the child plants the link itself, once its
/// own `derive` has passed: the link a guarded read meets after the start.
/// This process inherits nothing either, and derives the slot path before it
/// plants any link. Each sequence runs in an isolated child whose
/// environment alone carries the value; the guarded operations are
/// `candidate_stage` (the manifest's read), `candidate_write_tree` (its
/// pre-check) and `kept_instances`.
#[cfg(unix)]
#[test]
fn a_linked_registry_keeps_the_managers_guarded_reads_under_the_inherited_common_dir() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for sequence in ["C4", "C5", "C4 with nothing inherited"] {
        let tree = scratch("f-linked-manager");
        let root = fs::canonicalize(tree.path()).expect("the canonical scratch root");
        assert!(
            root.parent().is_some(),
            "the scratch root is not the filesystem root"
        );
        let below = Path::new(if sequence == "C5" {
            super::fixture::EQUAL_DEPTH_BASE
        } else {
            "repo"
        });
        let base = root.join(below);
        create_dir(&base);
        create_dir(&root.join("private"));
        git(&base, &["init", "-q", "-b", "main"]);
        git(&base, &["config", "user.email", "tests@upstroke.local"]);
        git(&base, &["config", "user.name", "upstroke tests"]);
        write_file(&base.join("a.txt"), b"one\n");
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "seed"]);
        let other = root.join("other");
        git(
            &root,
            &[
                "clone",
                "-q",
                &base.to_string_lossy(),
                &other.to_string_lossy(),
            ],
        );
        let elsewhere = other.join(".git").join("worktrees");
        create_dir(&elsewhere);
        let common = fs::canonicalize(base.join(".git")).expect("the run's common directory");
        let depth = below.components().count();
        let named = common
            .strip_prefix(&root)
            .expect("the common directory is below the root");
        let slot_path = WorkspaceManager::derive(
            &base,
            &root.join("private"),
            super::fixture::RUN_ID,
            "inc-linked",
        )
        .expect("derive the manager the child derives")
        .slot_path(&Slot::Task {
            key: "linked".to_owned(),
            generation: 1,
        });
        if sequence != "C4 with nothing inherited" {
            super::fixture::link_directory(&elsewhere, &base.join(".git").join("worktrees"));
        }
        let mut relative = PathBuf::new();
        for _ in 0..depth {
            relative.push("..");
        }
        relative.push(named);
        if sequence == "C5" {
            for from in [&base, &slot_path] {
                assert_eq!(
                    from.ancestors().nth(depth).map(|top| top.join(named)),
                    Some(common.clone()),
                    "`{}` from {} names the run's common directory, climbing to the scratch \
                     root and no further",
                    relative.display(),
                    from.display()
                );
            }
        }
        let value = if sequence == "C5" {
            relative.into_os_string()
        } else {
            common.clone().into_os_string()
        };
        let mut vars: Vec<(&str, &OsStr)> = vec![
            (F_LINKED_ROOT, root.as_os_str()),
            (F_LINKED_BASE, below.as_os_str()),
            (F_LINKED_SEQUENCE, OsStr::new(sequence)),
        ];
        if sequence != "C4 with nothing inherited" {
            vars.push(("GIT_COMMON_DIR", value.as_os_str()));
        }
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "workspace_manager::tests::linked_registry_guarded_reads_child",
            &vars,
            std::time::Duration::from_secs(180),
        );
        let outcome = if ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed")
        {
            Ok(())
        } else {
            Err(ended.to_string())
        };
        cases.push((sequence.to_owned(), outcome));
        drop(tree);
    }
    report_cases(&cases);
}

/// T-PIN-2 (F-R12-PIN-LOSS-FALLBACK): a removal that bound its registration
/// while the store was the pinned link refuses, before its checkout is
/// touched, when the store is no longer that link resolving to the pinned
/// target: re-pointed to a directory holding a copy of the bound entry,
/// replaced by a plain directory holding one, or removed. Each is made at the
/// removal's `Before` hook, after its scan bound the registration, and the
/// first two before its scan as well. It never falls back to the walk from the
/// common git dir: the checkout, the pinned entry and every copy are
/// untouched, and the refusal names what the store is now. A removed link is
/// not made before the scan, which then finds no store and keeps its own
/// refusal, unchanged.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. Each case's manager is derived, its loss made and its removal run
/// in a [`pinned_store_lost_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_pinned_store_lost_before_its_removal_refuses_before_the_checkout_is_touched() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (index, (case, _)) in PIN_LOSS_CASES.into_iter().enumerate() {
        let fixture = Fixture::created(&format!("pin-lost-{index}"));
        fixture.add_task(&mut NoHooks, "alpha", 1);
        link_store_to(&fixture, &fixture.root.join("pinned"));
        let outcome = run_pin_child("pinned_store_lost_child", &fixture, case, &[]);
        cases.push((case.to_owned(), outcome));
    }
    report_cases(&cases);
}

/// T-PIN-4: the pinned target itself exchanged at the `Before` hook, renamed
/// away and a link to a victim holding a copy of the bound entry planted at
/// its path, leaves a store that no longer resolves to the pinned target. The
/// removal refuses before its checkout is touched, and the victim and the
/// original target, moved aside, are untouched.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. The manager is derived, and the removal run, in a
/// [`pinned_target_exchanged_child`] that inherits the run's canonical common
/// directory as an absolute `GIT_COMMON_DIR`: with nothing inherited R5's
/// start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_pinned_target_exchanged_for_a_link_at_the_before_hook_refuses_the_removal() {
    let fixture = Fixture::created("pin-target-exchanged");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    link_store_to(&fixture, &fixture.root.join("pinned"));
    let outcome = run_pin_child(
        "pinned_target_exchanged_child",
        &fixture,
        "pin-target-exchanged",
        &[],
    );
    report_cases(&[("pin-target-exchanged".to_owned(), outcome)]);
}

/// T-PIN-6 (F-R12-REBOUND-PHASE): under a pinned store, a registration whose
/// identity is rewritten at the `Before` hook is caught where it always was,
/// at the destructive boundary. That comes after the checkout's deletion,
/// which the removal's order makes first, and it keeps `locked` and the
/// entry.
///
/// **Admission.** The registration is made in this process, which inherits
/// nothing. The manager is derived, and the removal run, in a
/// [`registration_rebound_under_pin_child`] that inherits the run's canonical
/// common directory as an absolute `GIT_COMMON_DIR`: with nothing inherited
/// R5's start check refuses the derivation over this store, linked out of the
/// common directory.
#[test]
fn a_registration_rebound_under_a_pinned_store_keeps_its_admin_state() {
    let fixture = Fixture::created("pin-rebound");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    link_store_to(&fixture, &fixture.root.join("pinned"));
    let outcome = run_pin_child(
        "registration_rebound_under_pin_child",
        &fixture,
        "pin-rebound",
        &[],
    );
    report_cases(&[("pin-rebound".to_owned(), outcome)]);
}

/// R-C-RELSTORE's rule over each scalar name, at the check itself. This is
/// this head's function, so it is no red/green row: the rows that run red at
/// the bound master are the `derive` and pre-lock witnesses. A relative value
/// and an empty one refuse, naming the variable and saying to export it as an
/// absolute path; an absolute one does not; nothing inherited refuses nothing.
#[test]
fn a_relative_or_empty_repository_wide_path_refuses_naming_itself_and_an_absolute_one_does_not() {
    let absolute = std::env::temp_dir().join("r5-absolute");
    assert!(
        absolute.is_absolute(),
        "the fixture's absolute value: {}",
        absolute.display()
    );
    for name in REPOSITORY_WIDE_PATHS {
        for relative in ["../objects", "objects", "./config", ""] {
            let refusal =
                refuse_relative_repository_wide_values(only(name, OsStr::new(relative)), None)
                    .expect_err("a value that is not an absolute path refuses");
            assert_eq!(
                refusal,
                Refusal::RelativeRepositoryWideName {
                    name,
                    why: NotAbsolute::Value(OsString::from(relative)),
                },
                "`{name}={relative}`"
            );
            let message = refusal.to_string();
            assert!(
                message.contains(&format!("the inherited `{name}`"))
                    && message.contains(&format!("export `{name}` as an absolute path")),
                "the refusal names the variable and says to export it as an absolute path: \
                 {message}"
            );
        }
        assert_eq!(
            refuse_relative_repository_wide_values(only(name, absolute.as_os_str()), None),
            Ok(()),
            "`{name}` holding an absolute path is not refused"
        );
    }
    assert_eq!(
        refuse_relative_repository_wide_values(
            REPOSITORY_WIDE_PATHS.map(|name| (name, None)),
            None,
        ),
        Ok(()),
        "nothing inherited, nothing refused"
    );
}

/// The check reads the seven names the owner adopted, and [`COMMON_DIR`] is
/// not among them: option (C) gives a relative `GIT_COMMON_DIR` its meaning at
/// the started checkout, so it is not refused.
#[test]
fn the_relative_name_check_reads_the_seven_adopted_names_and_not_the_common_directory() {
    let mut read = REPOSITORY_WIDE_PATHS.to_vec();
    read.push(ALTERNATE_OBJECT_DIRECTORIES);
    assert_eq!(
        read,
        [
            "GIT_OBJECT_DIRECTORY",
            "GIT_SHALLOW_FILE",
            "GIT_GRAFT_FILE",
            "GIT_CONFIG",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ],
        "R-C-RELSTORE's seven names, as adopted"
    );
    assert!(
        !read.contains(&COMMON_DIR),
        "`GIT_COMMON_DIR` is not refused"
    );
}

/// R-C-RELSTORE's list rule at the check itself (this head's function, as
/// above), against Git's own parser as `alternate_entries` cites it: the
/// platform's separator, comments, empty entries, C-style quoting across a
/// separator, the byte Git steps past after a closing quote, broken quoting
/// read as written, the escapes, and a decoded NUL that cannot be classified
/// exactly.
#[test]
fn the_alternates_list_is_split_and_unquoted_exactly_as_git_does() {
    let sep = char::from(ALTERNATES_SEPARATOR);
    let other = if sep == ':' { ';' } else { ':' };
    let (a, b) = (rooted("a"), rooted("b"));
    let spanning = rooted(&format!("x{sep}y"));
    let relative = |entry: &str| Classified::Relative(entry.to_owned());
    for (list, entries, expected) in [
        (String::new(), Vec::new(), Classified::Accepted),
        (a.clone(), vec![a.clone()], Classified::Accepted),
        (
            format!("{a}{sep}{b}"),
            vec![a.clone(), b.clone()],
            Classified::Accepted,
        ),
        (
            "../pool".to_owned(),
            vec!["../pool".to_owned()],
            relative("../pool"),
        ),
        (
            format!("{a}{sep}../pool"),
            vec![a.clone(), "../pool".to_owned()],
            relative("../pool"),
        ),
        (
            format!("\"{spanning}\""),
            vec![spanning.clone()],
            Classified::Accepted,
        ),
        (
            spanning.clone(),
            vec![rooted("x"), "y".to_owned()],
            relative("y"),
        ),
        (
            format!("{a}{other}y"),
            vec![format!("{a}{other}y")],
            Classified::Accepted,
        ),
        (
            format!("#../not-a-path{sep}{a}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("{sep}{sep}{a}{sep}{sep}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"\"{sep}{a}"),
            vec![a.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\"/b"),
            vec![a.clone(), "b".to_owned()],
            relative("b"),
        ),
        (
            format!("\"{a}\"x{sep}{b}"),
            vec![a.clone(), b.clone()],
            Classified::Accepted,
        ),
        (
            format!("\"{a}{sep}{b}"),
            vec![format!("\"{a}"), b.clone()],
            relative(&format!("\"{a}")),
        ),
        (
            format!("\"\\q{a}\""),
            vec![format!("\"\\q{a}\"")],
            relative(&format!("\"\\q{a}\"")),
        ),
        (
            format!("\"\\400{a}\""),
            vec![format!("\"\\400{a}\"")],
            relative(&format!("\"\\400{a}\"")),
        ),
        (
            format!("\"{a}\\t\\\\\\\"\""),
            vec![format!("{a}\t\\\"")],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\\101\""),
            vec![format!("{a}A")],
            Classified::Accepted,
        ),
        (
            format!("\"{a}\\000b\""),
            vec![format!("{a}\0b")],
            Classified::Unclassified,
        ),
    ] {
        let wanted: Vec<Vec<u8>> = entries
            .iter()
            .map(|entry| entry.as_bytes().to_vec())
            .collect();
        assert_eq!(
            alternate_entries(list.as_bytes(), ALTERNATES_SEPARATOR),
            wanted,
            "`{list}` decodes into the entries Git takes"
        );
        let outcome = not_absolute_alternates(OsStr::new(&list));
        match expected {
            Classified::Accepted => assert_eq!(outcome, None, "`{list}`"),
            Classified::Relative(entry) => assert_eq!(
                outcome,
                Some(NotAbsolute::Entry(OsString::from(entry))),
                "`{list}`"
            ),
            Classified::Unclassified => assert!(
                matches!(outcome, Some(NotAbsolute::Unclassified(_))),
                "`{list}`: {outcome:?}"
            ),
        }
    }
    let refusal = refuse_relative_repository_wide_values(
        REPOSITORY_WIDE_PATHS.map(|name| (name, None)),
        Some(OsStr::new("../pool")),
    )
    .expect_err("a relative entry refuses the list");
    let message = refusal.to_string();
    let list = ALTERNATE_OBJECT_DIRECTORIES;
    assert!(
        message.contains(&format!("the inherited `{list}` holds the entry `../pool`"))
            && message.contains(&format!("export `{list}` as an absolute path")),
        "the refusal names the variable and the entry: {message}"
    );
}

/// On Unix an entry is the bytes Git decodes, whatever they are: `\057` is the
/// `/` that makes an entry absolute, and an octal escape that decodes to a
/// byte no UTF-8 spells reaches the platform's rule unchanged.
#[cfg(unix)]
#[test]
fn on_unix_an_alternates_entry_is_classified_over_the_exact_bytes_git_decodes() {
    use std::os::unix::ffi::OsStringExt as _;

    assert_eq!(
        not_absolute_alternates(OsStr::new("\"\\057a\"")),
        None,
        "`\\057` decodes to `/`"
    );
    assert_eq!(
        not_absolute_alternates(OsStr::new("\"\\377x\"")),
        Some(NotAbsolute::Entry(OsString::from_vec(vec![0xff, b'x']))),
        "an entry that is not UTF-8 is still the bytes Git resolves"
    );
}

/// B-3, the Windows forms, executed on the Windows legs: a drive-relative
/// `C:x`, a bare `C:` and a root-relative `\x` or `/x` refuse, as a value and
/// as an entry of the `;`-separated list, while `C:\x`, `C:/x` and a UNC path
/// do not. Inside C-style quoting a lone backslash is an escape, so `"C:\a"`
/// decodes to `C:` and a BEL, which is not absolute, and `"C:\\a"` to `C:\a`;
/// an entry that is not Unicode once unquoted cannot be classified exactly.
#[cfg(windows)]
#[test]
fn on_windows_a_drive_or_root_relative_value_refuses_and_a_drive_or_unc_path_does_not() {
    for relative in ["C:x", "C:", "\\x", "/x"] {
        assert_eq!(
            refuse_relative_repository_wide_values(
                only("GIT_OBJECT_DIRECTORY", OsStr::new(relative)),
                None,
            ),
            Err(Refusal::RelativeRepositoryWideName {
                name: "GIT_OBJECT_DIRECTORY",
                why: NotAbsolute::Value(OsString::from(relative)),
            }),
            "`{relative}` as a value"
        );
        assert_eq!(
            not_absolute_alternates(OsStr::new(&format!("C:\\a;{relative}"))),
            Some(NotAbsolute::Entry(OsString::from(relative))),
            "`{relative}` as an entry"
        );
    }
    for absolute in ["C:\\x", "C:/x", "\\\\server\\share\\x"] {
        assert_eq!(
            refuse_relative_repository_wide_values(
                only("GIT_OBJECT_DIRECTORY", OsStr::new(absolute)),
                None,
            ),
            Ok(()),
            "`{absolute}` as a value"
        );
        assert_eq!(
            not_absolute_alternates(OsStr::new(&format!("C:\\a;{absolute}"))),
            None,
            "`{absolute}` as an entry"
        );
    }
    assert_eq!(not_absolute_alternates(OsStr::new("\"C:\\\\a\"")), None);
    assert_eq!(
        not_absolute_alternates(OsStr::new("\"C:\\a\"")),
        Some(NotAbsolute::Entry(OsString::from("C:\u{7}")))
    );
    assert!(matches!(
        not_absolute_alternates(OsStr::new("\"\\377x\"")),
        Some(NotAbsolute::Unclassified(_))
    ));
}

/// R-C-REGISTRY part 1 at `derive`, red at the bound master and green here: a
/// `worktrees` registry linked into another repository, linked through a chain
/// of links, or linked inside the common directory to a parent elsewhere
/// refuses the manager before its registry access, naming the entry and its
/// target, while this process inherits no `GIT_COMMON_DIR`. Each link is a
/// junction on Windows, so B-3's junction row executes there.
#[test]
fn derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited() {
    assert!(
        std::env::var_os(COMMON_DIR).is_none(),
        "the condition under test is that no `GIT_COMMON_DIR` is inherited, and this process \
         inherits one"
    );
    for layout in [
        "into another repository",
        "through a chain of links",
        "inside the common directory",
    ] {
        let fixture = Fixture::new("linked-registry-derive");
        let common = strip_verbatim(
            fs::canonicalize(fixture.base.join(".git")).expect("the run's common directory"),
        );
        let entry = common.join("worktrees");
        let other = fixture.root.join("other");
        create_dir(&other);
        git(&other, &["init", "-q", "-b", "main"]);
        let registry = other.join(".git").join("worktrees");
        create_dir(&registry);
        let target = match layout {
            "into another repository" => {
                plant_directory_link(&registry, &entry);
                registry
            }
            "through a chain of links" => {
                let hop = fixture.root.join("hop");
                plant_directory_link(&registry, &hop);
                plant_directory_link(&hop, &entry);
                registry
            }
            _ => {
                let nested = common.join("nested").join("worktrees");
                create_dir(&nested);
                plant_directory_link(&nested, &entry);
                nested
            }
        };
        let target =
            strip_verbatim(fs::canonicalize(&target).expect("the link's canonical target"));
        let error = WorkspaceManager::derive(
            &fixture.base,
            &fixture.private,
            super::fixture::RUN_ID,
            "inc-linked",
        )
        .expect_err("a linked registry refuses while no `GIT_COMMON_DIR` is inherited");
        assert_names_entry_and_target(&error, &entry, &target);
        assert!(
            !fixture.manager.execution_root().exists(),
            "{layout}: the refusal made nothing"
        );
    }
}

/// R-C-RELSTORE at the `derive` boundary, red at the bound master and green
/// here, each case in an isolated child whose environment alone carries the
/// name: each of the six scalar names relative and empty, and an alternates
/// list with a relative entry, with the bytes a quoted absolute entry leaves
/// after its closing quote, or with broken quoting. Every case refuses, naming
/// the variable and saying to export it as an absolute path, and leaves no
/// intent and no slot in the execution root, which was made clean.
#[cfg(unix)]
#[test]
fn derive_refuses_each_relative_repository_wide_name_before_any_slot() {
    let layout = relative_name_layout("relative-names-refused");
    let listed = layout.store.display().to_string();
    let mut cases: Vec<(&str, String)> = Vec::new();
    for name in [
        "GIT_OBJECT_DIRECTORY",
        "GIT_SHALLOW_FILE",
        "GIT_GRAFT_FILE",
        "GIT_CONFIG",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
    ] {
        cases.push((name, "../elsewhere".to_owned()));
        cases.push((name, String::new()));
    }
    let alternates = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
    cases.extend([
        (alternates, "../pool".to_owned()),
        (alternates, format!("{listed}:../pool")),
        (alternates, format!("\"{listed}\"/pool")),
        (alternates, format!("\"{listed}:{listed}")),
    ]);
    for (name, value) in cases {
        let report = derive_in_a_child(&layout, name, OsStr::new(&value));
        assert!(
            report.contains(DERIVE_ERROR)
                && report.contains(&format!("the inherited `{name}`"))
                && report.contains(&format!("export `{name}` as an absolute path")),
            "`{name}={value}` refuses `derive`, naming the variable: {report}"
        );
    }
}

/// RS-2, and the accepting halves of RS-3 and RS-4, at the `derive` boundary:
/// green at the bound master and here, each case in an isolated child whose
/// environment alone carries the name. Each of the six scalar names holding an
/// absolute path, and an alternates list that is empty, one quoted absolute
/// entry, or a comment before an absolute entry, is not refused, and leaves no
/// intent and no slot in the execution root.
#[cfg(unix)]
#[test]
fn derive_accepts_each_absolute_repository_wide_name() {
    let layout = relative_name_layout("relative-names-accepted");
    let listed = layout.store.display().to_string();
    let store = layout.store.clone().into_os_string();
    let absent = layout.tree.path().join("absent");
    let neutral = super::fixture::neutral_git_config().as_os_str().to_owned();
    let quoted = format!("\"{listed}\"");
    let commented = format!("#../not-a-path:{listed}");
    let alternates = "GIT_ALTERNATE_OBJECT_DIRECTORIES";
    for (name, value) in [
        ("GIT_OBJECT_DIRECTORY", store),
        ("GIT_SHALLOW_FILE", absent.join("shallow").into_os_string()),
        ("GIT_GRAFT_FILE", absent.join("grafts").into_os_string()),
        ("GIT_CONFIG", absent.join("config").into_os_string()),
        ("GIT_CONFIG_GLOBAL", neutral.clone()),
        ("GIT_CONFIG_SYSTEM", neutral),
        (alternates, OsString::new()),
        (alternates, OsString::from(quoted)),
        (alternates, OsString::from(commented)),
    ] {
        let report = derive_in_a_child(&layout, name, &value);
        assert!(
            report.contains(DERIVE_DERIVED),
            "`{name}={}` is not refused: {report}",
            Path::new(&value).display()
        );
    }
}

/// D7_CONFIG_REPAIR (root's checkpoint-3 disposition). `core_ignorecase` is
/// Git's effective answer, through the manager's builder, at every scope Git
/// reads, and a result Git cannot give cleanly is an error, never a guess.
///
/// Each child runs with every ambient Git control taken away and only its own
/// configuration added (`run_challenged_replacement_witness_child`), so no
/// user's repository or global file is read or written. In the `global`
/// child, the global file is a fixture file named by `GIT_CONFIG_GLOBAL` for
/// that child only. In the `environment` child, the pair is
/// `GIT_CONFIG_COUNT`/`KEY_0`/`VALUE_0`, again for that child only. Each child
/// writes a marker before it asserts, so a child that ran no test cannot pass
/// for one that did.
///
/// The controls are across children: the `neutral` child reads an untouched
/// repository as unset, and its repository-level `false` as false. That is
/// what makes the `global` child's `true` the global file's, and the
/// `environment` child's `true` over a repository-level `false` the
/// environment's.
#[test]
fn core_ignorecase_is_gits_effective_answer_at_every_scope() {
    let tree = scratch("d7-ignorecase-scopes");
    let global = tree.path().join("global.gitconfig");
    write_file(&global, b"[core]\n\tignorecase = true\n");
    let challenges: [(&str, Vec<(&str, OsString)>); 3] = [
        ("neutral", Vec::new()),
        (
            "global",
            vec![("GIT_CONFIG_GLOBAL", global.clone().into_os_string())],
        ),
        (
            "environment",
            vec![
                ("GIT_CONFIG_COUNT", OsString::from("1")),
                ("GIT_CONFIG_KEY_0", OsString::from("core.ignorecase")),
                ("GIT_CONFIG_VALUE_0", OsString::from("true")),
            ],
        ),
    ];
    for (scope, mut challenge) in challenges {
        let marker = tree.path().join(format!("ran-{scope}"));
        challenge.push((IGNORECASE_SCOPE, OsString::from(scope)));
        challenge.push((IGNORECASE_MARKER, marker.clone().into_os_string()));
        let status = super::fixture::run_challenged_replacement_witness_child(
            "workspace_manager::tests::core_ignorecase_helper",
            &challenge,
        );
        assert!(status.success(), "the `{scope}` child ended {status:?}");
        assert!(
            marker.exists(),
            "the `{scope}` child never reached the helper, so it measured nothing"
        );
    }
}
