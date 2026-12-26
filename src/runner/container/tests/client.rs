#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn the_racing_pause_is_sixteen_yields_then_forty_seven_sleeps_and_nothing_after_the_last() {
    use super::super::{RACING_ACCESS_ATTEMPTS, RACING_YIELD_ATTEMPTS, racing_pause_after};

    let schedule: Vec<_> = (1..=RACING_ACCESS_ATTEMPTS)
        .map(|failed| (failed, racing_pause_after(failed)))
        .collect();
    assert_eq!(schedule, expected_racing_schedule(RACING_ACCESS_ATTEMPTS));
    let count = |wanted: RacingPause| {
        schedule
            .iter()
            .filter(|(_, pause)| *pause == wanted)
            .count()
    };
    assert_eq!(
        (
            count(RacingPause::Yield),
            count(RacingPause::Sleep),
            count(RacingPause::Done)
        ),
        (16, 47, 1)
    );
    assert_eq!(RACING_YIELD_ATTEMPTS, 16);
    assert_eq!(RACING_ACCESS_ATTEMPTS, 64);
    assert_eq!(
        schedule.last(),
        Some(&(RACING_ACCESS_ATTEMPTS, RacingPause::Done)),
        "no attempt follows the last failure, so nothing may sleep after it"
    );
    assert_eq!(
        racing_pause_after(RACING_ACCESS_ATTEMPTS + 1),
        RacingPause::Done
    );
}

#[test]
fn a_pre_clean_refuses_every_name_a_concurrent_run_could_also_ask_for() {
    const RUN: &str = "01KZTPRECLEAN0000000000000";
    const INCARNATION: &str = "01KZTPRECLEANINC0000000000";
    const STRANGERS: &str = "cccccccccccccccc";

    let invocation = shell_probe();
    let mine = ContainerName::new(
        super::super::fake::slot_repo_key(),
        RUN,
        INCARNATION,
        &invocation,
    )
    .expect("a container name");
    let theirs =
        ContainerName::new(STRANGERS, RUN, INCARNATION, &invocation).expect("a container name");

    assert_ne!(
        mine, theirs,
        "this slot's key is `{STRANGERS}`, so the two halves of this test are the same name and \
         it asserts nothing"
    );
    assert!(
        super::super::fake::unscoped_names(&[&mine]).is_empty(),
        "a name carrying this slot's own repo key was refused, so the pre-clean can no longer \
         reclaim the residue of a killed run in this slot — the only thing it is for"
    );
    assert_eq!(
        super::super::fake::unscoped_names(&[&mine, &theirs]),
        vec![theirs.as_str().to_owned()],
        "the refusal must name exactly the name it refused: a report that says only `some name` \
         sends the reader to the wrong caller"
    );
}

#[test]
fn a_pre_clean_of_a_strangers_name_refuses_before_it_reclaims_anything() {
    const RUN: &str = "01KZTPRECLEAN0000000000000";
    const INCARNATION: &str = "01KZTPRECLEANINC0000000000";
    const STRANGERS: &str = "cccccccccccccccc";

    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    let view = DisposableDirView::new(ContainerTrace::off());
    let tree = scratch("preclean-refusal");
    let root = tree.path();
    let theirs =
        ContainerName::new(STRANGERS, RUN, INCARNATION, &shell_probe()).expect("a container name");

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::super::fake::preclean_names(&runtime, &view, root, &[&theirs]);
    }))
    .expect_err("the pre-clean accepted a name built from another slot's repo key");
    std::panic::set_hook(hook);

    let message = refused
        .downcast_ref::<String>()
        .map_or_else(String::new, Clone::clone);
    assert!(
        message.contains("is not this build slot's") && message.contains(theirs.as_str()),
        "the refusal must say what it refused and why: {message}"
    );
    assert!(
        trace.rendered().is_empty(),
        "the pre-clean reached the runtime before refusing, so a stranger's live container was \
         already killed by the time the rule fired: {:#?}",
        trace.rendered()
    );
}

#[test]
fn the_image_table_is_keyed_by_id_and_references_resolve_through_it() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
    runtime.add_image(OTHER_IMAGE_ID, None);
    runtime.tag(IMAGE_REFERENCE, IMAGE_ID);

    let by_id = runtime
        .image_by_id(IMAGE_ID)
        .expect("reachable")
        .expect("present");
    assert_eq!(by_id.id, IMAGE_ID);
    assert_eq!(by_id.digest.as_deref(), Some(MANIFEST_DIGEST));

    let by_reference = runtime
        .image_by_reference(IMAGE_REFERENCE)
        .expect("reachable")
        .expect("present");
    assert_eq!(
        by_reference.id, IMAGE_ID,
        "the reference resolves to the id"
    );
    assert_eq!(by_reference.references, vec![IMAGE_REFERENCE.to_owned()]);

    let without = runtime
        .image_by_id(OTHER_IMAGE_ID)
        .expect("reachable")
        .expect("present");
    assert_eq!(without.digest, None);

    assert_eq!(runtime.image_by_reference("ghcr.io/nobody:v9"), Ok(None));
    assert_eq!(runtime.image_by_id("sha256:absent"), Ok(None));
}

#[test]
fn a_reference_can_be_moved_to_another_id_and_the_old_id_stays() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
    runtime.add_image(OTHER_IMAGE_ID, None);
    runtime.tag(IMAGE_REFERENCE, IMAGE_ID);

    runtime.move_tag(IMAGE_REFERENCE, OTHER_IMAGE_ID);

    assert_eq!(
        runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        OTHER_IMAGE_ID,
        "the reference now names another image"
    );
    assert!(
        runtime.image_by_id(IMAGE_ID).expect("reachable").is_some(),
        "the recorded id is still resolvable, which is what lets the rebuild \
         create from it while the reference has moved"
    );
    let answers: BTreeSet<String> = [
        runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        runtime
            .image_by_id(IMAGE_ID)
            .expect("reachable")
            .expect("present")
            .id,
    ]
    .into_iter()
    .collect();
    assert_eq!(answers.len(), 2);
}

#[test]
fn an_unresolved_attached_client_stays_unresolved_through_every_settlement() {
    use super::super::{AttachedClient, ClientEnd, ClientRecord, ClientSettlement, refused};
    use crate::agent::ProcessOutput;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn ended(
        stop: Arc<AtomicBool>,
        result: Result<ProcessOutput, ProcessFailure>,
    ) -> AttachedClient {
        let handle = std::thread::spawn(move || result);
        while !handle.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
        }
        AttachedClient {
            stop,
            supervisor: Some(handle),
        }
    }
    let output = |code| ProcessOutput {
        code,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::ZERO,
        timed_out: false,
        output_limited: false,
    };
    let docker = DockerCli::default();

    docker.own_client(
        "unresolved",
        ended(
            Arc::new(AtomicBool::new(false)),
            Err(ProcessFailure {
                fate: ProcessFate::Unresolved,
                error: UpstrokeError::Agent {
                    message: "the client's process group could not be established gone".to_owned(),
                },
            }),
        ),
    );
    assert!(
        matches!(
            docker.settle_client_of("unresolved"),
            ClientSettlement::Unresolved(fact) if fact.contains("may still be running")
        ),
        "a supervision that ended Unresolved is unresolved at collection, not an end"
    );
    for removal in 0..2 {
        let removed = docker.settle_removed_client("unresolved");
        assert!(
            matches!(
                removed,
                Err(RuntimeError::Unresolved {
                    operation: RuntimeOp::Remove,
                    ..
                })
            ),
            "removal {removal}: the unresolved fact survives, never an Ok: {removed:?}"
        );
    }
    assert!(
        matches!(
            docker.client_record("unresolved"),
            Some(ClientRecord::Unresolved(_))
        ),
        "what is kept is the fact, not a finished thread's handle"
    );
    assert!(
        matches!(
            refused(RuntimeError::Unresolved {
                operation: RuntimeOp::Remove,
                detail: "unresolved".to_owned(),
            }),
            UpstrokeError::Runner {
                fate: ProcessFate::Unresolved,
                ..
            }
        ),
        "the funnel's mapping keeps the fate the release reads"
    );

    docker.own_client(
        "exited",
        ended(Arc::new(AtomicBool::new(false)), Ok(output(Some(0)))),
    );
    assert!(
        docker.settle_removed_client("exited").is_ok(),
        "the control: a client that exited is settled"
    );
    assert!(docker.client_record("exited").is_none());

    docker.own_client(
        "stopped",
        ended(Arc::new(AtomicBool::new(true)), Ok(output(None))),
    );
    assert!(
        matches!(
            docker.settle_client_of("stopped"),
            ClientSettlement::Ended(ClientEnd::Stopped)
        ),
        "the control: a verified requested stop is cleanup"
    );

    docker.own_client(
        "gone",
        ended(
            Arc::new(AtomicBool::new(false)),
            Err(ProcessFailure {
                fate: ProcessFate::Gone,
                error: UpstrokeError::Agent {
                    message: "supervising agent input: broken".to_owned(),
                },
            }),
        ),
    );
    assert!(
        matches!(
            docker.settle_client_of("gone"),
            ClientSettlement::Ended(ClientEnd::Failed {
                fate: ProcessFate::Gone,
                ..
            })
        ),
        "a supervision failure whose process is established gone is an end, judged by the \
         verdict where a result is reported"
    );
}

#[test]
fn a_removal_that_leaves_a_process_unresolved_releases_nothing_as_gone() {
    use super::super::{ContainerToRelease, release_classified};

    for unresolved in [true, false] {
        let fixture = Fixture::new(
            &format!("release-unresolved-{unresolved}"),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched =
            launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
        if unresolved {
            fixture
                .runtime
                .leave_a_process_unresolved_at_removal(launched.name.as_str());
        }
        let released = release_classified(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
            ContainerToRelease::ObservedExited,
        );
        if !unresolved {
            assert!(
                released.is_ok(),
                "the control: a removal that establishes everything gone releases"
            );
            continue;
        }
        let failure = released.expect_err("an unresolved process is not a release");
        assert!(
            !failure.container_gone,
            "even with the container observed exited, an unresolved process means the \
             invocation's processes are not established gone"
        );
        let message = failure.error.to_string();
        assert!(
            message.contains("could not establish every process"),
            "{message}"
        );
        assert!(
            launched.view_path.exists() && launched.intent_path.exists(),
            "the view and the intent are kept for the next census"
        );
    }
}

#[test]
fn a_removal_keeps_an_unresolved_client_over_an_ordinary_removal_failure() {
    use super::super::combined_removal;

    let removal_failed = || {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Remove,
            detail: "the daemon refused the removal".to_owned(),
        })
    };
    let client_unresolved = || {
        Err(RuntimeError::Unresolved {
            operation: RuntimeOp::Remove,
            detail: "the attached client may still be running".to_owned(),
        })
    };

    let both = combined_removal(removal_failed(), client_unresolved());
    assert!(
        matches!(
            &both,
            Err(RuntimeError::Unresolved { detail, .. })
                if detail.contains("may still be running")
                    && detail.contains("the daemon refused the removal")
        ),
        "the stronger unresolved fact survives, and both diagnostics stay: {both:?}"
    );
    assert!(
        matches!(
            combined_removal(Ok(Settled::ProcessGone), client_unresolved()),
            Err(RuntimeError::Unresolved { .. })
        ),
        "a removal that succeeded does not settle an unresolved client"
    );
    assert_eq!(
        combined_removal(removal_failed(), Ok(())),
        removal_failed(),
        "the control: a settled client keeps the ordinary removal error"
    );
    assert_eq!(
        combined_removal(Ok(Settled::ProcessGone), Ok(())),
        Ok(Settled::ProcessGone)
    );
}

#[test]
fn an_ordinary_removal_failure_never_masks_an_unresolved_client() {
    use super::super::{ContainerToRelease, release_classified};

    for (case, released_from, unresolved) in [
        ("observed exited", ContainerToRelease::ObservedExited, true),
        ("after a stop", ContainerToRelease::MayBeRunning, true),
        ("control", ContainerToRelease::ObservedExited, false),
    ] {
        let fixture = Fixture::new(
            &format!("removal-masks-{}", case.replace(' ', "-")),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched =
            launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
        fixture.runtime.set_failing(RuntimeOp::Remove);
        if unresolved {
            fixture
                .runtime
                .leave_a_process_unresolved_at_removal(launched.name.as_str());
        }
        let failure = release_classified(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
            released_from,
        )
        .expect_err("a removal that failed is not a release");
        let message = failure.error.to_string();
        if unresolved {
            assert!(
                !failure.container_gone,
                "{case}: the unresolved client is not masked by the removal's own failure"
            );
            assert!(
                message.contains("could not establish every process")
                    && message.contains("the container's own removal failed"),
                "{case}: both diagnostics: {message}"
            );
            assert!(
                launched.view_path.exists() && launched.intent_path.exists(),
                "{case}: the view and the intent stay for the next census"
            );
        } else {
            assert!(
                failure.container_gone,
                "{case}: with the exit observed and no client unresolved, the release keeps \
                 its established fate"
            );
            assert!(
                message.contains("the container could not be removed")
                    && !message.contains("could not establish every process"),
                "{case}: the ordinary removal error: {message}"
            );
        }
    }
}

#[test]
fn the_docker_create_arguments_carry_a_user_and_an_open_stdin_only_when_the_spec_does() {
    let mut spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["cat".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    assert_eq!(
        super::super::docker_create_arguments(&spec).expect("nothing to refuse"),
        [
            "create",
            "--name",
            "upstroke-a-b-c-d",
            "--read-only",
            IMAGE_ID,
            "cat"
        ],
        "a spec with no user and no input asks for neither"
    );
    spec.user = Some(ContainerUser {
        uid: 1000,
        gid: 1001,
    });
    spec.open_stdin = true;
    assert_eq!(
        super::super::docker_create_arguments(&spec).expect("nothing to refuse"),
        [
            "create",
            "--name",
            "upstroke-a-b-c-d",
            "--read-only",
            "--user",
            "1000:1001",
            "--interactive",
            IMAGE_ID,
            "cat"
        ],
        "the numeric user and the open stdin are options of the create, before the image"
    );
}

#[test]
fn a_mount_argument_carries_each_value_exactly_or_refuses_it() {
    let bind = |source: &str, target: &str| Mount::Path {
        source: PathBuf::from(source),
        target: target.to_owned(),
        read_only: true,
    };
    for (source, expected) in [
        (
            "/srv/Shared Cache/Ünicode",
            "type=bind,source=/srv/Shared Cache/Ünicode,target=/data,readonly",
        ),
        (
            "/srv/a=b",
            "type=bind,source=/srv/a=b,target=/data,readonly",
        ),
        (
            "/srv/semi;colon:x",
            "type=bind,source=/srv/semi;colon:x,target=/data,readonly",
        ),
    ] {
        assert_eq!(
            super::super::mount_argument(&bind(source, "/data")),
            Ok(expected.to_owned()),
            "`{source}` was not carried as written"
        );
    }
    #[cfg(not(windows))]
    assert_eq!(
        super::super::mount_argument(&bind("/srv/back\\slash", "/data")),
        Ok("type=bind,source=/srv/back\\slash,target=/data,readonly".to_owned()),
        "a backslash is a byte of a Unix name and is carried as written, not turned into `/`"
    );
    assert_eq!(
        super::super::mount_argument(&Mount::Volume {
            name: "upstroke-creds-codex".to_owned(),
            target: "/upstroke/credentials/codex".to_owned(),
            read_only: false,
        }),
        Ok("type=volume,source=upstroke-creds-codex,target=/upstroke/credentials/codex".to_owned())
    );
    assert_eq!(
        super::super::mount_argument(&Mount::Tmpfs {
            target: "/tmp".to_owned()
        }),
        Ok("type=tmpfs,target=/tmp".to_owned())
    );

    let refusals: [(&str, &str); 7] = [
        ("/srv/a,readonly=false", "contains `,`"),
        ("/srv/q\"uote", "contains `\"`"),
        ("/srv/new\nline", "control character"),
        ("/srv/tab\tbed", "control character"),
        ("/srv/trailing ", "whitespace"),
        (" /srv/leading", "whitespace"),
        ("", "is empty"),
    ];
    for (value, needle) in refusals {
        for mount in [
            bind(value, "/data"),
            bind("/srv/plain", value),
            Mount::Volume {
                name: value.to_owned(),
                target: "/data".to_owned(),
                read_only: false,
            },
            Mount::Tmpfs {
                target: value.to_owned(),
            },
        ] {
            let refused = super::super::mount_argument(&mount)
                .expect_err("a value the option cannot carry is refused, never altered");
            assert!(refused.contains(needle), "{mount:?}: {refused}");
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let refused = super::super::mount_argument(&Mount::Path {
            source: PathBuf::from(std::ffi::OsStr::from_bytes(b"/srv/bad\xff")),
            target: "/data".to_owned(),
            read_only: false,
        })
        .expect_err("a source that is not UTF-8 is refused, never converted lossily");
        assert!(refused.contains("not valid UTF-8"), "{refused}");
    }

    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: vec![bind("/srv/a,b", "/data")],
        env: Vec::new(),
        command: vec!["cat".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    assert!(
        super::super::docker_create_arguments(&spec).is_err(),
        "a create whose mount cannot be carried exactly is refused before `docker` runs"
    );
}

#[test]
fn an_attached_start_held_at_created_ends_at_its_deadline_or_its_cancellation() {
    use super::super::{NotStarted, await_started};
    use crate::runner::Cancellation;
    use std::cell::Cell;

    let poll = Duration::from_millis(5);
    let created = || Ok(Some("created".to_owned()));
    let alive = || false;

    let declared = Duration::from_millis(200);
    let began = crate::util::test_ambient::instant_now();
    let waited = await_started(began + declared, &Cancellation::new(), poll, created, alive);
    let took = began.elapsed();
    assert!(
        matches!(waited, Err(NotStarted::DeadlinePassed)),
        "held at created, the wait ends at the invocation's deadline: {waited:?}"
    );
    assert!(
        took >= declared && took < declared + Duration::from_secs(2),
        "within the declared bound: {took:?}"
    );

    let cancellation = Cancellation::new();
    let polls = Cell::new(0_u32);
    let cancelling = || {
        polls.set(polls.get() + 1);
        if polls.get() == 3 {
            cancellation.cancel();
        }
        Ok(Some("created".to_owned()))
    };
    let began = crate::util::test_ambient::instant_now();
    let waited = await_started(
        began + Duration::from_secs(600),
        &cancellation,
        poll,
        cancelling,
        alive,
    );
    assert!(
        matches!(waited, Err(NotStarted::Cancelled)),
        "a cancellation ends the wait on the poll that sees it: {waited:?}"
    );
    assert_eq!(polls.get(), 3);
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );

    let far = crate::util::test_ambient::instant_now() + Duration::from_secs(600);
    let never = Cancellation::new();
    assert!(
        matches!(
            await_started(far, &never, poll, created, || true),
            Err(NotStarted::ClientEnded)
        ),
        "a client that ended while the container is still created is a start that failed"
    );
    assert!(
        matches!(
            await_started(far, &never, poll, || Ok(None), alive),
            Err(NotStarted::Gone)
        ),
        "a container that disappeared while starting"
    );
    assert!(
        matches!(
            await_started(
                far,
                &never,
                poll,
                || Err(RuntimeError::Unreachable {
                    operation: RuntimeOp::Observe,
                    detail: "down".to_owned(),
                }),
                alive,
            ),
            Err(NotStarted::Unobserved(_))
        ),
        "a state that cannot be read is not a start"
    );
    for (state, client_ended) in [("running", false), ("exited", false), ("exited", true)] {
        assert!(
            matches!(
                await_started(
                    far,
                    &never,
                    poll,
                    || Ok(Some(state.to_owned())),
                    || client_ended
                ),
                Ok(())
            ),
            "the control: a container that left `created` started ({state}, client ended: \
             {client_ended})"
        );
    }
}

/// `PR12-J6-OBSERVATION-FATE-DROPPED` (root's source finding on J6). A bounded docker question
/// keeps its supervisor's fate. Each result below is synthetic: a supervisor that never
/// started the question, one that saw its process gone, one that could not establish it gone,
/// and ordinary ends. Only the unresolved one is unresolved, and only it is held under the
/// container it was about.
#[test]
fn a_bounded_docker_question_keeps_its_supervisors_fate() {
    use super::super::ClientSettlement;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let ask = |name: &str, outcome| cli.answer_within(RuntimeOp::Observe, name, &["ps"], outcome);
    let failure = |fate| {
        Err(ProcessFailure {
            fate,
            error: UpstrokeError::Agent {
                message: "the supervisor's account".to_owned(),
            },
        })
    };
    let output = |code: Option<i32>, timed_out: bool| {
        Ok(crate::agent::ProcessOutput {
            code,
            stdout: "answer".to_owned(),
            stderr: "the daemon refused".to_owned(),
            duration: Duration::from_millis(1),
            timed_out,
            output_limited: false,
        })
    };

    let never = ask("upstroke-never", failure(ProcessFate::NeverStarted));
    assert!(
        matches!(never, Err(RuntimeError::Unreachable { .. })),
        "a question its supervisor never started found no runtime: {never:?}"
    );
    let gone = ask("upstroke-gone", failure(ProcessFate::Gone));
    assert!(
        matches!(gone, Err(RuntimeError::Failed { .. })),
        "a question whose process its supervisor saw gone failed: {gone:?}"
    );
    let held = ask("upstroke-held", failure(ProcessFate::Unresolved));
    assert!(
        matches!(held, Err(RuntimeError::Unresolved { .. })),
        "a question whose process could not be established gone is unresolved: {held:?}"
    );
    assert_eq!(
        ask("upstroke-ok", output(Some(0), false)),
        Ok("answer".to_owned())
    );
    let refused = ask("upstroke-ok", output(Some(1), false));
    assert!(
        refused.is_err() && !matches!(refused, Err(RuntimeError::Unresolved { .. })),
        "an ordinary nonzero exit is not an unresolved process: {refused:?}"
    );
    let ended = ask("upstroke-ok", output(None, true));
    assert!(
        matches!(ended, Err(RuntimeError::Failed { .. })),
        "a question the deadline or a cancellation killed and reaped is not unresolved: {ended:?}"
    );

    match cli.settle_client_of("upstroke-held") {
        ClientSettlement::Unresolved(fact) => assert!(
            fact.contains("without establishing its process gone"),
            "{fact}"
        ),
        other => panic!("{other:?}"),
    }
    for name in ["upstroke-never", "upstroke-gone", "upstroke-ok"] {
        assert!(
            matches!(cli.settle_client_of(name), ClientSettlement::Absent),
            "{name}: only an unresolved question is held"
        );
    }
}

/// The held fact belongs to its container and outlives every later settlement of it. The
/// attached start's optional diagnostic (`container inspect`) fails unresolved, and the start
/// drops that error with `.ok()` as before. Yet the container's attached client ending cleanly,
/// a removal, and a second removal all still settle unresolved, while another container's clean
/// end stays clean.
#[test]
fn an_unresolved_question_stays_with_its_container_through_every_later_settlement() {
    use super::super::ClientSettlement;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let name = "upstroke-held";
    let diagnostic = cli.answer_within(
        RuntimeOp::Start,
        name,
        &["container", "inspect", name, "--format", "{{.State.Error}}"],
        Err(crate::agent::proc::ProcessFailure {
            fate: ProcessFate::Unresolved,
            error: UpstrokeError::Agent {
                message: "the inspect's supervision ended".to_owned(),
            },
        }),
    );
    assert!(
        matches!(diagnostic, Err(RuntimeError::Unresolved { .. })),
        "the start drops this diagnostic's error and keeps its reason: {diagnostic:?}"
    );

    cli.own_client(name, an_attached_client_that_ended());
    match cli.settle_client_of(name) {
        ClientSettlement::Unresolved(fact) => assert!(
            fact.contains("its attached client ended") && fact.contains("container inspect"),
            "the clean client end does not clear the held question: {fact}"
        ),
        other => panic!("{other:?}"),
    }
    for removal in 1..=2 {
        assert!(
            matches!(
                cli.settle_removed_client(name),
                Err(RuntimeError::Unresolved { .. })
            ),
            "removal {removal}: the container's removal reports the held question"
        );
    }

    cli.own_client("upstroke-other", an_attached_client_that_ended());
    assert!(
        matches!(
            cli.settle_client_of("upstroke-other"),
            ClientSettlement::Ended(_)
        ),
        "another container's settlement is its own"
    );
}

#[test]
fn an_unresolved_credential_volume_question_is_held_under_the_volume_where_no_container_reads_it() {
    use super::super::ClientSettlement;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let ask = |volume: &str, fate| {
        cli.answer_within(
            RuntimeOp::InspectVolume,
            volume,
            &["volume", "inspect", volume, "--format", "{{.Name}}"],
            Err(ProcessFailure {
                fate,
                error: UpstrokeError::Agent {
                    message: "the supervisor's account".to_owned(),
                },
            }),
        )
    };

    let never = ask("upstroke-creds-never", ProcessFate::NeverStarted);
    assert!(
        matches!(never, Err(RuntimeError::Unreachable { .. })),
        "{never:?}"
    );
    let gone = ask("upstroke-creds-gone", ProcessFate::Gone);
    assert!(matches!(gone, Err(RuntimeError::Failed { .. })), "{gone:?}");
    let held = ask("upstroke-creds-held", ProcessFate::Unresolved);
    assert!(
        matches!(
            held,
            Err(RuntimeError::Unresolved {
                operation: RuntimeOp::InspectVolume,
                ..
            })
        ),
        "a volume question whose process could not be established gone is unresolved: {held:?}"
    );

    let container = "upstroke-mounts-the-held-volume";
    assert!(
        matches!(cli.settle_client_of(container), ClientSettlement::Absent),
        "the container that mounts the volume holds no fact of the volume's question"
    );
    assert!(
        cli.settle_removed_client(container).is_ok(),
        "so that container's clean removal reports nothing unresolved"
    );
    assert!(
        matches!(
            cli.settle_client_of("upstroke-creds-held"),
            ClientSettlement::Unresolved(_)
        ),
        "the fact is held under the volume the question was about"
    );
    for settled in ["upstroke-creds-never", "upstroke-creds-gone"] {
        assert!(
            matches!(cli.settle_client_of(settled), ClientSettlement::Absent),
            "{settled}: a question whose fate was established holds nothing"
        );
    }
}

/// An observation that could not establish its process gone is reported as itself even when the
/// deadline has passed or a cancellation fired at the same moment: that fact must reach the
/// start's settlement. An ordinary failed observation at the deadline is still the deadline.
#[test]
fn an_unresolved_observation_is_reported_as_itself_at_a_deadline_or_a_cancellation() {
    use super::super::{NotStarted, await_started};
    use crate::runner::Cancellation;

    let poll = Duration::from_millis(1);
    let unresolved = || {
        Err(RuntimeError::Unresolved {
            operation: RuntimeOp::Observe,
            detail: "the question's process could not be established gone".to_owned(),
        })
    };
    let never = Cancellation::new();
    let cancelled = Cancellation::new();
    cancelled.cancel();
    let far = crate::util::test_ambient::instant_now() + Duration::from_secs(600);
    let waited = await_started(far, &cancelled, poll, unresolved, || false);
    assert!(
        matches!(
            waited,
            Err(NotStarted::Unobserved(RuntimeError::Unresolved { .. }))
        ),
        "with a cancellation: {waited:?}"
    );
    let waited = await_started(
        crate::util::test_ambient::instant_now(),
        &never,
        poll,
        unresolved,
        || false,
    );
    assert!(
        matches!(
            waited,
            Err(NotStarted::Unobserved(RuntimeError::Unresolved { .. }))
        ),
        "at the deadline: {waited:?}"
    );
    let failed = || {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Observe,
            detail: "ended before it answered".to_owned(),
        })
    };
    let waited = await_started(
        crate::util::test_ambient::instant_now(),
        &never,
        poll,
        failed,
        || false,
    );
    assert!(
        matches!(waited, Err(NotStarted::DeadlinePassed)),
        "an ordinary failed observation at the deadline is the deadline: {waited:?}"
    );
}

/// An attached client whose supervisor ended cleanly, as a synthetic result.
fn an_attached_client_that_ended() -> super::super::AttachedClient {
    let supervisor = std::thread::spawn(|| {
        Ok::<_, crate::agent::proc::ProcessFailure>(crate::agent::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    });
    super::super::AttachedClient {
        stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        supervisor: Some(supervisor),
    }
}
