#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::registry_access_and_deadlines as access;
use super::*;

// ---------------------------------------------------------------------------
// #329: the tolerant registry access
// (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`, §2.4–§9.34).
// ---------------------------------------------------------------------------

/// T4: two failures and then a success return the success, after three
/// attempts, with the two failures counted. On its repository's test clock
/// (the record's §9.33, B16), which only the waits the access asks for move,
/// so its attempts begin before the deadline however the host schedules them;
/// wall time is its containment.
#[test]
fn a_registry_access_passes_two_failures_and_returns_the_success_after_them() {
    access::run_a_registry_access_passes_two_failures_and_returns_the_success_after_them();
}

/// T4 (FUB-D6-DABSENCE): a veto that answers `Undecidable` refuses at once,
/// after one attempt, as a registry refusal naming why and carrying the
/// failure; never Git state, never attempted past, and not counted.
///
/// **"At once" is on its repository's test clock** (the record's §9.33, B16):
/// `took` is that [`super::RegistryClock`]'s, which only the waits the access
/// asks for move; the refusal asks for none, so its `took` on the clock is
/// zero, however the host schedules the test. Wall time is its containment. An
/// undecidable refusal at once in wall time is still asserted by a real
/// repository's test
/// (`an_add_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing`),
/// whose wall-time bound a long enough stall of the host can trip.
#[test]
fn an_undecidable_veto_refuses_at_once_naming_why() {
    access::run_an_undecidable_veto_refuses_at_once_naming_why();
}

/// T4 (the final attempt, FUD-D1-PROGRESS): a failure repaired by the
/// deadline is passed by the final attempt, the first made at or after the
/// deadline: after the deadline's cut-short sleep or, when the deadline passed
/// during the attempt before it, next, with no wait asked for before it (the
/// test below). Every attempt fails until the access's deadline, which is no
/// earlier than `REGISTRY_ACCESS_DEADLINE` after this test's clock was read;
/// only an attempt made at or after the deadline can succeed, and the contract
/// makes exactly one.
///
/// **On its repository's test clock** (the record's §9.33, B16, O-1): the
/// deadline, the repair and each attempt's reading are that
/// [`super::RegistryClock`]'s, which only the waits the access asks for move,
/// so a stall of the host before the first attempt makes that attempt no later
/// on it; the test build's 500 ms is the deadline on it. Wall time is its
/// containment.
#[test]
fn the_final_attempt_passes_a_failure_repaired_by_the_deadline() {
    access::run_the_final_attempt_passes_a_failure_repaired_by_the_deadline();
}

/// T4 (the final attempt, FUD-D1-PROGRESS): an attempt that began before the
/// deadline and failed after it is followed by the final attempt, with no wait
/// asked for before it, and a store repaired by the deadline is passed. The
/// first attempt reads the store before its repair and then lasts the
/// deadline's length and 100 ms more, so the nominal deadline passes while it
/// runs, as a slow Git command or a descheduled thread makes it pass.
///
/// **On its repository's test clock** (the record's §9.33, B16): the deadline,
/// the repair and each attempt's reading are that [`super::RegistryClock`]'s,
/// which only the first attempt's length and the waits the access asks for
/// move, so the first attempt begins before the deadline and reads the store
/// before its repair however the host schedules the test, and the deadline
/// passes during it. Wall time is its containment.
#[test]
fn the_final_attempt_follows_an_attempt_the_deadline_passed_during() {
    access::run_the_final_attempt_follows_an_attempt_the_deadline_passed_during();
}

/// T4: `contended_attempts` counts exactly the `Attempt` answers: two of them,
/// then a `Return`, count two (this test); an `Undecidable` and a `Return`
/// count nothing (`an_undecidable_veto_refuses_at_once_naming_why` above and
/// `residue_and_locks::a_registry_access_returns_a_vetoed_failure_unchanged_after_one_attempt`).
/// On its repository's test clock (the record's §9.33,
/// B16), so its attempts begin before the deadline however the host schedules
/// them; wall time is its containment.
#[test]
fn contended_attempts_counts_exactly_the_attempt_answers() {
    access::run_contended_attempts_counts_exactly_the_attempt_answers();
}

/// T4 (FUB-D6-BOUND): a veto that lasts the deadline's length and 100 ms more,
/// after an attempt that began before the deadline, so that the nominal
/// deadline passes while it runs, is followed by the final attempt alone, with
/// no wait asked for before it; the access refuses after that attempt's veto.
/// Nothing bounds the attempts' or the vetoes' runtimes, or the scheduling
/// between them.
///
/// **On its repository's test clock** (the record's §9.33, B16): the deadline,
/// each attempt's start and `took` are that [`super::RegistryClock`]'s, which
/// only the vetoes' length and the waits the access asks for move, so the
/// first attempt begins before the deadline however the host schedules the
/// test, and the deadline passes during the first veto. Wall time is its
/// containment.
#[test]
fn a_veto_that_blocks_past_the_deadline_is_followed_by_the_final_attempt_alone() {
    access::run_a_veto_that_blocks_past_the_deadline_is_followed_by_the_final_attempt_alone();
}

/// T4 and T9: with R-X held alone by another thread, as the torn-registration
/// plan holds it, a shared access (an add) refuses at its deadline with no
/// attempt run, and an unheld one (a list, a scan) runs at once. A shared
/// access beside another shared holder runs at once too, and an exclusive one
/// waits for the shared holder and refuses at its deadline.
///
/// **On its repository's test clock** (the record's §9.33, B16): each case's
/// `took` is that [`super::RegistryClock`]'s, which only the waits the access
/// asks for move. A case that waits for R-X reaches its deadline by those waits
/// alone, with no attempt run; a case that does not wait asks for none, and
/// its `took` on the clock is zero. A shared access beside a shared holder
/// returns `Ok(1)` while the holder's read guard is still held, which no access
/// that waited for or excluded that holder could. Wall time is its containment.
///
/// **A guarantee this test no longer makes** (the orchestrator's R-X
/// determination, B16): before B16 its cases that do not wait returned within
/// 500 ms of wall time (`took < REGISTRY_ACCESS_DEADLINE`, on the monotonic
/// clock). A real-time delay in the shared path that is not an R-X wait turn,
/// and still lets the access succeed while the holder is held, is not caught
/// here. R-X's wait refusing no earlier than its deadline, and an unheld list
/// beside R-X held alone not waiting, are still asserted in wall time by a real
/// repository's test
/// (`an_add_refuses_within_its_deadline_while_r_x_is_held_alone_and_a_list_does_not_wait`),
/// whose wall-time bounds a long enough stall of the host can trip.
#[test]
fn r_x_held_alone_refuses_a_shared_access_with_no_attempt_and_passes_an_unheld_one() {
    access::run_r_x_held_alone_refuses_a_shared_access_with_no_attempt_and_passes_an_unheld_one();
}

/// T11, transient (and T18's second shape, FUB-D5-OPTFILE's effect): the same
/// registration, finished by its writer only after the list has failed on it
/// once (the `CONTENDED_ATTEMPTS` handshake), is passed by a later attempt.
///
/// **Its list waits to the production deadline** (the record's §9.31, B14).
/// On the persistent Windows guest, under the suite's load, the list's first
/// attempt ended past the test build's 500 ms, and the access refused with no
/// attempt left for the registration its writer then finished.
#[test]
fn a_list_over_a_registration_half_written_passes_once_its_writer_finishes() {
    let fixture = Fixture::created("registry-tornok-transient");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let admin = plant_half_written_registration(&fixture, "foreign-transient");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let writer = {
        let (admin, head, common) = (admin.clone(), fixture.head.clone(), common.clone());
        std::thread::spawn(move || {
            let seen = await_contended(&common, before);
            finish_registration(&admin, &head);
            seen
        })
    };
    let records = fixture
        .manager
        .worktree_records()
        .expect("the list passes once the writer finishes");
    let seen = writer.join().expect("the writer");
    assert!(seen > before, "the list failed on the tear at least once");
    assert!(
        records
            .iter()
            .any(|record| record.path().ends_with("foreign-transient-checkout")),
        "and lists the finished registration: {records:?}"
    );
}

/// T12 (FUB-D3-PERM): an add into a store nothing can write fails in Git's
/// registry phase, before Git takes its destination over, on every attempt; it
/// refuses at its deadline carrying Git's "Permission denied", and leaves
/// nothing at the slot. Once the store is writable the same add succeeds.
#[cfg(unix)]
#[test]
fn an_add_into_a_store_nothing_can_write_refuses_at_its_deadline_and_leaves_nothing_at_the_slot() {
    let fixture = Fixture::created("registry-perm");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let store = fixture.manager.common_git_dir().join("worktrees");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let restore = unwritable(&store);
    let started = std::time::Instant::now();
    let result = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let took = started.elapsed();
    drop(restore);
    let message = registry_refusal(result, "an add into a store nothing can write");
    assert!(took >= REGISTRY_ACCESS_DEADLINE, "{took:?}");
    assert!(message.contains("Permission denied"), "{message}");
    assert!(
        contended_attempts(&common) > before,
        "the add was attempted again"
    );
    assert!(
        !fixture.manager.slot_path(&beta).exists(),
        "a refused add leaves no destination it made"
    );
    fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the same add succeeds once the store is writable");
}

/// T16: a destination that cannot be made is Git state at once, naming the
/// path and the OS error, before `git worktree add` runs: where Git's own add
/// would have failed to make it, so a verification defers on it as before.
#[cfg(unix)]
#[test]
fn an_add_whose_destination_cannot_be_made_is_git_state_at_once() {
    let fixture = Fixture::created("registry-destination-unmakeable");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let slot = fixture.manager.slot_path(&beta);
    let restore = unwritable(slot.parent().expect("the slot's parent"));
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let result = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    drop(restore);
    match result {
        Err(UpstrokeError::Git { message }) => assert!(
            message.contains(&slot.display().to_string())
                && message.contains("could not be made")
                && message.contains("`git worktree add` did not run"),
            "{message}"
        ),
        other => panic!("Git state at once, not {other:?}"),
    }
    assert_eq!(contended_attempts(&common), before, "no attempt");
}

/// T13 (R-X shared): every add's checkout is held past the test deadline by a
/// slow smudge filter, and four threads add and remove snapshots at once. Adds
/// hold R-X shared and never wait for each other, so every cycle completes; a
/// mutex taken by every access under a bounded wait refused cycles like these
/// (record §3.4: 3 of 120 of PR11's concurrency test).
#[cfg(unix)]
#[test]
fn adds_whose_checkouts_outlast_the_deadline_do_not_wait_for_each_other() {
    const THREADS: u32 = 4;
    const ROUNDS: u32 = 2;
    let fixture = Fixture::created("registry-rx-shared");
    let script = fixture.root.join("b329-slow.sh");
    executable(&script, "#!/bin/sh\nsleep 0.7\nexec cat\n");
    require_smudge_filter(&fixture, "b329slow", &script);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let manager = fixture.manager.clone();
                let head = fixture.head.clone();
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for round in 1..=ROUNDS {
                        let name = SnapshotName::gates(thread, 0, round);
                        let started = std::time::Instant::now();
                        match manager.add_snapshot(
                            &mut NoHooks,
                            &name,
                            &SnapshotInput::Commit(oid(&head)),
                        ) {
                            Ok(snapshot) => {
                                if started.elapsed() < REGISTRY_ACCESS_DEADLINE {
                                    failures.push(format!(
                                        "adding {name} took {:?}, inside the deadline: the \
                                         filter did not hold it",
                                        started.elapsed()
                                    ));
                                }
                                if let Err(error) = manager.remove_snapshot(&mut NoHooks, &snapshot)
                                {
                                    failures.push(format!("removing {name}: {error}"));
                                }
                            }
                            Err(error) => failures.push(format!("adding {name}: {error}")),
                        }
                    }
                    failures
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker thread"))
            .collect()
    });
    assert!(failures.is_empty(), "{failures:#?}");
}

/// T1 (PR11 review round 7's witness, `R7-CONC-1`): two processes, one in
/// the main checkout and one in a linked checkout, 500 add-and-remove cycles
/// each through the production funnels, and not one fails. Unpatched, round
/// 3 measured it red 10 of 10, 68 failed operations in 20,000 (the record's
/// §2.4). Fewer cycles on Windows, where each Git command costs more.
#[test]
fn two_coordinators_in_two_checkouts_of_one_repository_never_fail_on_each_others_registry_writes() {
    registry_cycles_across(
        "registry-two-processes",
        2,
        if cfg!(windows) { 150 } else { 500 },
    );
}

/// T3: T1's shape with three processes, one in the main checkout and two in
/// linked checkouts.
#[test]
fn three_coordinators_in_three_checkouts_of_one_repository_never_fail_on_each_others_registry_writes()
 {
    registry_cycles_across(
        "registry-three-processes",
        3,
        if cfg!(windows) { 100 } else { 340 },
    );
}

/// B13 (the record's §9.30): T1's and T3's wait restarts its bound at each
/// cycle line, so a child whose cycles together outlast the bound, none of
/// them near it, is read to its result. Eight cycle lines 400 ms apart, then
/// the result, take at least 3.2 s against a 2 s bound: the one deadline
/// [`line_from`] keeps from its call refuses that whatever the scheduling,
/// and this refuses it only if a line comes 2 s after the one before it, five
/// times its interval.
///
/// **The speaker starts only once the test's clock is read** (the record's
/// §9.33, B16-2): it waits for a start signal the test sends after `started`,
/// so none of its eight intervals falls before the measurement begins, however
/// long the test is descheduled after spawning it. That wait is bounded by
/// [`super::fixture::LINK_BOUND`], a containment and not the oracle.
#[test]
fn a_childs_result_is_read_through_cycles_whose_sum_outlasts_the_bound() {
    let (say, lines) = std::sync::mpsc::channel::<String>();
    let (go, told) = std::sync::mpsc::channel::<()>();
    let speaker = std::thread::spawn(move || {
        if told.recv_timeout(super::fixture::LINK_BOUND).is_err() {
            return;
        }
        for round in 1..=8 {
            std::thread::sleep(std::time::Duration::from_millis(400));
            if say.send(format!("B329_CYCLE 0 {round}")).is_err() {
                return;
            }
        }
        let _ = say.send("B329_RESULT 0 cycles=8 failures=0".to_owned());
    });
    let started = std::time::Instant::now();
    go.send(())
        .expect("the speaker is told to start once the clock is read");
    let result = result_through_cycles(
        &lines,
        0,
        8,
        Path::new(""),
        std::time::Duration::from_secs(2),
    );
    let took = started.elapsed();
    speaker.join().expect("the speaker");
    assert_eq!(result, "B329_RESULT 0 cycles=8 failures=0");
    assert!(
        took >= std::time::Duration::from_millis(3_200),
        "the cycles together outlasted the bound: {took:?}"
    );
}

/// B13 (the record's §9.30): a child that stops cycling is still caught, the
/// bound after the last cycle it reported, and its failure says how many that
/// was. Three cycle lines wait in the channel and its sender stays open, so
/// only the bound ends the wait, as it does for a child that hangs.
#[test]
#[should_panic(
    expected = "(timed out waiting on channel): process 0 reported 3 of its 10 cycles and then nothing for 100ms"
)]
fn a_child_that_stops_cycling_fails_naming_the_cycles_it_reported() {
    let (say, lines) = std::sync::mpsc::channel::<String>();
    for round in 1..=3 {
        say.send(format!("B329_CYCLE 0 {round}"))
            .expect("a cycle line");
    }
    let _result = result_through_cycles(
        &lines,
        0,
        10,
        Path::new(""),
        std::time::Duration::from_millis(100),
    );
    drop(say);
}

/// B13 (the record's §9.30): a result before the last cycle fails at once, so
/// a child is held to the cycles its test claims.
#[test]
#[should_panic(expected = "process 1 reported its result after 2 of 3 cycles")]
fn a_result_before_the_last_cycle_fails() {
    let (say, lines) = std::sync::mpsc::channel::<String>();
    for line in [
        "B329_CYCLE 1 1",
        "B329_CYCLE 1 2",
        "B329_RESULT 1 cycles=3 failures=0",
    ] {
        say.send(line.to_owned()).expect("a line");
    }
    let _result = result_through_cycles(
        &lines,
        1,
        3,
        Path::new(""),
        std::time::Duration::from_secs(2),
    );
}

/// B13 (the record's §9.30): a cycle line out of order fails at once, so the
/// wait reads at most one line per cycle.
#[test]
#[should_panic(expected = "process 1 said `B329_CYCLE 1 3` where cycle 2 of 10 was due")]
fn a_cycle_line_out_of_order_fails() {
    let (say, lines) = std::sync::mpsc::channel::<String>();
    for line in ["B329_CYCLE 1 1", "B329_CYCLE 1 3"] {
        say.send(line.to_owned()).expect("a line");
    }
    let _result = result_through_cycles(
        &lines,
        1,
        10,
        Path::new(""),
        std::time::Duration::from_secs(2),
    );
}

/// Claim 1, another process's write in flight, across two processes: a list
/// meets a registration another process is half way through writing, fails on
/// it, and — the writer told to finish only once the list has failed on it
/// (the `CONTENDED_ATTEMPTS` handshake) — passes on a later attempt. The list
/// waits to the production deadline (the record's §9.31, B14).
#[test]
fn a_list_passes_a_registration_another_process_finishes_writing() {
    let fixture = Fixture::created("registry-writer-in-flight");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let (child, lines, _admin, stderr) = torn_by_another_process(&fixture, "other-process");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let teller = {
        let (child, common) = (std::sync::Arc::clone(&child), common.clone());
        std::thread::spawn(move || {
            let seen = await_contended(&common, before);
            assert!(child.send("FINISH"), "the writer is told to finish");
            seen
        })
    };
    let records = fixture
        .manager
        .worktree_records()
        .expect("the list passes once the other process finishes");
    let seen = teller.join().expect("the teller");
    line_from(&lines, "B329_FINISHED", &stderr);
    assert!(
        seen > before,
        "the list failed on the write in flight first"
    );
    assert!(
        records
            .iter()
            .any(|record| record.path().ends_with("other-process-checkout")),
        "{records:?}"
    );
    child
        .wait_within(super::fixture::LINK_BOUND)
        .expect("the writer ends");
}

/// Claim 1, a registration nobody is writing, across two processes: the other
/// process leaves a whole registration Git cannot list and ends. A list over
/// it refuses at its deadline, never as Git state.
#[test]
fn a_list_over_a_registration_another_process_left_whole_and_unlistable_refuses() {
    let fixture = Fixture::created("registry-nobody-writes");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let (child, lines, admin, stderr) = torn_by_another_process(&fixture, "left-unlistable");
    assert!(child.send("WHOLE-UNLISTABLE"));
    line_from(&lines, "B329_WHOLE", &stderr);
    child
        .wait_within(super::fixture::LINK_BOUND)
        .expect("the other process ends");
    assert!(!admin.join("locked").exists(), "nobody is writing it");
    let message = registry_refusal(
        fixture.manager.worktree_records(),
        "a list over a whole registration Git cannot list",
    );
    assert!(message.contains("the last failed with"), "{message}");
}

/// `PR328-LINKED-CHILD-KILL-WAITS-WITHOUT-A-DEADLINE`: a `LinkedChild` whose
/// kill did not end the child — here `kill` itself refused by a seccomp policy,
/// standing for a child a tracer holds at its exit stop or one in
/// uninterruptible sleep — fails its test within its collection bound, saying
/// the child is still not collectable, instead of waiting for the child; and
/// its drop does the same rather than hang. The isolated caller runs under a
/// bound of its own, so a mutation that removes either bound fails here rather
/// than wedging the suite.
#[cfg(target_os = "linux")]
#[test]
fn a_linked_childs_kill_fails_its_test_within_its_bound_rather_than_wait_for_a_child_its_kill_did_not_end()
 {
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "workspace_manager::tests::linked_child_whose_kill_is_refused_child",
        &[],
        std::time::Duration::from_secs(90),
    );
    let after = |what: &str| {
        ended
            .stdout
            .split(&format!("the {what} ended after "))
            .nth(1)
            .and_then(|rest| rest.split(" ms").next())
            .and_then(|ms| ms.parse::<u64>().ok())
            .map(std::time::Duration::from_millis)
    };
    let (kill, drop) = (after("kill"), after("drop"));
    assert!(
        ended.status.is_some_and(|status| status.success()) && kill.is_some() && drop.is_some(),
        "the isolated caller ended and said when its kill and its drop did: {ended}"
    );
    let bound = super::fixture::COLLECT_BOUND * 3;
    assert!(
        kill.is_some_and(|took| took < bound)
            && drop.is_some_and(|took| took < bound)
            && ended.stdout.matches("still not collectable").count() == 2,
        "a kill that did not end its child must fail its test within its collection bound, and \
         so must the drop: {ended}"
    );
}

// -----------------------------------------------------------------------
// PR11 follow-up C (`48f2af7a:reviews/2026-10-02-pr11-follow-up-c-record.md`,
// §2.2, §4.2–§4.7, §5.2–§5.3, §6.11–§6.15); §9.31–§9.34 references below
// refer to the follow-up B record (`48f2af7a:reviews/2026-10-01-pr11-follow-up-b-record.md`).
// -----------------------------------------------------------------------

/// T-TAG, the manager's half: one incarnation renders one instance of a slot
/// in any manager, and another incarnation renders another, in the same
/// namespace; neither renders the untagged name.
#[test]
fn one_incarnation_renders_one_instance_of_a_slot_and_another_incarnation_another() {
    let fixture = Fixture::created("instance-rendering");
    let again = of_incarnation(&fixture, "inc-1");
    let successor = of_incarnation(&fixture, "inc-2");
    let slot = fixture.task("alpha", 1);
    assert_eq!(fixture.manager.slot_path(&slot), again.slot_path(&slot));
    assert_eq!(fixture.manager.intent_path(&slot), again.intent_path(&slot));
    assert_eq!(fixture.manager.instance_tag(), again.instance_tag());
    let ours = fixture.manager.slot_path(&slot);
    let theirs = successor.slot_path(&slot);
    assert_ne!(ours, theirs, "two incarnations share no instance path");
    assert_ne!(
        fixture.manager.intent_path(&slot),
        successor.intent_path(&slot),
        "nor an intent"
    );
    assert_eq!(
        ours.parent(),
        theirs.parent(),
        "both live in the slot's namespace"
    );
    for (manager, path) in [(&fixture.manager, &ours), (&successor, &theirs)] {
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some(format!("kalpha-g1_{}", manager.instance_tag().as_str()).as_str()),
            "an instance is the slot's component, `_` and the incarnation's tag"
        );
        assert!(is_instance_of(manager, &slot, path));
    }
    assert_ne!(
        ours,
        fixture.manager.execution_root().join(slot.relative()),
        "no incarnation renders the untagged name"
    );
}

/// The two-incarnation reclaim. The successor's walk meets the earlier
/// incarnation's instance through its intent and removes it — checkout,
/// registration and intent — and never verifies it as its own: until it adds
/// its own instance, its verification reads `NotRegistered`, which routes a
/// resume to the forced removal and a fresh add of its own.
#[test]
fn a_successors_reclaim_removes_an_earlier_incarnations_instance_and_never_verifies_it() {
    let fixture = Fixture::created("instance-two-incarnations");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let earlier = fixture.manager.slot_path(&slot);
    let earlier_admin = super::fixture::registration_of(&fixture.manager, &earlier);
    let successor = of_incarnation(&fixture, "inc-2");

    assert_eq!(
        successor
            .verify_worktree(
                &mut NoHooks,
                &slot,
                &Quiescence::AtBase(fixture.head.clone())
            )
            .expect("verify"),
        Err(VerifyFailure::NotRegistered),
        "the earlier incarnation's instance is not the successor's to verify"
    );
    assert_eq!(successor.intents().expect("intents"), vec![slot.clone()]);
    reclaim_slot(&successor, &slot).expect("the successor reclaims the slot");
    assert!(!earlier.exists(), "the earlier checkout is gone");
    assert!(!earlier_admin.exists(), "and its registration");
    assert!(
        !fixture.manager.intent_path(&slot).exists(),
        "and its intent"
    );
    assert!(successor.intents().expect("intents").is_empty());
    assert!(registered_instances_of(&successor, &slot).is_empty());

    successor
        .write_intent(&mut NoHooks, &slot)
        .expect("the successor's intent");
    let own = successor
        .add_worktree(&mut NoHooks, &slot, &fixture.head)
        .expect("the successor's own instance");
    assert_eq!(own, successor.slot_path(&slot));
    assert_eq!(
        successor
            .verify_worktree(
                &mut NoHooks,
                &slot,
                &Quiescence::AtBase(fixture.head.clone())
            )
            .expect("verify"),
        Ok(()),
        "and it verifies only its own"
    );
    assert_eq!(registered_instances_of(&successor, &slot), vec![own]);
}

/// §4.3's exclusion: this incarnation creates an instance only after its
/// intent, so an intentless instance at its own tag is none of its dead
/// instances. `intents()` does not report it and the final sweep leaves it,
/// so the finalizer's existing refusal of a torn registration no intent names
/// stands, and a checkout of its own keeps the root (T-FIN2).
#[test]
fn this_incarnations_own_instance_with_no_intent_is_not_discovered_and_keeps_the_root() {
    let fixture = Fixture::created("instance-own-intentless");
    let slot = fixture.task("alpha", 1);
    let path = fixture.manager.slot_path(&slot);
    late_add(&fixture, &path);
    let admin = super::fixture::registration_of(&fixture.manager, &path);
    assert!(fixture.manager.intents().expect("intents").is_empty());
    let removed = fixture
        .manager
        .remove_execution_root(&mut NoHooks)
        .expect("finalization's last step");
    assert!(
        !removed,
        "a checkout of this incarnation's own keeps the root"
    );
    assert!(path.is_dir() && admin.is_dir(), "and the sweep left it");
}

/// §6.11: `intents_pausing`, the form a walk that holds hooks takes, reads
/// the registry through them. The read meets a registration it cannot read,
/// waits through the hooks — which heal the store — and the attempt after
/// the wait finds the earlier instance its registration alone names. Nothing
/// sleeps on the calling thread.
///
/// Its read waits to the production deadline (the follow-up C record's §6.15,
/// the class of the follow-up B record's §9.31), so it asks for the wait after
/// its first failed attempt only if time remains when it reads its clock after
/// that attempt's veto and count. If the deadline has passed by then, wherever
/// the time went (the attempt, its veto, the count, or its thread descheduled),
/// it asks for no wait: it makes its final attempt, or refuses if the failed
/// attempt was already its final one (the follow-up B record's §9.32 and
/// §9.34).
#[test]
fn intents_pausing_reads_the_registry_through_the_hooks_it_is_handed() {
    let fixture = Fixture::created("pausing-intents");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = Slot::Staging { sequence: 4 };
    an_earlier_registration_only_instance(&fixture, &earlier, &slot);
    let mut hooks = HealsTheStoreAtAPause::over(plant_an_unreadable_registration(
        fixture.manager.common_git_dir(),
        "unreadable",
    ));
    let slept = super::fixture::slept_pauses();

    let intents = fixture
        .manager
        .intents_pausing(&mut hooks)
        .expect("the read is passed once the store is healed");

    assert_eq!(intents, vec![slot], "the slot its registration alone names");
    assert_eq!(
        hooks.healed_at,
        Some(1),
        "the read failed on the store and waited through the hooks"
    );
    assert_eq!(
        super::fixture::slept_pauses(),
        slept,
        "no wait of the read slept on the calling thread"
    );
}

/// §6.11: a reclaim's walk (`reclaim_intents`) enumerates through the hooks
/// it is handed, so its registry read waits through them, and the earlier
/// instance it finds is reclaimed.
///
/// Its walk's read waits to the production deadline (the follow-up C record's
/// §6.15, the class of the follow-up B record's §9.31), so it asks for the wait
/// after its first failed attempt only if time remains when it reads its clock
/// after that attempt's veto and count. If the deadline has passed by then,
/// wherever the time went (the attempt, its veto, the count, or its thread
/// descheduled), it asks for no wait: it makes its final attempt, or refuses if
/// the failed attempt was already its final one (the follow-up B record's §9.32
/// and §9.34).
#[test]
fn a_reclaims_walk_reads_the_registry_through_the_hooks_it_is_handed() {
    let fixture = Fixture::created("pausing-reclaim");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = Slot::Staging { sequence: 4 };
    an_earlier_registration_only_instance(&fixture, &earlier, &slot);
    let mut hooks = HealsTheStoreAtAPause::over(plant_an_unreadable_registration(
        fixture.manager.common_git_dir(),
        "unreadable",
    ));
    let slept = super::fixture::slept_pauses();

    let reclaimed = fixture
        .manager
        .reclaim_intents(&mut hooks)
        .expect("the reclaim is passed once the store is healed");

    assert_eq!(reclaimed.slots, vec![slot.clone()]);
    assert_eq!(
        hooks.healed_at,
        Some(1),
        "the walk's read failed on the store and waited through the hooks"
    );
    assert_eq!(super::fixture::slept_pauses(), slept, "nothing slept");
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
}

/// §6.11: terminal finalization's final sweep reads the registry through the
/// hooks it is handed. Its read meets a registration it cannot read, waits
/// through the hooks, and then removes the earlier instance it found.
///
/// The sweep's read waits to the production deadline (the follow-up C record's
/// §6.15, the class of the follow-up B record's §9.31), so it asks for the wait
/// after its first failed attempt only if time remains when it reads its clock
/// after that attempt's veto and count. If the deadline has passed by then,
/// wherever the time went (the attempt, its veto, the count, or its thread
/// descheduled), it asks for no wait: it makes its final attempt, or refuses if
/// the failed attempt was already its final one (the follow-up B record's §9.32
/// and §9.34).
#[test]
fn the_final_sweeps_registry_read_waits_through_the_hooks_it_is_handed() {
    let fixture = Fixture::created("pausing-sweep-read");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.task("alpha", 1);
    late_add(&fixture, &earlier.slot_path(&slot));
    let mut hooks = HealsTheStoreAtAPause::over(plant_an_unreadable_registration(
        fixture.manager.common_git_dir(),
        "unreadable",
    ));
    let slept = super::fixture::slept_pauses();

    fixture
        .manager
        .remove_execution_root(&mut hooks)
        .expect("the finalization's last step is passed once the store is healed");

    assert_eq!(
        hooks.healed_at,
        Some(1),
        "the sweep's read failed on the store and waited through the hooks"
    );
    assert_eq!(super::fixture::slept_pauses(), slept, "nothing slept");
    assert!(instance_directories_of(&fixture.manager, &slot).is_empty());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
}

/// §6.11: each removal the final sweep makes waits through the hooks it is
/// handed. The unreadable registration is planted just before the removal's
/// own access, the third of the call (the gate's list, the sweep's read, the
/// removal), so only the removal's scan meets it.
///
/// The removal's scan waits to the production deadline (the follow-up C
/// record's §6.15, the class of the follow-up B record's §9.31), so it asks for
/// the wait after its first failed attempt only if time remains when it reads
/// its clock after that attempt's veto and count. If the deadline has passed by
/// then, wherever the time went (the attempt, its veto, the count, or its
/// thread descheduled), it asks for no wait: it makes its final attempt, or
/// refuses if the failed attempt was already its final one (the follow-up B
/// record's §9.32 and §9.34).
#[test]
fn the_final_sweeps_removal_waits_through_the_hooks_it_is_handed() {
    let fixture = Fixture::created("pausing-sweep-removal");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let earlier = of_incarnation(&fixture, "inc-0");
    let slot = fixture.task("alpha", 1);
    late_add(&fixture, &earlier.slot_path(&slot));
    let admin = fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join("unreadable");
    let _planting = super::fixture::before_registry_access(
        3,
        Box::new(|common_git_dir: &Path| {
            plant_an_unreadable_registration(common_git_dir, "unreadable");
        }),
    );
    let mut hooks = HealsTheStoreAtAPause::over(admin.clone());
    let slept = super::fixture::slept_pauses();

    fixture
        .manager
        .remove_execution_root(&mut hooks)
        .expect("the removal is passed once the store is healed");

    assert_eq!(
        hooks.healed_at,
        Some(1),
        "the removal's scan failed on the store and waited through the hooks"
    );
    assert!(
        !admin.exists(),
        "the planted registration was met and healed"
    );
    assert_eq!(super::fixture::slept_pauses(), slept, "nothing slept");
    assert!(instance_directories_of(&fixture.manager, &slot).is_empty());
    assert!(registered_instances_of(&fixture.manager, &slot).is_empty());
}

/// The switch set (§2.2, §5.2, §5.3), pinned in both builders: every Git
/// child the manager starts carries the nine command-scope switches and the
/// four bindings, with the replacement pair, before its own arguments.
#[test]
fn both_builders_carry_the_engine_switch_set_and_its_bindings() {
    let fixture = Fixture::created("switch-set");
    for switch in [
        "maintenance.auto=false",
        "gc.auto=0",
        "gc.autoDetach=false",
        "maintenance.autoDetach=false",
        "rerere.enabled=false",
        "worktree.useRelativePaths=false",
        "core.fsync=committed,reference",
        "core.unsetEnvVars=PERL5LIB",
        "fetch.bundleURI=",
    ] {
        assert!(
            ENGINE_GIT_SWITCHES
                .chunks(2)
                .any(|pair| pair == ["-c", switch]),
            "the switch set names `-c {switch}`"
        );
    }
    let builders = [
        (
            "WorkspaceManager::command",
            fixture
                .manager
                .command(&fixture.base, &[OsString::from("status")]),
        ),
        (
            "read_only_git",
            read_only_command(ReadAt::Base, &fixture.base, &["status"]),
        ),
    ];
    for (builder, command) in &builders {
        let args: Vec<&OsStr> = command.get_args().collect();
        let own = args
            .iter()
            .position(|arg| *arg == OsStr::new("status"))
            .expect("the command's own argument");
        for pair in ENGINE_GIT_SWITCHES.chunks(2) {
            let at = args
                .windows(2)
                .position(|window| {
                    window
                        .iter()
                        .zip(pair)
                        .all(|(arg, switch)| *arg == OsStr::new(switch))
                })
                .unwrap_or_else(|| panic!("{builder} does not carry {pair:?}: {args:?}"));
            assert!(at < own, "{builder}'s {pair:?} comes before the subcommand");
        }
        let envs: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
        for (key, value) in ENGINE_GIT_ENVIRONMENT
            .iter()
            .chain([&NO_REPLACEMENT_OBJECTS])
        {
            assert!(
                envs.contains(&(OsStr::new(key), Some(OsStr::new(value)))),
                "{builder} binds {key}={value}: {envs:?}"
            );
        }
    }
    assert_eq!(
        ENGINE_GIT_ENVIRONMENT,
        [
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_TEST_FSYNC", "1"),
        ]
    );
}

/// Whether a command with these changes to its environment goes without the
/// variables by which Git for Windows starts a program the environment names.
fn goes_without_program_variables(envs: &[(&OsStr, Option<&OsStr>)]) -> bool {
    ["GIT_ASK_YESNO", "GIT_STRACE_COMMANDS"]
        .iter()
        .all(|name| envs.contains(&(OsStr::new(name), None)))
}

/// The manager's own commands, at the managed base and in a slot.
#[test]
fn a_command_of_the_manager_goes_without_the_variables_that_name_a_program() {
    let fixture = Fixture::created("program-variables");
    let slot = fixture.add_task(&mut NoHooks, "alpha", 1);
    let checkout = fixture.manager.slot_path(&slot);
    for cwd in [fixture.manager.base(), checkout.as_path()] {
        let command = fixture.manager.command(cwd, &[OsString::from("status")]);
        let envs: Vec<_> = command.get_envs().collect();
        assert!(goes_without_program_variables(&envs), "{envs:?}");
    }
}

/// The manager's reads, at the managed base and in a work tree.
#[test]
fn a_read_of_the_manager_goes_without_the_variables_that_name_a_program() {
    let fixture = Fixture::created("program-variables-read");
    let base = fixture.manager.base();
    for at in [ReadAt::Base, ReadAt::WorkTree { checkout: base }] {
        let command = read_only_command(at, base, &["status"]);
        let envs: Vec<_> = command.get_envs().collect();
        assert!(goes_without_program_variables(&envs), "{envs:?}");
    }
}

/// `ENGINE-GIT-WRITES-NOT-DURABLE`: an engine command syncs the object it
/// writes, and the ref it creates, before it returns. Git names every sync it
/// makes in its event trace, as an event of the category `fsync`, and a command
/// that syncs nothing has no such event. So each trace here holds one only if
/// that write was synced: neither is under Git's own default, except the object
/// under Git for Windows.
///
/// No setting of the user decides it. The object is a commit: Git writes one
/// loose, where a low `core.bigFileThreshold` packs a blob, and a pack is synced
/// by default. Its message names the fixture, so no object store holds it
/// already, and it is looked for where Git puts objects, which
/// `GIT_OBJECT_DIRECTORY` can move. `core.fsyncObjectFiles`, which syncs a loose
/// object whatever `core.fsync` names, is off. The child inherits no trace
/// variable, and the two text traces that a `trace2.*` setting can also turn on
/// are off: each could name the same descriptor and mix other lines into this
/// trace. The events' other fields differ between Git versions and platforms,
/// and nothing here reads them or prints the trace.
#[test]
fn an_engine_command_syncs_the_object_and_the_ref_it_writes() {
    let fixture = Fixture::created("engine-sync");
    // Git writes an event trace only to an absolute path, and a relative
    // `TMPDIR` gives the fixture a relative root.
    let root = std::path::absolute(&fixture.root).expect("the scratch root as an absolute path");
    let writes: [(&str, Vec<OsString>); 2] = [
        (
            "commit",
            vec![
                "-c".into(),
                "core.fsyncObjectFiles=false".into(),
                "commit-tree".into(),
                "-m".into(),
                format!("the commit of {}", root.display()).into(),
                format!("{}^{{tree}}", fixture.head).into(),
            ],
        ),
        (
            "ref",
            vec![
                "update-ref".into(),
                "refs/heads/engine-sync".into(),
                fixture.head.clone().into(),
            ],
        ),
    ];
    for (written, args) in writes {
        let trace = root.join(format!("{written}.trace"));
        let mut command = fixture.manager.command(&fixture.base, &args);
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_TRACE")
            {
                command.env_remove(&name);
            }
        }
        command
            .env("GIT_TRACE2", "0")
            .env("GIT_TRACE2_PERF", "0")
            .env("GIT_TRACE2_EVENT", &trace);
        let output = crate::agent::proc::test_support::run_with_timeout(
            command,
            "",
            std::time::Duration::from_secs(60),
        )
        .expect("the engine's command runs");
        assert_eq!(output.code, Some(0), "the new {written}: {output:?}");
        if written == "commit" {
            let (directory, file) = output.stdout.trim().split_at(2);
            let objects = object_directory(&fixture.base).expect("the object directory");
            let object = objects.join(directory).join(file);
            assert!(object.is_file(), "the new commit is loose: {object:?}");
        }
        let events = std::fs::read(&trace).expect("the event trace");
        let synced = String::from_utf8_lossy(&events).lines().any(|line| {
            let event: serde_json::Value =
                serde_json::from_str(line).expect("each line of the trace is one JSON event");
            event["category"] == "fsync"
        });
        assert!(
            synced,
            "the command returned with the new {written} not synced: its trace has no `fsync` event"
        );
    }
}

/// FUC-D5-WINPATHBYTES: Git for Windows refuses a `$GIT_DIR` longer than
/// `PATH_MAX - 40`, 220, by `strlen`, so the add's budget is counted in UTF-8
/// bytes of the path as Git for Windows renders it — no verbatim prefix, `/`
/// separators — and not in characters. Pinned on every platform over the
/// rendering; the native add is the Windows test
/// `staging_and_scrub::a_git_dir_over_the_byte_budget_is_refused_before_any_registry_access_on_windows`.
#[test]
fn the_windows_git_dir_budget_counts_utf8_bytes_of_the_path_git_for_windows_is_handed() {
    use crate::runner::host::GitdirRule;
    let checkout = |ascii: usize, accented: usize| {
        PathBuf::from(format!(
            "C:{}{}",
            "a".repeat(ascii - 2),
            "\u{e9}".repeat(accented)
        ))
    };
    let refused = |path: &Path| match refuse_git_dir_over_budget(path, GitdirRule::Windows) {
        Ok(()) => None,
        Err(UpstrokeError::Refused { message }) => Some(message),
        Err(other) => panic!("not the budget's refusal: {other}"),
    };
    // `<checkout>/.git`: 215 ASCII characters and `/.git` are 220 bytes.
    assert_eq!(
        refused(&checkout(215, 0)),
        None,
        "220 bytes is within the budget"
    );
    let over = refused(&checkout(216, 0)).expect("221 bytes is over it");
    assert!(
        over.contains("221 bytes") && over.contains("220"),
        "the refusal names the length and the budget: {over}"
    );
    // The record's boundary case: 217 ASCII characters and two `é` make 219
    // characters and 221 bytes, which a character count would admit.
    let accented = checkout(212, 2);
    let git_dir = accented.join(".git");
    let text = git_dir.to_str().expect("UTF-8");
    assert_eq!(text.chars().count(), 219);
    assert_eq!(text.len(), 221);
    let message = refused(&accented).expect("219 characters, 221 bytes, is over the budget");
    assert!(message.contains("221 bytes"), "{message}");
    assert_eq!(
        refused(&checkout(211, 2)),
        None,
        "218 characters and 220 bytes is within it"
    );
    // The verbatim prefix is not Git's spelling, so it is not counted.
    let verbatim = PathBuf::from(format!(r"\\?\C:{}", "a".repeat(213)));
    assert_eq!(
        refused(&verbatim),
        None,
        "220 bytes once the prefix is dropped"
    );
    let verbatim = PathBuf::from(format!(r"\\?\C:{}", "a".repeat(214)));
    assert!(
        refused(&verbatim).is_some(),
        "221 bytes once the prefix is dropped"
    );
}
