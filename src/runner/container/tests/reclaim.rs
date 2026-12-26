#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_reclaimer_arriving_after_another_killed_the_container_converges() {
    let fixture = Fixture::new("second-reclaimer", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    assert!(view_path.is_dir() && launched.intent_path.exists());

    let docker_like = DockerLikeStop::new(&fixture.runtime);

    stop_container(
        &mut hooks,
        ContainerSite::Stop,
        &docker_like,
        &name,
        StopMode::Kill,
    )
    .expect("A killed it");
    assert_eq!(
        fixture.runtime.container(name.as_str()).map(|c| c.state),
        Some(Liveness::Exited),
        "A really did settle the container before crashing"
    );

    reclaim(
        &mut hooks,
        &docker_like,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect("B converges on a container A already killed");

    let answers = docker_like.raw_answers();
    assert!(
        answers
            .iter()
            .any(|answer| answer.contains("is not running")),
        "the daemon's already-stopped answer was never produced: {answers:#?}"
    );
    assert_eq!(
        answers.len(),
        2,
        "one kill from A, one from B: {answers:#?}"
    );

    assert!(!view_path.exists(), "B stopped before pruning the view");
    assert!(
        !launched.intent_path.exists(),
        "B stopped before removing the intent"
    );
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn two_reclaimers_racing_one_container_converge() {
    let fixture = Fixture::new("racing", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    let docker_like = DockerLikeStop::new(&fixture.runtime);
    let gate = std::sync::Barrier::new(2);
    let view = &fixture.view;
    let root = &fixture.root;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            handles.push(scope.spawn(|| {
                let mut hooks = NoHooks;
                gate.wait();
                reclaim(
                    &mut hooks,
                    &docker_like,
                    view,
                    root,
                    &name,
                    Some(&view_path),
                )
            }));
        }
        for (index, handle) in handles.into_iter().enumerate() {
            handle
                .join()
                .expect("the reclaimer did not panic")
                .unwrap_or_else(|error| panic!("reclaimer {index} did not converge: {error}"));
        }
    });

    assert_eq!(docker_like.raw_answers().len(), 2, "both reclaimers ran");
    assert!(!view_path.exists());
    assert!(!launched.intent_path.exists());
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn a_container_that_cannot_be_observed_terminated_refuses() {
    let fixture = Fixture::new("unobservable", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    fixture.runtime.seed_container(
        name.as_str(),
        fixture.plan.intent.labels(&fixture.root),
        IMAGE_ID,
        IMAGE_ID,
        Liveness::Running,
    );
    let error = observe_terminated(&NeverTerminates(&fixture.runtime), &name)
        .expect_err("it cannot be observed terminated");
    let message = error.to_string();
    assert!(
        message.contains("cannot be observed terminated"),
        "{message}"
    );
    assert!(message.contains("blocks admission"), "{message}");
    assert_eq!(
        fixture
            .trace
            .ops()
            .iter()
            .filter(|op| **op == RuntimeOp::Observe)
            .count(),
        TERMINATION_OBSERVATIONS,
        "the bound is the bound, not one observation"
    );
}

#[test]
fn a_failed_operation_and_an_unreachable_one_are_different_answers() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);

    assert!(runtime.image_by_id(IMAGE_ID).expect("reachable").is_some());

    runtime.set_failing(RuntimeOp::InspectImageById);
    let failed = runtime.image_by_id(IMAGE_ID).expect_err("armed failing");
    assert!(!failed.is_unreachable(), "{failed}");
    assert_eq!(failed.operation(), RuntimeOp::InspectImageById);
    assert!(failed.to_string().contains("refused"), "{failed}");

    runtime.set_unreachable(RuntimeOp::InspectImageById);
    let unreachable = runtime
        .image_by_id(IMAGE_ID)
        .expect_err("armed unreachable");
    assert!(unreachable.is_unreachable(), "{unreachable}");
    assert!(
        unreachable.to_string().contains("cannot be reached"),
        "{unreachable}"
    );

    runtime.set_reachable(RuntimeOp::InspectImageById);
    let still_failing = runtime.image_by_id(IMAGE_ID).expect_err("still failing");
    assert!(
        !still_failing.is_unreachable(),
        "reachability and failure are independent arms, so clearing one must not \
         clear the other: {still_failing}"
    );

    let kinds: BTreeSet<bool> = [failed.is_unreachable(), unreachable.is_unreachable()]
        .into_iter()
        .collect();
    assert_eq!(kinds.len(), 2);
}

#[test]
fn a_containers_exit_status_and_streams_come_back_through_the_seam() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.seed_container(
        "upstroke-a-b-c-d",
        BTreeMap::new(),
        IMAGE_ID,
        IMAGE_ID,
        Liveness::Running,
    );
    let mut seen = BTreeSet::new();
    for code in [Some(0), Some(17), None] {
        runtime.set_execution(
            "upstroke-a-b-c-d",
            ContainerExecution {
                exit_code: code,
                stdout: b"out".to_vec(),
                stderr: b"err".to_vec(),
                output_limited: false,
            },
        );
        let collected = runtime.collect("upstroke-a-b-c-d").expect("collected");
        assert_eq!(collected.exit_code, code);
        assert_eq!(collected.stdout, b"out");
        assert_eq!(collected.stderr, b"err");
        seen.insert(collected.exit_code);
    }
    assert_eq!(
        seen.len(),
        3,
        "signalled, zero and non-zero are three states"
    );

    runtime.set_container_state("upstroke-a-b-c-d", Liveness::Exited);
    assert_eq!(
        runtime
            .observe("upstroke-a-b-c-d", QuestionBound::Runtime)
            .expect("observed"),
        Liveness::Exited
    );
    assert!(!Liveness::Running.is_terminated());
    assert!(Liveness::Exited.is_terminated());
    assert!(
        Liveness::Gone.is_terminated(),
        "reclaim waits for exited OR removed; collapsing them makes two \
         concurrent reclaimers block each other"
    );
    assert_eq!(
        runtime
            .observe("never-existed", QuestionBound::Runtime)
            .expect("observed"),
        Liveness::Gone
    );
}

#[test]
fn the_docker_gate_refuses_an_uncounted_test_and_names_what_is_absent() {
    let reason = absent_reason();
    assert!(reason.contains(super::super::DOCKER_PROGRAM), "{reason}");
    assert!(reason.contains("daemon"), "{reason}");

    let unlisted = ["a", "test", "nobody", "listed"].join("_");
    let refused = std::panic::catch_unwind(|| docker_gate(&unlisted, ContainerTrace::off()));
    assert!(
        refused.is_err(),
        "the gate accepted a test that is not in DOCKER_GATED_TESTS, so a gated \
         test could exist that nothing counts"
    );
}

#[test]
fn an_absent_containers_directory_is_an_empty_namespace() {
    let tree = scratch("empty-namespace");
    let root = tree.path();
    assert!(!containers_dir(root).exists());
    assert_eq!(list_intents(root).expect("scanned"), Vec::new());
}

#[test]
fn a_container_that_exits_after_a_delay_is_waited_for_by_the_clock_and_not_by_a_count() {
    const NAME: &str = "upstroke-exits-later";
    let runtime = a_running_container(NAME);
    let delay = Duration::from_millis(250);
    let bound = Duration::from_secs(10);
    let (observed_running, running_was_observed) = std::sync::mpsc::sync_channel::<Instant>(1);
    let first_observation = std::sync::OnceLock::new();
    let container = Scripted(&runtime, |state| {
        let now = crate::util::test_ambient::instant_now();
        if first_observation.set((now, state)).is_ok() {
            observed_running
                .send(now)
                .expect("the exit publisher holds its end of the channel until it has heard this");
        }
        state
    });
    let (state, returned) = std::thread::scope(|scope| {
        let runtime = &runtime;
        let exiting = scope.spawn(move || {
            running_was_observed.recv_timeout(bound).expect(
                "the wait made no first observation, so there was no running container to exit",
            );
            std::thread::sleep(delay);
            runtime.set_container_state(NAME, Liveness::Exited);
        });
        let state = wait_until_terminated_within(&container, NAME, bound, Duration::from_millis(5))
            .unwrap_or_else(|past_budget| panic!("{past_budget}"));
        let returned = crate::util::test_ambient::instant_now();
        exiting.join().expect("the exit publisher panicked");
        (state, returned)
    });
    assert_eq!(state, Liveness::Exited);
    let (first_at, first_state) = first_observation
        .get()
        .copied()
        .expect("the wait returned without observing the container at all");
    assert_eq!(
        first_state,
        Liveness::Running,
        "the first observation has to find the container running: its exit is published only \
         after that observation has been made"
    );
    let waited = returned.duration_since(first_at);
    assert!(
        waited >= delay,
        "the wait returned {state:?} {waited:?} after first observing the container running, \
         before the exit it was to observe was published at {delay:?}"
    );
    let observations = observations_of(&runtime);
    assert!(
        observations >= 2,
        "{observations} observation(s): the container was observed running and then never \
         observed again, yet the wait returned {state:?}"
    );
}

#[test]
fn a_container_that_never_exits_fails_the_wait_at_its_budget_and_the_message_says_how_long() {
    const NAME: &str = "upstroke-never-exits";
    let runtime = a_running_container(NAME);
    let (answered, answers) = std::sync::mpsc::channel::<Instant>();
    let never = Scripted(&runtime, |_| {
        answered
            .send(crate::util::test_ambient::instant_now())
            .expect("the test holds the receiving end until the wait has returned");
        Liveness::Running
    });
    let budget = Duration::from_millis(500);
    let pause = Duration::from_millis(20);
    let started = crate::util::test_ambient::instant_now();
    let past_budget = wait_until_terminated_within(&never, NAME, budget, pause)
        .expect_err("a container that never exits cannot be observed terminated");
    let waited = started.elapsed();
    let answered_at: Vec<Instant> = answers.try_iter().collect();
    assert!(
        waited >= budget,
        "the wait gave up after {waited:?}, inside its {budget:?} budget"
    );
    assert!(
        past_budget.waited >= budget && past_budget.waited <= waited,
        "the report says it waited {:?}; the caller measured {waited:?} against {budget:?}",
        past_budget.waited
    );
    let observations = observations_of(&runtime);
    assert_eq!(
        usize::try_from(past_budget.observations).expect("a small count"),
        observations,
        "the report counts every observation made, and only those"
    );
    assert_eq!(
        answered_at.len(),
        observations,
        "every observation the fake counted was one the script answered"
    );
    for (earlier, later) in answered_at.iter().zip(answered_at.iter().skip(1)) {
        let gap = later.duration_since(*earlier);
        assert!(
            gap >= pause,
            "two observations {gap:?} apart, closer than the {pause:?} pause between observations"
        );
    }
    let most = budget.as_nanos().div_ceil(pause.as_nanos()) + 1;
    assert!(
        u128::try_from(observations).expect("a small count") <= most,
        "{observations} observations over {waited:?}: at most {most} fit a {budget:?} budget with \
         {pause:?} between them, so the wait went on observing after the budget was spent"
    );
    let message = past_budget.to_string();
    for needle in [
        NAME.to_owned(),
        format!("{observations} observations"),
        format!("{budget:?}"),
        format!("{:?}", past_budget.waited),
    ] {
        assert!(
            message.contains(&needle),
            "{message:?} does not say {needle:?}"
        );
    }
}

#[test]
fn a_terminal_first_observation_is_returned_at_once_without_a_pause_or_a_budget() {
    const NAME: &str = "upstroke-already-terminated";
    for terminal in [Liveness::Exited, Liveness::Gone] {
        let runtime = a_running_container(NAME);
        let terminated = Scripted(&runtime, |_| terminal);
        let pause = Duration::from_secs(60);
        let started = crate::util::test_ambient::instant_now();
        let state = wait_until_terminated_within(&terminated, NAME, Duration::ZERO, pause)
            .unwrap_or_else(|past_budget| {
                panic!("a terminal observation is the answer whatever the budget: {past_budget}")
            });
        let waited = started.elapsed();
        assert_eq!(
            state, terminal,
            "the terminal state observed is the one returned"
        );
        assert_eq!(
            observations_of(&runtime),
            1,
            "the container was observed again after it was observed {terminal:?}"
        );
        assert!(
            waited < pause,
            "the wait returned {terminal:?} only after {waited:?}: it paused after the terminal \
             observation instead of returning"
        );
    }
}

#[test]
fn a_first_observation_that_outlasts_the_budget_is_the_only_one_and_is_reported_in_full() {
    const NAME: &str = "upstroke-slow-daemon";
    let runtime = a_running_container(NAME);
    let round_trip = Duration::from_millis(100);
    let slow = Scripted(&runtime, |state| {
        std::thread::sleep(round_trip);
        state
    });
    let budget = Duration::from_millis(20);
    let started = crate::util::test_ambient::instant_now();
    let past_budget = wait_until_terminated_within(&slow, NAME, budget, Duration::from_millis(5))
        .expect_err(
            "the container is running once the observation completes, and the budget is spent",
        );
    let waited = started.elapsed();
    assert_eq!(
        observations_of(&runtime),
        1,
        "the observation that outlasted the budget is the last: the budget is checked once it \
         completes, and nothing is asked again"
    );
    assert_eq!(past_budget.observations, 1);
    assert!(
        past_budget.waited >= round_trip && past_budget.waited <= waited,
        "the report says {:?} against a {budget:?} budget; the one observation alone took \
         {round_trip:?} and the caller measured {waited:?}",
        past_budget.waited
    );
}

#[test]
fn a_terminal_observation_that_completes_past_the_budget_is_still_accepted() {
    const NAME: &str = "upstroke-slow-exit";
    let runtime = a_running_container(NAME);
    let round_trip = Duration::from_millis(100);
    let slow_exit = Scripted(&runtime, |_| {
        std::thread::sleep(round_trip);
        Liveness::Exited
    });
    let budget = Duration::from_millis(20);
    let started = crate::util::test_ambient::instant_now();
    let state = wait_until_terminated_within(&slow_exit, NAME, budget, Duration::from_millis(5))
        .unwrap_or_else(|past_budget| {
            panic!(
                "a terminal observation is the answer whenever it completes; the budget is \
                 consulted only after a running one: {past_budget}"
            )
        });
    let waited = started.elapsed();
    assert_eq!(state, Liveness::Exited);
    assert_eq!(observations_of(&runtime), 1);
    assert!(
        waited >= round_trip,
        "the wait returned after {waited:?}, before the observation could have completed at \
         {round_trip:?}"
    );
}

#[test]
fn the_ps_format_asks_for_exactly_the_labels_the_parser_names() {
    let mut asked = Vec::new();
    let mut rest = PS_FORMAT;
    while let Some(at) = rest.find("{{.Label \"") {
        rest = &rest[at + "{{.Label \"".len()..];
        let end = rest.find('"').expect("an unterminated .Label placeholder");
        asked.push(&rest[..end]);
        rest = &rest[end..];
    }
    assert_eq!(
        asked,
        PS_LABELS.to_vec(),
        "the format string and PS_LABELS disagree about which label is which field"
    );
    assert_eq!(
        asked.iter().collect::<BTreeSet<_>>().len(),
        LABELS.len(),
        "the census asks for all five labels the intent writes, each once"
    );
    assert_eq!(
        asked.iter().copied().collect::<BTreeSet<_>>(),
        LABELS.iter().copied().collect::<BTreeSet<_>>()
    );
    assert!(PS_FORMAT.starts_with("{{.Names}}"));
    assert_eq!(
        PS_FORMAT.matches(PS_FIELD_SEPARATOR).count(),
        PS_LABELS.len(),
        "one separator between each of the {} fields",
        PS_LABELS.len() + 1
    );
    assert!(
        !PS_FORMAT.contains("{{.Labels}}"),
        "`{{{{.Labels}}}}` renders every label as an unescaped comma-joined string and a label \
         value may contain commas; asking for it is `PR6-RECOV-002`"
    );
}

#[test]
fn a_label_value_carrying_a_comma_or_an_equals_is_read_whole() {
    let sep = PS_FIELD_SEPARATOR;
    let values = [
        "/repo/.upstroke/runs/B",
        "/repo/a%2Cb/.upstroke/runs/B",
        "/repo/a,b/.upstroke/runs/B",
        "/repo/a=b/.upstroke/runs/B",
        "/repo/a,upstroke.run=IMPOSTOR/.upstroke/runs/B",
    ];
    assert_eq!(
        values.iter().collect::<BTreeSet<_>>().len(),
        values.len(),
        "five distinct run directories"
    );
    for value in values {
        let line = format!(
            "upstroke-k-r-i-h{sep}/srv/private{sep}RUNB{sep}{value}{sep}INC2{sep}p.shell.o0"
        );
        let found = parse_ps_output(&line).expect("one container");
        assert_eq!(found.len(), 1, "`{value}`");
        assert_eq!(found[0].name, "upstroke-k-r-i-h", "`{value}`");
        assert_eq!(
            found[0].label(LABEL_RUN_DIR),
            Some(value),
            "`{value}`: the run directory was truncated, and arm (ii) probes a shorter path"
        );
        assert_eq!(found[0].label(LABEL_RUN), Some("RUNB"), "`{value}`");
        assert_eq!(found[0].label(LABEL_INCARNATION), Some("INC2"), "`{value}`");
        assert_eq!(
            found[0].label(LABEL_PRIVATE_ROOT),
            Some("/srv/private"),
            "`{value}`"
        );
        assert_eq!(
            found[0].label(LABEL_INVOCATION),
            Some("p.shell.o0"),
            "`{value}`"
        );
    }
}

#[test]
fn a_ps_line_whose_fields_do_not_line_up_is_refused() {
    let sep = PS_FIELD_SEPARATOR;
    let good = format!("c{sep}/srv/private{sep}RUNB{sep}/repo/runs/B{sep}INC2{sep}p.shell.o0");
    assert_eq!(parse_ps_output(&good).expect("well formed").len(), 1);

    for (what, line) in [
        (
            "a value carrying the field separator",
            format!("{good}{sep}extra"),
        ),
        ("a short line", format!("c{sep}/srv/private{sep}RUNB")),
        (
            "a value carrying a newline, which splits one container across two lines",
            good.replace("/repo/runs/B", "/repo/runs\nB"),
        ),
    ] {
        let error = parse_ps_output(&line).expect_err(what);
        assert!(
            !error.is_unreachable(),
            "{what}: the daemon answered, so this is not unreachability: {error}"
        );
        assert_eq!(error.operation(), RuntimeOp::ListByLabel, "{what}");
    }

    let empty = format!("c{sep}/srv/private{sep}RUNB{sep}{sep}INC2{sep}p.shell.o0");
    let found = parse_ps_output(&empty).expect("well formed");
    assert_eq!(found[0].label(LABEL_RUN_DIR), None);
    assert!(parse_ps_output("\n   \n").expect("blank").is_empty());
}

#[test]
fn the_docker_diagnostic_classifier_tells_unreachable_from_answered() {
    for (command, detail) in UNREACHABLE_STDERR {
        assert!(
            is_unreachable_diagnostic(detail),
            "`{command}` produced a diagnostic classified as an answered failure, so a census \
             with no container evidence refuses instead of proceeding: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(error.is_unreachable(), "`{command}`");
        assert!(
            super::super::census::proceeds_without(&error),
            "`{command}`: the census would refuse"
        );
    }
    for detail in ANSWERED_STDERR {
        assert!(
            !is_unreachable_diagnostic(detail),
            "a daemon that answered was classified unreachable, so a write command proceeds past \
             a runtime that will not list: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(!error.is_unreachable(), "{detail}");
        assert!(!super::super::census::proceeds_without(&error), "{detail}");
    }
    assert!(UNREACHABLE_STDERR.len() >= 5 && ANSWERED_STDERR.len() >= 5);
}

#[test]
fn the_two_docker_diagnostic_tables_never_claim_one_message() {
    for (command, detail) in UNREACHABLE_STDERR {
        assert!(
            !super::super::is_absent(SETTLED_TARGET, detail),
            "`{command}`: an unreachable runtime read as an absent object, which is tolerated \
             silently: {detail}"
        );
    }
    for detail in ANSWERED_STDERR {
        assert!(!is_unreachable_diagnostic(detail), "{detail}");
    }
    let racing =
        "Error response from daemon: cannot kill container: c: container 9f is not running";
    assert_eq!(
        super::super::stop_answer("c", racing),
        Some(Settled::ProcessGone)
    );
    assert!(!is_unreachable_diagnostic(racing));

    for (what, detail) in [
        (
            "a daemon quoting a label value that spells an unreachable diagnostic",
            "Error response from daemon: invalid filter \
             'label=upstroke.private_root=/srv/cannot connect to the docker daemon'",
        ),
        (
            "a daemon quoting a mount path that spells one",
            "Error response from daemon: invalid mount config: bind source path does not exist: \
             /srv/is the docker daemon running/view",
        ),
    ] {
        assert!(
            is_unreachable_diagnostic(
                &format!("{detail} (no daemon line)").replace("Error response from daemon: ", "")
            ),
            "{what}: the phrase table itself still matches the quoted text, which is what makes \
             the daemon line load-bearing"
        );
        assert!(
            !is_unreachable_diagnostic(detail),
            "{what}: the daemon answered, so it was reached, whatever its message quotes: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(!error.is_unreachable(), "{what}");
        assert!(
            !super::super::census::proceeds_without(&error),
            "{what}: a census proceeded with no container evidence over a runtime that answered"
        );
    }
}

#[test]
#[cfg(windows)]
fn windows_a_view_held_delete_pending_past_the_budget_refuses_and_keeps_the_intent() {
    use std::time::Instant;

    use super::super::RACING_ACCESS_ATTEMPTS;

    let fixture = Fixture::new("held-past-budget", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    let pending = windows_posix_delete_pending(&view_path);

    let observation = observe_racing_attempts(Box::new(|_, _| {}));
    let started = crate::util::test_ambient::instant_now();
    let error = reclaim(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect_err("a view that is still delete-pending after the whole budget must refuse");
    let elapsed = started.elapsed();
    let schedule = observation.schedule();
    observation.assert_every_pause_was_performed_as_decided("held");
    observation.assert_every_sleep_was_slept("held");
    drop(observation);

    assert!(
        matches!(&error, UpstrokeError::Io { source, .. } if source.raw_os_error() == Some(5)),
        "the refusal carries the native error that stopped it: {error:?}"
    );
    assert_eq!(
        schedule,
        expected_racing_schedule(RACING_ACCESS_ATTEMPTS),
        "the refusal comes after exactly the bound, yields then sleeps strictly between \
         attempts, and nothing after the last"
    );
    let budget = windows_stalled_removal_budget();
    assert!(
        elapsed >= budget,
        "the refusal came after {elapsed:?}, before the {budget:?} sleep budget was spent"
    );
    assert!(
        elapsed < budget * 10,
        "the refusal came after {elapsed:?}: the wait is bounded, and this is not a bound"
    );
    assert!(
        launched.intent_path.exists(),
        "the intent is retained when the view could not be removed, so the next census can \
         finish the job rather than admit over residue nothing names"
    );
    assert!(
        !fixture
            .trace
            .rendered()
            .iter()
            .any(|entry| entry.contains("discard")),
        "a view that was not removed was recorded as discarded: {:#?}",
        fixture.trace.rendered()
    );

    drop(pending);
    reclaim(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect("once the name has gone the retained intent is reclaimed by the next census");
    assert!(!view_path.exists());
    assert!(!launched.intent_path.exists());
}

#[test]
fn a_removal_answer_meaning_already_in_progress_is_tolerated_and_a_real_failure_is_not() {
    let failed = |detail: &str| {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Remove,
            detail: detail.to_owned(),
        })
    };

    let absent = daemon_absent_on_stop(SETTLED_TARGET);
    let tolerated = [
        (DAEMON_REMOVAL_IN_PROGRESS, Settled::RemovalInProgress),
        (absent.as_str(), Settled::ProcessGone),
        (
            "Error response from daemon: No such object: upstroke-c",
            Settled::ProcessGone,
        ),
    ];
    for (detail, settled) in tolerated {
        assert_eq!(
            super::super::settle_remove(SETTLED_TARGET, failed(detail), observed(Liveness::Gone)),
            Ok(settled),
            "a reclaimer that arrives second must converge on `{detail}`, and only an absent \
             container says the process is gone: the daemon sets its removal-in-progress flag \
             before it kills"
        );
        assert_eq!(
            super::super::settle_remove(
                SETTLED_TARGET,
                failed(detail),
                observed(Liveness::Running)
            ),
            if settled.process_gone() {
                Err(RuntimeError::Failed {
                    operation: RuntimeOp::Remove,
                    detail: detail.to_owned(),
                })
            } else {
                Ok(settled)
            },
            "a runtime that still lists the container running contradicts an absence and \
             contradicts nothing about a removal another reclaimer holds: {detail}"
        );
    }
    assert_eq!(
        tolerated
            .iter()
            .map(|(detail, _)| detail)
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three distinct daemon answers, not one repeated"
    );
    assert!(
        !super::super::is_absent(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        "an in-progress removal is not an absent container; if `is_absent` starts covering it, \
         the tolerance below stops being an independently droppable predicate"
    );
    assert_eq!(
        super::super::removal_answer(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        Some(Settled::RemovalInProgress)
    );
    assert_eq!(
        super::super::removal_answer(
            SETTLED_TARGET,
            &DAEMON_REMOVAL_IN_PROGRESS.to_ascii_uppercase()
        ),
        Some(Settled::RemovalInProgress),
        "the daemon's marker, the phrase and the target are all matched without regard to case"
    );

    for detail in [
        "Error response from daemon: cannot remove container: upstroke-c: permission denied",
        "Error response from daemon: You cannot remove a running container upstroke-c",
    ] {
        let error = super::super::settle_remove(SETTLED_TARGET, failed(detail), never_observed)
            .expect_err("a real failure is a failure");
        assert!(!error.is_unreachable(), "{error}");
        assert_eq!(error.operation(), RuntimeOp::Remove);
    }

    let unreachable = super::super::settle_remove(
        SETTLED_TARGET,
        Err(RuntimeError::Unreachable {
            operation: RuntimeOp::Remove,
            detail: DAEMON_REMOVAL_IN_PROGRESS.to_owned(),
        }),
        never_observed,
    )
    .expect_err("unreachable is never `already settled`");
    assert!(unreachable.is_unreachable(), "{unreachable}");

    assert_eq!(
        super::super::stop_answer(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        Some(Settled::RemovalInProgress),
        "a kill answered with another reclaimer's removal lets the reclaimer continue and \
         establishes nothing about the process"
    );

    assert_eq!(
        super::super::settle_remove(
            SETTLED_TARGET,
            Ok("upstroke-c\n".to_owned()),
            never_observed
        ),
        Ok(Settled::ProcessGone),
        "`docker rm --force` kills and waits before it answers"
    );
}

#[test]
fn a_release_whose_cleanup_fails_still_attempts_every_remaining_step() {
    use crate::topology::effects::HookPhase;

    let mut messages = BTreeSet::new();
    for armed in [
        ContainerSite::Stop,
        ContainerSite::Remove,
        ContainerSite::UnmountGitView,
        ContainerSite::RemoveIntent,
    ] {
        let fixture = Fixture::new(
            &format!("release-{}", armed.name()),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
            .expect("the launch itself succeeds");
        assert!(!fixture.runtime.container_names().is_empty());
        assert!(launched.view_path.exists());
        assert!(launched.intent_path.exists());

        hooks.fail_at(EffectSiteId::Container(armed), HookPhase::Before);
        let error = release(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
        )
        .expect_err("a release that could not finish must say so");
        let message = error.to_string();
        assert!(
            message.contains("could not complete every step"),
            "{armed:?}: {message}"
        );
        assert!(
            message.contains(armed.name()) || message.contains(step_phrase(armed)),
            "{armed:?}: the error does not say which step failed: {message}"
        );
        messages.insert(message.clone());

        let container_left = !fixture.runtime.container_names().is_empty();
        let view_left = launched.view_path.exists();
        let intent_left = launched.intent_path.exists();
        let expected = match armed {
            ContainerSite::Stop => (false, false, false),
            ContainerSite::Remove => (true, false, false),
            ContainerSite::UnmountGitView => (false, true, true),
            ContainerSite::RemoveIntent => (false, false, true),
            _ => unreachable!("only the four release steps are armed"),
        };
        assert_eq!(
            (container_left, view_left, intent_left),
            expected,
            "{armed:?}: exactly the armed step's residue should remain, and every other step \
             should have run anyway"
        );
        if armed == ContainerSite::UnmountGitView {
            assert!(
                message.contains("deliberately retained"),
                "the R19 anchor rule does not hold on the completion path: {message}"
            );
        }
    }
    assert_eq!(
        messages.len(),
        4,
        "four armed steps, four distinct errors — an error that did not name the step would \
         collapse these"
    );
}

#[test]
fn the_image_environment_is_read_strictly_from_the_inspection_of_the_recorded_id() {
    const ID: &str = "sha256:0123456789abcdef";
    assert_eq!(
        super::super::image_environment_of(
            ID,
            "sha256:0123456789abcdef\u{1f}[\"PATH=/usr/bin:/bin\",\"LANG=C.UTF-8\",\"EMPTY=\"]\n",
        ),
        Ok(Some(vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("EMPTY".to_owned(), String::new()),
        ])),
        "every entry, in the image's order, split at its first `=`"
    );
    assert_eq!(
        super::super::image_environment_of(ID, "sha256:0123456789abcdef\u{1f}null\n"),
        Ok(Some(Vec::new())),
        "an image that declares no environment has an empty one, not an unreadable one"
    );
    assert_eq!(
        super::super::image_environment_of(ID, "sha256:fedcba9876543210\u{1f}[\"PATH=/bin\"]\n"),
        Ok(None),
        "an answer about another image is no answer about the recorded id"
    );
    for (text, why) in [
        ("sha256:0123456789abcdef\n", "no environment field"),
        (
            "sha256:0123456789abcdef\u{1f}{\"PATH\":\"/bin\"}\n",
            "not a JSON list",
        ),
        (
            "sha256:0123456789abcdef\u{1f}[\"PATH\"]\n",
            "names no value",
        ),
    ] {
        let error = super::super::image_environment_of(ID, text).expect_err(why);
        assert!(
            matches!(
                &error,
                RuntimeError::Failed {
                    operation: RuntimeOp::InspectImageById,
                    detail,
                } if detail.contains(why)
            ),
            "{why}: {error:?}"
        );
    }
}

const DAEMON_REMOVAL_IN_PROGRESS: &str =
    "Error response from daemon: removal of container upstroke-c is already in progress";
