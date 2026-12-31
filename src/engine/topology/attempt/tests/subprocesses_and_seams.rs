#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::engine::topology::scaffold::kill_child_environment;
use crate::topology::effects::Injection;

pub(super) fn run_attempt_kill_child() {
    let (dir, which) = kill_child_environment();
    let mut run = Run::started("killattempt");
    run.hand_off(&dir);
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");

    if which == "in_attempt" {
        run.arm(STAGE, HookPhase::Before, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`in_attempt`: the capture returned past the kill armed before the stage");
    }

    if which == "retry" {
        let tree = retained_tree(&dispatched.worktree);
        run.retain(ALPHA, GENERATION, 1);
        let mut reservations = Reservations::new();
        let RetryOutcome::Start(authorized) =
            settle_retry(&mut run, &mut reservations, &dispatched, &tree)
        else {
            panic!("the retained worktree of this prefix verifies");
        };
        let retry = authorized_plan(&run, &authorized);
        run.arm(STAGE, HookPhase::Before, Injection::Kill);
        context!(run, process)
            .start(dispatched.site(), &retry)
            .expect("the retry starts");
        reservations
            .convert(ALPHA, ReservationKind::Retry)
            .expect("converted at `attempt_started(retry)`");
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`retry`: the retry's capture returned past the kill armed before the stage");
    }

    agent_edits(&dispatched.worktree);
    if which == "after_capture" {
        run.arm(WRITE_TREE, HookPhase::After, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`after_capture`: the capture returned past the kill armed after the write-tree");
    }
    if which == "after_stage" {
        run.arm(STAGE, HookPhase::After, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!("`after_stage`: the capture returned past the kill armed after the stage");
    }
    if which == "before_write_tree" {
        run.arm(WRITE_TREE, HookPhase::Before, Injection::Kill);
        let _ = context!(run, process).capture(dispatched.site());
        panic!(
            "`before_write_tree`: the capture returned past the kill armed before the write-tree"
        );
    }

    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    match which.as_str() {
        "after_snapshot_commit" => run.arm(SNAPSHOT_COMMIT, HookPhase::After, Injection::Kill),
        "id_unread" => run.arm_point(
            SNAPSHOT_COMMIT,
            SubEffectPoint::IdUnread,
            InjectionMode::Kill,
        ),
        "after_snapshot_intent" => run.arm(SNAPSHOT_INTENT, HookPhase::After, Injection::Kill),
        "before_snapshot_add" => run.arm(SNAPSHOT_ADD, HookPhase::Before, Injection::Kill),
        "after_snapshot_add" => run.arm(SNAPSHOT_ADD, HookPhase::After, Injection::Kill),
        other => panic!("unknown site `{other}`"),
    }
    let review_inputs = run.review_inputs();
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &review_inputs.diff,
            crate::ir::TaskKind::Implement,
        )
        .expect("the scaffold's adapter parses its own worker output");
    let _ = context!(run, process).judge(
        dispatched.site(),
        &plan,
        Judging {
            run: &started,
            capture: &capture,
            assessed: &assessed,
        },
        &review_inputs,
        &|pass| crate::review::ReviewInvocations {
            pass: started.identities.review_pass(pass, 0),
            reask: started.identities.review_reask(pass, 0),
        },
    );
    panic!("`{which}`: the assessment and judgement returned past the kill armed for the snapshot");
}

pub(super) fn run_kill_after_the_snapshot_intent_before_its_worktree_is_reclaimed_by_the_settlement()
 {
    for site in ["after_snapshot_intent", "before_snapshot_add"] {
        let (_handoff, mut run) = kill_child_and_adopt_in_a_scratch_tree(CHILD, site);
        let dispatched = adopted_generation(&run);
        let mut process = Process::new();

        let snapshots: Vec<crate::workspace_manager::Slot> = run
            .fixture
            .manager
            .intents()
            .expect("intents")
            .into_iter()
            .filter(|slot| matches!(slot, crate::workspace_manager::Slot::Snapshot { .. }))
            .collect();
        assert_eq!(
            snapshots.len(),
            1,
            "{site}: the synced snapshot intent survives: {snapshots:?}"
        );
        let path = run.fixture.manager.slot_path(&snapshots[0]);
        assert!(
            !path.exists(),
            "{site}: and no snapshot worktree was added for it"
        );
        assert!(
            !run.fixture
                .manager
                .worktree_records()
                .expect("worktree records")
                .iter()
                .any(|record| record
                    .path()
                    .starts_with(run.fixture.manager.execution_root().join("snapshots"))),
            "{site}: nor registered"
        );
        let orphans = unreachable_ephemeral_commits(&run.fixture.base);
        assert_eq!(
            orphans.len(),
            1,
            "{site}: the ephemeral commit written before the intent is unreferenced: {orphans:?}"
        );
        assert!(
            dispatched.worktree.is_dir() && registered_with_git(&run, &dispatched.worktree),
            "{site}: the task worktree stands, registered with Git"
        );

        context!(run, process)
            .settle_interrupted(
                &dispatched,
                crate::topology::events::AttemptNumber(1),
                AttemptOutcome::Interrupted,
            )
            .expect("settle");

        assert!(
            run.fixture.manager.intents().expect("intents").is_empty(),
            "{site}: the snapshot intent naming no worktree was reclaimed, with the task's"
        );
        assert!(
            !dispatched.worktree.exists() && !registered_with_git(&run, &dispatched.worktree),
            "{site}: the task worktree is scrubbed with force and its Git registration is gone"
        );
        assert_eq!(
            unreachable_ephemeral_commits(&run.fixture.base),
            orphans,
            "{site}: the ephemeral commit is left to Git"
        );
        assert_eq!(
            run.emitter.durable_kinds().last().copied(),
            Some("attempt_interrupted"),
            "{site}: the settlement appends the interruption"
        );
        assert_eq!(run.task_state(ALPHA), TaskState::Pending, "{site}");
        run.replay_twice_equal();
    }
}

pub(super) fn run_halt_cancels_in_flight_attempt() {
    let mut run = Run::started("halt");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();

    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("start");

    let reviewer = started.identities.review_pass(0, 0);
    process
        .ledger
        .register_slotted(
            &reviewer,
            SlotPair {
                agent: "claude-code".to_owned(),
                pool: Some("scaffold-pool".to_owned()),
            },
            &Standing::of(run.emitter.fold(), &reviewer),
        )
        .expect("the pair its role takes");
    assert!(!process.balances(), "the run is genuinely in flight");
    assert_eq!(process.ledger.running(), vec![reviewer.render()]);
    assert!(process.ledger.slots().holds(&reviewer));

    let cancelled = context!(run, process)
        .cancel_in_flight(&dispatched, crate::topology::events::AttemptNumber(1))
        .expect("halt");

    assert_eq!(cancelled, 1, "the in-flight invocation was cancelled");
    assert!(
        process.balances(),
        "and the ledger balances, its slot table included: slots={:?} running={:?}",
        process.ledger.slots().is_empty(),
        process.ledger.running()
    );

    let events = run.emitter.durable_events();
    let crate::topology::events::TopologyEventBody::AttemptInterrupted { data } =
        &events.last().expect("a terminal").body
    else {
        panic!("a halt appends the same terminal an interruption does");
    };
    assert!(data.detail.contains("halted"), "{}", data.detail);
    assert_eq!(
        run.emitter.generation_class(ALPHA, GENERATION),
        GenerationClass::Closed
    );
    assert_eq!(run.task_state(ALPHA), TaskState::Pending);
    assert!(
        !dispatched.worktree.exists(),
        "and the residue is discarded, the same way an interruption discards it"
    );
}

pub(super) fn run_the_registration_notes_keep_an_invocation_whose_process_is_unresolved() {
    const SOURCE: &str = include_str!("../judge.rs");
    const ANCHOR: &str = "pub fn execute(";

    let before = SOURCE
        .split_once(ANCHOR)
        .unwrap_or_else(|| panic!("attempt/judge.rs carries no {ANCHOR:?}"))
        .0;
    let before = before.rsplit_once('\n').map_or("", |(head, _)| head);
    let execute = before
        .lines()
        .rev()
        .take_while(|line| {
            let t = line.trim_start();
            t.starts_with("///") || t.starts_with("//")
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| {
            let t = line.trim_start();
            t.strip_prefix("///")
                .or_else(|| t.strip_prefix("//"))
                .unwrap_or(t)
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for pin in [
        "failed with its process unresolved, which keeps the registration running and its pair \
         held until this process exits",
        "settles nothing: `InvocationLedger::end` keeps the registration running and its pair held \
         until this process exits",
    ] {
        assert!(
            execute.contains(pin),
            "the registration protocol must state that an unresolved invocation is kept; looked \
             for {pin:?} in:\n{execute}"
        );
    }
    for retired in [
        "end it completed or cancelled: the ending releases the pair",
        "both of its answers settle",
    ] {
        assert!(
            !execute.contains(retired),
            "the retired promise that every Runner outcome settles the registration must not come \
             back — `InvocationLedger::end` keeps an unresolved invocation; found {retired:?} \
             in:\n{execute}"
        );
    }
}

#[cfg(unix)]
const SEAM_ROOT: &str = "UPSTROKE_REVIEW_SEAM_ROOT";
#[cfg(unix)]
const SEAM_ROW: &str = "UPSTROKE_REVIEW_SEAM_ROW";

#[cfg(unix)]
pub(super) fn run_the_review_input_seams_methods_read_a_slot_as_a_slot_and_the_checkout_as_the_checkout()
 {
    let tree = crate::workspace_manager::fixture::scratch("review-seam-d1");
    let root = tree.path();
    let enclosing = root.join("A");
    let work = enclosing.join("work");
    let selected = root.join("B.git");
    let identity = [
        "-c",
        "user.name=upstroke tests",
        "-c",
        "user.email=tests@upstroke.local",
    ];
    write_file(&enclosing.join("README.md"), b"A\n");
    write_file(&work.join("shared.txt"), b"base\n");
    git(&enclosing, &["init", "-q", "-b", "main"]);
    git(&enclosing, &["add", "-A"]);
    git(
        &enclosing,
        &[&identity[..], &["commit", "-q", "-m", "A"]].concat(),
    );
    write_file(&work.join("shared.txt"), b"user-staged\n");
    git(&enclosing, &["add", "work/shared.txt"]);
    write_file(&work.join("shared.txt"), b"base\n");
    let selection = |command: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            std::ffi::OsStr::new("--git-dir"),
            selected.as_os_str(),
            std::ffi::OsStr::new("--work-tree"),
            work.as_os_str(),
        ];
        args.extend(identity.iter().map(std::ffi::OsStr::new));
        args.extend(command.iter().map(std::ffi::OsStr::new));
        crate::workspace_manager::fixture::git_os(&work, &args)
    };
    selection(&["init", "-q", "-b", "main"]);
    selection(&["add", "shared.txt"]);
    selection(&["commit", "-q", "-m", "B: initial"]);
    crate::workspace_manager::fixture::create_dir(&root.join("private"));
    let enclosing_index = std::fs::read(enclosing.join(".git").join("index")).expect("A's index");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::attempt::tests::review_seam_rows_helper",
        &[
            ("GIT_DIR", selected.as_os_str()),
            ("GIT_WORK_TREE", work.as_os_str()),
            (SEAM_ROOT, root.as_os_str()),
            (SEAM_ROW, std::ffi::OsStr::new("slot and checkout")),
        ],
        std::time::Duration::from_secs(180),
    );
    let mut failures: Vec<String> = Vec::new();
    if !(ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed")) {
        failures.push(format!(
            "the slot and checkout rows under D1's names: {ended}"
        ));
    }
    if std::fs::read(enclosing.join(".git").join("index")).expect("A's index") != enclosing_index {
        failures.push("the enclosing repository's index was written".to_owned());
    }

    let run = Run::started("review-seam-driver");
    let base = run.fixture.base.clone();
    let base_index = std::fs::read(base.join(".git").join("index")).expect("the run's index");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::attempt::tests::review_seam_rows_helper",
        &[
            ("GIT_DIR", base.join(".git").as_os_str()),
            ("GIT_WORK_TREE", base.as_os_str()),
            (SEAM_ROOT, run.fixture.root.as_os_str()),
            (SEAM_ROW, std::ffi::OsStr::new("driver")),
        ],
        std::time::Duration::from_secs(180),
    );
    if !(ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed")) {
        failures.push(format!(
            "the driver row under the run's own selected names: {ended}"
        ));
    }
    match std::fs::read(base.join(".git").join("index")) {
        Ok(bytes) if bytes != base_index => {
            failures.push("the started checkout's index was written".to_owned());
        }
        Ok(_) => {}
        Err(error) => failures.push(format!(
            "the started checkout's index is unreadable after the driver row: {error}"
        )),
    }
    drop(run);
    assert!(
        failures.is_empty(),
        "{} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(unix)]
pub(super) fn run_review_seam_rows_helper() {
    let Some(root) = std::env::var_os(SEAM_ROOT).map(PathBuf::from) else {
        return;
    };
    let row = std::env::var(SEAM_ROW).expect("the row");
    if row == "driver" {
        let mut run = Run::adopt(root);
        let dispatched = run.dispatch(ALPHA, 0);
        let plan = run.attempt_plan(ALPHA, 1);
        let mut process = Process::new();
        let started = context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");
        agent_edits(&dispatched.worktree);
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("capture");
        let review_inputs = run.review_inputs();
        let assessed = context!(run, process)
            .assess(
                dispatched.site(),
                &plan,
                &started,
                &capture,
                &review_inputs.diff,
                crate::ir::TaskKind::Implement,
            )
            .expect("the driver's review-input check in the slot runs");
        assert!(
            assessed.failure.is_none(),
            "the driver's assessment finds no review-input failure: {:?}",
            assessed.failure
        );
        #[expect(
            clippy::mem_forget,
            reason = "parent test inspects the scratch tree after this child exits"
        )]
        std::mem::forget(run);
        return;
    }
    let work = root.join("A").join("work");
    let selected_index = root.join("B.git").join("index");
    let head = git(&work, &["rev-parse", "HEAD"]);
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &work,
        &root.join("private"),
        crate::workspace_manager::fixture::RUN_ID,
        "inc-seam",
    )
    .expect("derive under D1's names");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let slot = crate::workspace_manager::Slot::Task {
        key: "seam".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut NoHooks, &slot)
        .expect("the slot's intent");
    let path = manager
        .add_worktree(&mut NoHooks, &slot, &head)
        .expect("a slot made from the base");
    let before = std::fs::read(&selected_index).expect("B.git's index");
    agent_edits(&path);
    manager
        .candidate_stage(&mut NoHooks, &slot, &[])
        .expect("the capture stages");
    let tree = manager
        .candidate_write_tree(&mut NoHooks, &slot)
        .expect("the capture writes its tree");
    let policy = crate::engine::attempt::LegacyReviewInputPolicy;
    let mut failures: Vec<String> = Vec::new();
    let in_slot = policy.problem_in_work_tree(&path, manager.base(), &tree);
    if !matches!(in_slot, Ok(None)) {
        failures.push(format!(
            "the slot row: the seam reads a slot as {in_slot:?}"
        ));
    }
    if std::fs::read(&selected_index).expect("B.git's index") != before {
        failures.push("the slot row: the slot's work wrote B.git's index".to_owned());
    }
    write_file(
        &work.join("shared.txt"),
        b"edited at the started checkout\n",
    );
    let captured = crate::workspace::Workspace::open(&work)
        .and_then(|checkout| checkout.capture_candidate())
        .expect("a capture at the started checkout");
    let at_checkout = policy.problem(&work, &captured.tree_oid);
    if !matches!(at_checkout, Ok(None)) {
        failures.push(format!(
            "the checkout row: the seam reads the started checkout as {at_checkout:?}"
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
