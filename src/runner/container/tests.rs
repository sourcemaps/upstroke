// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use super::runtime::Settled;
use crate::runner::container::runtime::QuestionBound;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::fake::absent_reason;
use super::intent::{
    self, CONTAINERS_DIR, ContainerIntent, ContainerName, INTENT_SUFFIX, LABEL_INCARNATION,
    LABEL_INVOCATION, LABEL_PRIVATE_ROOT, LABEL_RUN, LABEL_RUN_DIR, LABELS, containers_dir,
    invocation_hash, private_root_label,
};
use super::runtime::{
    ContainerExecution, ContainerRuntime, ContainerTrace, ContainerUser, CreateSpec,
    ImageInspection, Liveness, Mount, OwnerLiveness, RuntimeError, RuntimeOp, StopMode, TracePhase,
};
use super::{
    CoveredCreate, CoveredStart, DOCKER_GATED_TESTS, DisposableDirView, DockerCli,
    FakeOwnerLiveness, FakeRuntime, FoundIntent, GitView, GitViewRequest, LaunchPlan, Launched,
    NoHooks, OrphanWindow, PS_FIELD_SEPARATOR, PS_FORMAT, PS_LABELS, RacingPause, RecordingHooks,
    TERMINATION_OBSERVATIONS, classify_docker_failure, create_container, docker_gate,
    is_unreachable_diagnostic, launch, list_intents, mount_git_view, observe_terminated,
    parse_ps_output, read_intent, reclaim, release, remove_container, remove_intent,
    start_container, stop_container, unmount_git_view, write_intent,
};
use crate::error::UpstrokeError;
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::{AgentId, CommandSpec, InvocationId, ProbeTarget, host};
use crate::topology::effects::{
    Adjacent, ContainerSite, DurableEvent, EffectSiteId, FaultRow, ResourceRow, SiteScope,
};

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-container-<tag>-<pid>-<thread>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). A thread id distinguishes two fixtures inside
/// one process and nothing else: a second process, or a second run of this one
/// under a pid Windows recycled, reaches the same name. `acquire` refuses an
/// occupied root rather than emptying it, keys on a ULID no recycled pid can
/// supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

const REPO_KEY: &str = "0123456789abcdef";
const RUN_A: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";
const RUN_B: &str = "01KZS7R0V1ZD6MC290MG350QXF";
const INCARNATION_1: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";
const INCARNATION_2: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

const IMAGE_ID: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const OTHER_IMAGE_ID: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";
const IMAGE_REFERENCE: &str = "ghcr.io/example/upstroke-runner:v1";
const MANIFEST_DIGEST: &str =
    "sha256:3333333333333333333333333333333333333333333333333333333333333333";
const POLICY_DIGEST: &str =
    "sha256:4444444444444444444444444444444444444444444444444444444444444444";

fn shell_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

fn agent_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Agent(AgentId::new("claude-code")), 0)
        .expect("the agent probe identity")
}

fn intent_for(run: &str, incarnation: &str, invocation: &InvocationId) -> ContainerIntent {
    ContainerIntent {
        run_id: run.to_owned(),
        run_dir: format!("/srv/public/{run}"),
        incarnation: incarnation.to_owned(),
        repo_key: REPO_KEY.to_owned(),
        invocation: invocation.render(),
        runner_policy_sha256: POLICY_DIGEST.to_owned(),
    }
}

fn name_for(run: &str, incarnation: &str, invocation: &InvocationId) -> ContainerName {
    ContainerName::new(REPO_KEY, run, incarnation, invocation).expect("a container name")
}

fn labels_for(root: &Path, record: &ContainerIntent) -> BTreeMap<String, String> {
    record.labels(root)
}

fn spec_for(
    name: &ContainerName,
    record: &ContainerIntent,
    root: &Path,
    image_id: &str,
) -> CreateSpec {
    CreateSpec {
        name: name.as_str().to_owned(),
        image_id: image_id.to_owned(),
        labels: labels_for(root, record),
        mounts: vec![Mount::Path {
            source: PathBuf::from("/srv/work/task"),
            target: "/work".to_owned(),
            read_only: false,
        }],
        env: vec![("HOME".to_owned(), "/home/upstroke".to_owned())],
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: Some("/work".to_owned()),
        read_only_root: true,
        user: None,
        open_stdin: false,
    }
}

struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    _tree: Option<ScratchTree>,
    root: PathBuf,
    trace: ContainerTrace,
    runtime: FakeRuntime,
    view: DisposableDirView,
    plan: LaunchPlan,
}

impl Fixture {
    fn new(tag: &str, run: &str, incarnation: &str, invocation: &InvocationId) -> Self {
        let tree = scratch(tag);
        let mut fixture = Self::at(tree.path().to_path_buf(), run, incarnation, invocation);
        fixture._tree = Some(tree);
        fixture
    }

    /// [`Fixture::new`], built in `root`, a directory the caller owns.
    ///
    /// For the witnesses that hold a `rundir::scratch_tree` guard over their
    /// fixture, so that the guard reclaims the fixture's private root however
    /// the witness ends (#292's review round 6). [`Fixture::new`] now holds a
    /// guard of its own and reaches its root through this.
    fn at(root: PathBuf, run: &str, incarnation: &str, invocation: &InvocationId) -> Self {
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
        runtime.add_image(OTHER_IMAGE_ID, None);
        runtime.tag(IMAGE_REFERENCE, IMAGE_ID);
        let record = intent_for(run, incarnation, invocation);
        let name = name_for(run, incarnation, invocation);
        let spec = spec_for(&name, &record, &root, IMAGE_ID);
        let view = GitViewRequest {
            path: root.join("views").join(name.as_str()),
            workspace: PathBuf::from("/srv/work/task"),
            head: Some("0".repeat(40)),
        };
        Self {
            // `at` is handed a root the caller guards; `new` puts its own
            // guard in immediately after this returns.
            _tree: None,
            plan: LaunchPlan {
                private_root: root.clone(),
                name,
                invocation: invocation.clone(),
                intent: record,
                spec,
                view,
            },
            view: DisposableDirView::new(trace.clone()),
            runtime,
            trace,
            root,
        }
    }

    fn hooks(&self) -> RecordingHooks {
        RecordingHooks::new(self.trace.clone())
    }
}

fn skipped(reason: &str) {
    assert_eq!(
        reason,
        absent_reason(),
        "a Docker-gated test skipped for a reason the gate does not know about"
    );
}

fn no_image(reason: &str) {
    assert!(reason.contains("never pull"), "{reason}");
    assert!(
        std::env::var_os(super::fake::REQUIRE_DOCKER).is_none(),
        "{} is set and a gated test found no usable image: {reason}",
        super::fake::REQUIRE_DOCKER
    );
}

fn at(trace: &ContainerTrace, needle: &str) -> usize {
    trace.position(needle).unwrap_or_else(|| {
        panic!(
            "`{needle}` is not in the trace, which is {:#?}",
            trace.rendered()
        )
    })
}

/// J6, `PR12-ATTACHED-START-UNBOUNDED-DOCKER-OBSERVATION`. An attached start waits for its
/// container to leave `created` by asking `docker ps`. At the reviewed head each question was
/// an unbounded `Command::output`, so a stalled `docker` held the start past its deadline (a
/// 50 ms deadline took 1.001 s against a one-second stub) and past its cancellation. The
/// questions now run through the process funnel. A child of this test binary, whose `PATH`
/// alone carries a `docker` that never answers `ps`, waits once to its deadline and once to
/// its cancellation, and each wait ends promptly.
#[cfg(unix)]
#[test]
fn the_attached_starts_observation_ends_at_its_deadline_and_on_its_cancellation() {
    let tree = scratch("attached-start-observation");
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the stub's directory");
    let stub = bin.join("docker");
    fs::write(
        &stub,
        "#!/bin/sh\ncase \"$1\" in\nps) exec sleep 60 ;;\n*) exit 93 ;;\nesac\n",
    )
    .expect("the stub");
    crate::workspace_manager::fixture::set_mode(&stub, 0o755);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the stub first");
    for mode in ["deadline", "cancel"] {
        let began = Instant::now();
        let status = crate::workspace_manager::fixture::run_kill_child_within(
            "runner::container::tests::attached_start_observation_child",
            &[
                ("PATH", path.as_os_str()),
                ("UPSTROKE_TEST_OBSERVATION", std::ffi::OsStr::new(mode)),
            ],
            Duration::from_secs(120),
        )
        .expect("the child ends within its bound");
        assert!(
            status.success(),
            "{mode}: the child's bounded wait failed ({status:?})"
        );
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "{mode}: the stalled `ps` held the child {:?}",
            began.elapsed()
        );
    }
}

/// The child of `the_attached_starts_observation_ends_at_its_deadline_and_on_its_cancellation`:
/// the production wait of an attached start, against the stalling `docker` on its `PATH`.
#[cfg(unix)]
#[test]
#[ignore = "spawned by the attached start's bounded-observation witness"]
fn attached_start_observation_child() {
    use super::NotStarted;
    use crate::runner::Cancellation;

    let mode = std::env::var("UPSTROKE_TEST_OBSERVATION").expect("the parent names the mode");
    let cli = DockerCli::default();
    let cancellation = Cancellation::new();
    let began = Instant::now();
    let deadline = if mode == "deadline" {
        began + Duration::from_millis(50)
    } else {
        began + Duration::from_secs(600)
    };
    let waited = std::thread::scope(|scope| {
        if mode == "cancel" {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                cancellation.cancel();
            });
        }
        cli.await_attached_start("upstroke-observed", deadline, &cancellation, || false)
    });
    let took = began.elapsed();
    if mode == "deadline" {
        assert!(
            matches!(waited, Err(NotStarted::DeadlinePassed)),
            "{waited:?}"
        );
    } else {
        assert!(matches!(waited, Err(NotStarted::Cancelled)), "{waited:?}");
    }
    assert!(
        took < Duration::from_secs(10),
        "{mode}: the stalled observation held the start {took:?}"
    );
}

#[cfg(unix)]
const EARLY_EXIT_DEADLINE: Duration = Duration::from_secs(3);

#[cfg(unix)]
const EARLY_EXIT_SLACK: Duration = Duration::from_millis(1500);

#[cfg(unix)]
#[test]
fn an_attached_start_whose_client_ended_early_asks_its_diagnostic_within_its_own_bounds() {
    assert!(
        EARLY_EXIT_DEADLINE + EARLY_EXIT_SLACK < super::CLIENT_GRACE,
        "the deadline mode's bound must stay below a fresh client grace, or the diagnostic \
         this witness exists to hold to its invocation could take one and pass"
    );
    let tree = scratch("attached-start-early-exit");
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the stub's directory");
    let stub = bin.join("docker");
    super::write_program_in_its_own_process(
        &stub,
        "#!/bin/sh\ncase \"$1\" in\nstart) exit 0 ;;\nps) printf 'upstroke-early\\037created\\n' ;;\n\
         container) : > \"$UPSTROKE_TEST_INSPECTED\"; exec sleep 60 ;;\n*) exit 93 ;;\nesac\n",
    );
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the stub first");
    for mode in ["deadline", "cancel"] {
        let inspected = tree.path().join(format!("inspected-{mode}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::tests::attached_start_early_exit_child",
            &[
                ("PATH", path.as_os_str()),
                ("UPSTROKE_TEST_EARLY_EXIT", std::ffi::OsStr::new(mode)),
                ("UPSTROKE_TEST_INSPECTED", inspected.as_os_str()),
            ],
            Duration::from_secs(120),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "{mode}: the early-exit start was not held to its own invocation: {ended}"
        );
        assert!(
            inspected.exists(),
            "{mode}: the premise, the start asked its diagnostic"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by the attached start's early-exit diagnostic witness"]
fn attached_start_early_exit_child() {
    use crate::runner::container::CoveredStart;

    let mode = std::env::var("UPSTROKE_TEST_EARLY_EXIT").expect("the parent names the mode");
    let inspected = std::env::var_os("UPSTROKE_TEST_INSPECTED")
        .map(PathBuf::from)
        .expect("the parent names the diagnostic's marker");
    let cli = DockerCli::default();
    let began = Instant::now();
    let (deadline, bound) = if mode == "deadline" {
        (
            began + EARLY_EXIT_DEADLINE,
            EARLY_EXIT_DEADLINE + EARLY_EXIT_SLACK,
        )
    } else {
        (began + Duration::from_secs(600), Duration::from_secs(10))
    };
    let covered = CoveredStart::without_a_reaper_until("upstroke-early", deadline);
    let started = std::thread::scope(|scope| {
        if mode == "cancel" {
            scope.spawn(|| {
                let until = Instant::now() + Duration::from_secs(60);
                while !inspected.exists() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
                covered.cancellation().cancel();
            });
        }
        cli.start_attached(RuntimeOp::Start, &covered, b"")
    });
    let took = began.elapsed();
    let Err(RuntimeError::Failed { detail, .. }) = &started else {
        panic!("{mode}: the start fails with its client settled: {started:?}");
    };
    assert!(
        detail.contains("ended while the container was still created, so it never started;"),
        "{mode}: the early-exit branch, to which the stalled diagnostic added nothing: {detail}"
    );
    assert!(inspected.exists(), "{mode}: the diagnostic was asked");
    assert!(
        took < bound,
        "{mode}: the stalled diagnostic held the start {took:?}, past its bound {bound:?}"
    );
    if mode == "deadline" {
        assert!(
            took >= EARLY_EXIT_DEADLINE,
            "deadline: the start ended {took:?}, before its {EARLY_EXIT_DEADLINE:?} deadline, so \
             something other than the deadline ended the stalled diagnostic"
        );
    }
}

#[test]
fn an_unarmed_inspection_runtime_answers_as_an_absent_runtime() {
    use crate::engine::topology::entry::container_runtime;

    #[track_caller]
    fn absent<T: std::fmt::Debug>(operation: RuntimeOp, answer: Result<T, RuntimeError>) {
        assert_eq!(
            answer.map(|answered| format!("{answered:?}")),
            Err(RuntimeError::Unreachable {
                operation,
                detail: container_runtime::UNARMED.to_owned(),
            }),
            "the unarmed inspection runtime answers `{operation}` as an absent runtime"
        );
    }

    let name = "upstroke-unarmed-seam-question";
    let image = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.to_owned(),
        labels: std::collections::BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let runtime = container_runtime::for_inspection();
    absent(RuntimeOp::Probe, runtime.probe());
    absent(
        RuntimeOp::InspectImageByReference,
        runtime.image_by_reference(name),
    );
    absent(RuntimeOp::InspectImageById, runtime.image_by_id(image));
    absent(
        RuntimeOp::InspectImageById,
        runtime.image_environment(image),
    );
    absent(RuntimeOp::InspectVolume, runtime.volume_present(name));
    absent(
        RuntimeOp::ListByLabel,
        runtime.containers_with_label(name, name),
    );
    absent(
        RuntimeOp::Observe,
        runtime.observe(name, QuestionBound::Runtime),
    );
    absent(RuntimeOp::Collect, runtime.collect(name));
    absent(
        RuntimeOp::Create,
        runtime.create(CoveredCreate::without_a_reaper(&spec)),
    );
    absent(
        RuntimeOp::Start,
        runtime.start(CoveredStart::without_a_reaper(name)),
    );
    absent(RuntimeOp::Stop, runtime.stop(name, StopMode::Graceful));
    absent(RuntimeOp::Remove, runtime.remove(name));
}

#[test]
fn a_funnel_api_refuses_a_site_that_does_not_name_its_operation() {
    let mut accepted = 0;
    let mut refused = 0;
    for (index, own_site) in ContainerSite::ALL.iter().copied().enumerate() {
        let tree = scratch(&format!("site-guard-{index}"));
        let root = tree.path();
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
        let view = DisposableDirView::new(trace.clone());
        let ordinal = u32::try_from(index).expect("eight sites");
        let invocation =
            InvocationId::probe(ProbeTarget::Shell, ordinal).expect("a probe identity");
        let name = name_for(RUN_A, INCARNATION_1, &invocation);
        let record = intent_for(RUN_A, INCARNATION_1, &invocation);
        let spec = spec_for(&name, &record, root, IMAGE_ID);
        let view_path = root.join("views").join(name.as_str());
        let request = GitViewRequest {
            path: view_path.clone(),
            workspace: PathBuf::from("/srv/work/task"),
            head: None,
        };
        let intent_path = name.intent_path(root);
        let labels = record.labels(root);
        let seed = |state: Liveness| {
            runtime.seed_container(name.as_str(), labels.clone(), IMAGE_ID, IMAGE_ID, state);
        };
        let proof = matches!(own_site, ContainerSite::Create | ContainerSite::Start).then(|| {
            fs::create_dir_all(containers_dir(root)).expect("the namespace");
            fs::write(
                &intent_path,
                serde_json::to_vec(&record).expect("a serializable record"),
            )
            .expect("the record this container's proof reads");
            crate::runner::container::intent::IntentWritten::certify(root, &name)
                .expect("the record is on disk, so it certifies")
        });

        match own_site {
            ContainerSite::WriteIntent => {}
            ContainerSite::Create => {}
            ContainerSite::Start => seed(Liveness::Exited),
            ContainerSite::MountGitView => {}
            ContainerSite::Stop => seed(Liveness::Running),
            ContainerSite::Remove => seed(Liveness::Exited),
            ContainerSite::UnmountGitView => {
                fs::create_dir_all(&view_path).expect("a view there is to remove");
            }
            ContainerSite::RemoveIntent => {
                fs::create_dir_all(containers_dir(root)).expect("the namespace");
                fs::write(&intent_path, b"{}").expect("a record there is to remove");
            }
        }

        let drive = |site: ContainerSite, hooks: &mut RecordingHooks| match own_site {
            ContainerSite::WriteIntent => {
                write_intent(hooks, site, root, &name, &record).map(|_| ())
            }
            ContainerSite::Create => {
                let proof = proof.as_ref().expect("the Create cell mints one");
                create_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredCreate::without_a_reaper(&spec),
                )
                .map(|_| ())
            }
            ContainerSite::Start => {
                let proof = proof.as_ref().expect("the Start cell mints one");
                start_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredStart::without_a_reaper(name.as_str()),
                )
                .map_err(|failure| failure.error)
            }

            ContainerSite::MountGitView => mount_git_view(hooks, site, &view, &request).map(|_| ()),
            ContainerSite::Stop => {
                stop_container(hooks, site, &runtime, &name, StopMode::Graceful).map(|_| ())
            }
            ContainerSite::Remove => remove_container(hooks, site, &runtime, &name).map(|_| ()),

            ContainerSite::UnmountGitView => unmount_git_view(hooks, site, &view, &view_path),
            ContainerSite::RemoveIntent => remove_intent(hooks, site, root, &name),
        };

        for wrong in ContainerSite::ALL.iter().copied() {
            if wrong == own_site {
                continue;
            }
            trace.clear();
            let mut hooks = RecordingHooks::new(trace.clone());
            let Err(error) = drive(wrong, &mut hooks) else {
                panic!(
                    "{} accepted `Container.{}`, which names another operation",
                    own_site.name(),
                    wrong.name()
                );
            };
            assert!(
                matches!(error, UpstrokeError::Refused { .. }),
                "{}/{}: {error}",
                own_site.name(),
                wrong.name()
            );
            assert_eq!(
                trace.rendered(),
                Vec::<String>::new(),
                "{} under `Container.{}` refused and something still happened",
                own_site.name(),
                wrong.name()
            );
            let held = runtime.container(name.as_str());
            match own_site {
                ContainerSite::WriteIntent => assert!(!intent_path.exists()),
                ContainerSite::Create => {
                    assert_eq!(runtime.container_names(), Vec::<String>::new())
                }
                ContainerSite::Start => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Exited));
                }
                ContainerSite::MountGitView => assert!(!view_path.exists()),
                ContainerSite::Stop => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Running));
                }
                ContainerSite::Remove => assert!(held.is_some()),
                ContainerSite::UnmountGitView => assert!(view_path.exists()),
                ContainerSite::RemoveIntent => assert!(intent_path.exists()),
            }
            refused += 1;
        }

        trace.clear();
        let mut hooks = RecordingHooks::new(trace.clone());
        drive(own_site, &mut hooks).expect("the site that names the operation is accepted");
        assert!(
            !trace.rendered().is_empty(),
            "{}: the accepted call recorded nothing, so the refusals above are vacuous",
            own_site.name()
        );
        let held = runtime.container(name.as_str());
        match own_site {
            ContainerSite::WriteIntent => assert!(intent_path.exists()),
            ContainerSite::Create => assert!(held.is_some()),
            ContainerSite::Start => assert_eq!(held.map(|c| c.state), Some(Liveness::Running)),
            ContainerSite::MountGitView => assert!(view_path.is_dir()),
            ContainerSite::Stop => assert_eq!(held.map(|c| c.state), Some(Liveness::Exited)),
            ContainerSite::Remove => assert!(held.is_none()),
            ContainerSite::UnmountGitView => assert!(!view_path.exists()),
            ContainerSite::RemoveIntent => assert!(!intent_path.exists()),
        }
        accepted += 1;
    }
    assert_eq!(
        (accepted, refused),
        (8, 56),
        "eight APIs, each accepting its own site and refusing the other seven"
    );
}

#[test]
fn an_intent_record_with_an_unknown_field_is_refused() {
    let tree = scratch("unknown-field");
    let root = tree.path();
    let path = root.join("bad.intent");
    fs::write(
        &path,
        br#"{"run_id":"r","run_dir":"d","incarnation":"i","repo_key":"k","invocation":"p.shell.o0","runner_policy_sha256":"s","extra":1}"#,
    )
    .expect("write");
    let error = read_intent(&path).expect_err("an unknown field is refused");
    assert!(matches!(error, UpstrokeError::Refused { .. }));
}

#[test]
fn reclaim_converges_from_every_combination_of_intent_and_container() {
    for (has_intent, has_container) in [(true, true), (true, false), (false, true), (false, false)]
    {
        let fixture = Fixture::new(
            &format!("converge-{has_intent}-{has_container}"),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let name = fixture.plan.name.clone();
        let view_path = fixture.plan.view.path.clone();
        if has_intent {
            write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                &fixture.root,
                &name,
                &fixture.plan.intent,
            )
            .expect("intent");
        }
        if has_container {
            fixture.runtime.seed_container(
                name.as_str(),
                fixture.plan.intent.labels(&fixture.root),
                IMAGE_ID,
                IMAGE_ID,
                Liveness::Running,
            );
            fs::create_dir_all(&view_path).expect("view");
        }

        for round in 0..2 {
            reclaim(
                &mut hooks,
                &fixture.runtime,
                &fixture.view,
                &fixture.root,
                &name,
                Some(&view_path),
            )
            .unwrap_or_else(|error| {
                panic!("round {round} of ({has_intent}, {has_container}) refused: {error}")
            });
            assert!(!name.intent_path(&fixture.root).exists());
            assert!(!view_path.exists());
            assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
        }
    }
}

struct DockerLikeStop<'a> {
    inner: &'a FakeRuntime,
    raw: std::sync::Mutex<Vec<String>>,
}

impl<'a> DockerLikeStop<'a> {
    fn new(inner: &'a FakeRuntime) -> Self {
        Self {
            inner,
            raw: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn raw_answers(&self) -> Vec<String> {
        self.raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl ContainerRuntime for DockerLikeStop<'_> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.inner.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.inner.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.inner.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.inner.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.inner.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.inner.observe(name, bound)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.inner.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.inner.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.inner.start(covered)
    }

    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        let outcome = match self.inner.observe(name, QuestionBound::Runtime)? {
            Liveness::Running => {
                self.inner.stop(name, mode)?;
                Ok(format!("{name}\n"))
            }
            Liveness::Exited => Err(RuntimeError::Failed {
                operation: RuntimeOp::Stop,
                detail: daemon_already_stopped(name),
            }),
            Liveness::Gone => Err(RuntimeError::Failed {
                operation: RuntimeOp::Stop,
                detail: daemon_absent_on_kill(name),
            }),
        };
        self.raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(match &outcome {
                Ok(text) => format!("ok:{}", text.trim()),
                Err(error) => format!("err:{error}"),
            });
        super::settle_stop(name, outcome, |target| {
            self.inner.observe(target, QuestionBound::Runtime)
        })
    }

    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.inner.remove(name)
    }
}

struct NeverTerminates<'a>(&'a FakeRuntime);

impl ContainerRuntime for NeverTerminates<'_> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.0.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.0.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.0.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.0.observe(name, bound).map(|_| Liveness::Running)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.0.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.0.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.0.start(covered)
    }
    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        self.0.stop(name, mode)
    }
    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.0.remove(name)
    }
}

#[test]
fn the_namespace_scan_reads_every_record_and_skips_the_staged_half() {
    let fixture = Fixture::new("scan", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    for (run, incarnation, invocation) in [
        (RUN_A, INCARNATION_1, shell_probe()),
        (RUN_A, INCARNATION_2, shell_probe()),
        (RUN_B, INCARNATION_1, agent_probe()),
    ] {
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &fixture.root,
            &name_for(run, incarnation, &invocation),
            &intent_for(run, incarnation, &invocation),
        )
        .expect("written");
    }
    let dir = containers_dir(&fixture.root);
    fs::write(dir.join("upstroke-a-b-c-d.intent.tmp"), b"{}").expect("staged");
    fs::write(dir.join("README"), b"not an intent").expect("stray");

    let found: Vec<FoundIntent> = list_intents(&fixture.root).expect("scanned");
    assert_eq!(
        found.len(),
        3,
        "{:?}",
        found.iter().map(|f| &f.name).collect::<Vec<_>>()
    );
    let runs: BTreeSet<&str> = found.iter().map(|f| f.record.run_id.as_str()).collect();
    let incarnations: BTreeSet<&str> = found
        .iter()
        .map(|f| f.record.incarnation.as_str())
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(incarnations.len(), 2);
    let mut sorted = found.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    sorted.sort();
    assert_eq!(
        found.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        sorted
    );
}

#[test]
fn every_container_effect_in_the_tree_goes_through_the_funnel() {
    censuses::assert_every_container_effect_in_the_tree_goes_through_the_funnel();
}

#[test]
fn every_child_module_of_the_container_funnel_states_its_own_lint_level() {
    censuses::assert_every_child_module_of_the_container_funnel_states_its_own_lint_level();
}

#[test]
fn every_docker_gated_test_is_named_and_present() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut sources = String::new();
    for path in walk(&root.join("src").join("runner")) {
        sources.push_str(&fs::read_to_string(&path).expect("read source"));
    }
    assert!(!DOCKER_GATED_TESTS.is_empty());
    for name in DOCKER_GATED_TESTS {
        assert!(
            sources.contains(&format!("fn {name}(")),
            "`{name}` is in DOCKER_GATED_TESTS and is not a test in src/runner/**"
        );
    }
    let mut called: BTreeSet<String> = BTreeSet::new();
    let stripped = crate::effects::blank_comments(&sources);
    let opener = "docker_gate(";
    let mut rest = stripped.as_str();
    while let Some(index) = rest.find(opener) {
        rest = &rest[index + opener.len()..];
        let Some(open) = rest.find('"') else { break };
        let Some(end) = rest[open + 1..].find('"') else {
            break;
        };
        let name = &rest[open + 1..open + 1 + end];
        if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            called.insert(name.to_owned());
        }
        rest = &rest[open + 1 + end..];
    }
    let listed: BTreeSet<String> = DOCKER_GATED_TESTS.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(
        called, listed,
        "the set of tests that call the Docker gate and the set the list counts disagree"
    );
}

const PREFERRED_IMAGES: &[&str] = &["alpine:3.20", "busybox:latest", "debian:stable-slim"];

fn gated_image(docker: &dyn ContainerRuntime) -> Result<(String, ImageInspection), String> {
    for reference in PREFERRED_IMAGES {
        if let Ok(Some(found)) = docker.image_by_reference(reference) {
            return Ok(((*reference).to_owned(), found));
        }
    }
    Err(format!(
        "the container runtime holds none of {PREFERRED_IMAGES:?} and these tests          never pull (non_goals[1])"
    ))
}

#[test]
fn real_docker_reports_an_image_id_and_a_digest_for_a_reference_it_holds() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_reports_an_image_id_and_a_digest_for_a_reference_it_holds",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (reference, found) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };
    assert!(found.id.starts_with("sha256:"), "{}", found.id);
    assert!(
        found.references.contains(&reference),
        "{:?}",
        found.references
    );
    let by_id = docker
        .image_by_id(&found.id)
        .expect("reachable")
        .expect("present");
    assert_eq!(by_id.id, found.id);
    assert_eq!(by_id.digest, found.digest);
    assert_eq!(
        docker
            .image_by_id(&found.id[..found.id.len() - 8])
            .expect("reachable"),
        None,
        "an id prefix resolves in docker and is not the recorded id"
    );
    assert!(trace.ops().contains(&RuntimeOp::InspectImageByReference));
}

#[test]
fn real_docker_refuses_a_reference_it_does_not_hold_without_pulling() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_refuses_a_reference_it_does_not_hold_without_pulling",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let absent = "ghcr.io/upstroke-does-not-exist/nothing:v0";
    assert_eq!(
        docker.image_by_reference(absent).expect("reachable"),
        None,
        "an absent reference is absence, not a pull"
    );
    assert_eq!(
        docker
            .image_by_id("sha256:0000000000000000000000000000000000000000000000000000000000000000")
            .expect("reachable"),
        None
    );
    assert!(
        !docker
            .volume_present("upstroke-volume-that-does-not-exist")
            .expect("reachable")
    );
}

struct Scripted<'a, F>(&'a FakeRuntime, F);

impl<F: Fn(Liveness) -> Liveness + Send + Sync> ContainerRuntime for Scripted<'_, F> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.0.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.0.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.0.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.0.observe(name, bound).map(&self.1)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.0.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.0.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.0.start(covered)
    }
    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        self.0.stop(name, mode)
    }
    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.0.remove(name)
    }
}

#[test]
fn real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let tree = scratch("real-docker");
    let root = tree.path().to_path_buf();
    let invocation = shell_probe();
    let record = intent_for(RUN_A, INCARNATION_1, &invocation);
    let name = name_for(RUN_A, INCARNATION_1, &invocation);
    let view = DisposableDirView::new(trace.clone());
    let view_path = root.join("views").join(name.as_str());
    let plan = LaunchPlan {
        private_root: root.clone(),
        name: name.clone(),
        invocation: invocation.clone(),
        intent: record.clone(),
        spec: CreateSpec {
            name: name.as_str().to_owned(),
            image_id: image.id.clone(),
            labels: record.labels(&root),
            mounts: vec![Mount::Path {
                source: view_path.clone(),
                target: "/upstroke/gitview".to_owned(),
                read_only: false,
            }],
            env: Vec::new(),
            command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
            workdir: None,
            read_only_root: true,
            user: None,
            open_stdin: false,
        },
        view: GitViewRequest {
            path: view_path.clone(),
            workspace: root.clone(),
            head: None,
        },
    };

    let mut hooks = RecordingHooks::new(trace.clone());
    let launched: Launched = match launch(&mut hooks, docker.as_ref(), &view, &plan) {
        Ok(launched) => launched,
        Err(error) => {
            let _ = reclaim(
                &mut hooks,
                docker.as_ref(),
                &view,
                &root,
                &name,
                Some(&plan.view.path),
            );
            panic!("the real runtime refused the launch: {error}");
        }
    };
    assert_eq!(launched.reported_image_id, image.id);
    assert!(launched.intent_path.exists());

    let discovered = docker
        .containers_with_label(LABEL_PRIVATE_ROOT, &private_root_label(&root))
        .expect("reachable");
    assert_eq!(discovered.len(), 1, "{discovered:?}");
    for label in LABELS {
        assert!(
            discovered[0].labels.contains_key(*label),
            "the real container is missing `{label}`"
        );
    }

    for round in 0..2 {
        reclaim(
            &mut hooks,
            docker.as_ref(),
            &view,
            &root,
            &name,
            Some(&launched.view_path),
        )
        .unwrap_or_else(|error| panic!("round {round} refused: {error}"));
    }
    assert!(!launched.intent_path.exists());
    assert!(!launched.view_path.exists());
    assert_eq!(
        docker
            .containers_with_label(LABEL_PRIVATE_ROOT, &private_root_label(&root))
            .expect("reachable")
            .len(),
        0
    );
}

#[test]
fn real_docker_kill_on_an_already_exited_container_is_tolerated() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_kill_on_an_already_exited_container_is_tolerated",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-already-exited";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let _ = docker.remove(name);
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    docker
        .start(CoveredStart::without_a_reaper(name))
        .expect("started");
    assert!(
        wait_until_terminated(docker.as_ref(), name).is_terminated(),
        "the fixture container has to actually be exited"
    );

    let raw = docker
        .raw(RuntimeOp::Stop, name, &["kill", name])
        .expect_err("a kill of an exited container fails");
    let RuntimeError::Failed { detail, .. } = &raw else {
        panic!("the daemon was reached and answered a failure, not: {raw}");
    };
    assert!(
        detail.contains("is not running"),
        "the daemon's already-stopped wording moved, and the transcribed table in \
         this file no longer matches it: {detail}"
    );
    assert_eq!(
        super::stop_answer(name, detail),
        Some(Settled::ProcessGone),
        "the tolerance does not recognise the daemon's own answer: {detail}"
    );

    docker
        .stop(name, StopMode::Kill)
        .expect("a reclaimer arriving second converges on an already-stopped container");

    docker.remove(name).expect("removed");
    assert_eq!(
        docker
            .observe(name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Gone
    );
}

#[test]
fn real_docker_returns_both_streams_of_a_container_separately() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_returns_both_streams_of_a_container_separately",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-two-streams";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "echo ON-STDOUT; echo ON-STDERR 1>&2; exit 3".to_owned(),
        ],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let _ = docker.remove(name);
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    docker
        .start(CoveredStart::without_a_reaper(name))
        .expect("started");
    wait_until_terminated(docker.as_ref(), name);

    let collected = docker.collect(name).expect("collected");
    let stdout = String::from_utf8_lossy(&collected.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&collected.stderr).into_owned();
    docker.remove(name).expect("removed");

    assert_eq!(
        collected.exit_code,
        Some(3),
        "the exit status comes back too, and is not the CLI's own"
    );
    assert!(stdout.contains("ON-STDOUT"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("ON-STDERR"),
        "the container's stderr was discarded; a failing gate's diagnostic is its \
         stderr and becomes retry feedback: stderr was {stderr:?}"
    );
    assert!(
        !stdout.contains("ON-STDERR"),
        "the two streams were merged into stdout: {stdout:?}"
    );
    assert!(
        !stderr.contains("ON-STDOUT"),
        "the two streams were merged into stderr: {stderr:?}"
    );
}

#[test]
fn real_docker_removing_a_container_reclaims_its_anonymous_volumes() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_removing_a_container_reclaims_its_anonymous_volumes",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-anonymous-volume";
    let named = "upstroke-f1-operator-owned";
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        named,
        &["volume", "create", named],
    );
    assert!(
        docker.volume_present(named).expect("reachable"),
        "the operator-owned control volume was not created"
    );

    docker
        .raw(
            RuntimeOp::Create,
            name,
            &[
                "create",
                "--name",
                name,
                "--volume",
                "/upstroke-anonymous",
                "--volume",
                &format!("{named}:/upstroke-named"),
                &image.id,
                "/bin/sh",
                "-c",
                "exit 0",
            ],
        )
        .expect("created");

    let anonymous = docker
        .raw(
            RuntimeOp::Observe,
            name,
            &[
                "container",
                "inspect",
                name,
                "--format",
                "{{range .Mounts}}{{if not .Name}}{{else}}{{.Name}}\n{{end}}{{end}}",
            ],
        )
        .expect("reachable")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != named)
        .map(str::to_owned)
        .next()
        .expect("the container carries an anonymous volume");
    assert!(
        docker.volume_present(&anonymous).expect("reachable"),
        "the fixture did not create an anonymous volume, so the assertion below \
         would hold vacuously"
    );

    docker.remove(name).expect("removed");

    let leaked = docker.volume_present(&anonymous).expect("reachable");
    let operators_survived = docker.volume_present(named).expect("reachable");
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        &anonymous,
        &["volume", "rm", &anonymous],
    );
    let _ = docker.raw(RuntimeOp::InspectVolume, named, &["volume", "rm", named]);

    assert!(
        !leaked,
        "`docker rm` left the container's anonymous volume `{anonymous}` behind; \
         nothing else can ever refer to it and no resource row accounts for it"
    );
    assert!(
        operators_survived,
        "the removal took the OPERATOR's named volume with it — R20 is \
         `operator_owned` and `persistent_output` in all five at_run_end outcomes"
    );
}

const UNREACHABLE_STDERR: &[(&str, &str)] = &[
    (
        "sudo -u nobody docker ps",
        "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock",
    ),
    (
        "DOCKER_HOST=unix:///nonexistent/docker.sock docker ps",
        "failed to connect to the docker API at unix:///nonexistent/docker.sock; check if the \
         path is correct and if the daemon is running: dial unix /nonexistent/docker.sock: \
         connect: no such file or directory",
    ),
    (
        "DOCKER_HOST=tcp://127.0.0.1:1 docker ps",
        "Cannot connect to the Docker daemon at tcp://127.0.0.1:1. Is the docker daemon running?",
    ),
    (
        "an older client, kept because the wording is still shipped",
        "Got permission denied while trying to connect to the Docker daemon socket at \
         unix:///var/run/docker.sock: Head \"http://%2Fvar%2Frun%2Fdocker.sock/_ping\": dial unix \
         /var/run/docker.sock: connect: permission denied",
    ),
    (
        "docker on Windows with no engine, named pipe absent",
        "error during connect: Get \"http://%2F%2F.%2Fpipe%2Fdocker_engine/_ping\": open \
         //./pipe/docker_engine: The system cannot find the file specified.",
    ),
];

const ANSWERED_STDERR: &[&str] = &[
    "Error response from daemon: No such container: no-such-container-xyz",
    "Error response from daemon: cannot kill container: c: container 9f is not running",
    "Error response from daemon: conflict: unable to remove repository reference",
    "invalid reference format",
    "docker: 'nope' is not a docker command.",
    "Error response from daemon: pull access denied for private/image, repository does not exist",
];

#[test]
fn real_docker_renders_a_comma_bearing_label_value_whole() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_renders_a_comma_bearing_label_value_whole",
        trace,
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let root = format!("/srv/private/r2-labels-{}", std::process::id());
    let hostile = "/repo/a,b=c/.upstroke/runs/RUNB";
    let name = format!("upstroke-r2labels-{}", std::process::id());
    let mut labels = BTreeMap::new();
    labels.insert(LABEL_PRIVATE_ROOT.to_owned(), root.clone());
    labels.insert(LABEL_RUN.to_owned(), "RUNB".to_owned());
    labels.insert(LABEL_RUN_DIR.to_owned(), hostile.to_owned());
    labels.insert(LABEL_INCARNATION.to_owned(), "INC2".to_owned());
    labels.insert(LABEL_INVOCATION.to_owned(), "p.shell.o0".to_owned());
    let spec = CreateSpec {
        name: name.clone(),
        image_id: image.id.clone(),
        labels,
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("create the labelled container");

    let found = docker
        .containers_with_label(LABEL_PRIVATE_ROOT, &root)
        .expect("list by label");
    let listed = found
        .iter()
        .find(|container| container.name == name)
        .unwrap_or_else(|| panic!("the container is not in {found:#?}"));
    assert_eq!(
        listed.label(LABEL_RUN_DIR),
        Some(hostile),
        "the owner's run directory came back truncated, so arm (ii) would probe a shorter path"
    );
    assert_eq!(listed.label(LABEL_RUN), Some("RUNB"));
    assert_eq!(listed.label(LABEL_INCARNATION), Some("INC2"));

    let raw = docker
        .raw(
            RuntimeOp::ListByLabel,
            &root,
            &[
                "ps",
                "--all",
                "--filter",
                &format!("label={LABEL_PRIVATE_ROOT}={root}"),
                "--format",
                "{{.Labels}}",
            ],
        )
        .expect("the daemon answers");
    let line = raw.lines().next().expect("one line").to_owned();
    assert!(
        line.contains(hostile),
        "the daemon did not print the value at all: {line:?}"
    );
    let truncated = line
        .split(',')
        .find_map(|pair| pair.strip_prefix(&format!("{LABEL_RUN_DIR}=")))
        .expect("the shipped parser's answer");
    assert_ne!(
        truncated, hostile,
        "this test's premise is that `{{{{.Labels}}}}` is ambiguous, and on this daemon it was \
         not: {line:?}"
    );
    assert!(
        hostile.starts_with(truncated),
        "the shipped parser truncated to `{truncated}`, which is a prefix of the real value and \
         therefore a different, shorter directory"
    );

    docker.remove(&name).expect("reclaim the container");
}

#[test]
fn real_docker_prints_the_transcribed_unreachable_diagnostics() {
    let trace = ContainerTrace::recording();
    if let Err(reason) = docker_gate(
        "real_docker_prints_the_transcribed_unreachable_diagnostics",
        trace,
    ) {
        return skipped(&reason);
    }

    let mut cases: Vec<(&str, String)> = Vec::new();
    cases.push((
        "an absent socket",
        format!("unix:///nonexistent-{}/docker.sock", std::process::id()),
    ));

    // The unreadable directory is built INSIDE an acquired tree rather than
    // beside one. The fixture here built `temp_dir()/upstroke-r2-denied-<pid>`
    // and pre-cleaned it with a discarded `remove_dir_all` before it had any
    // claim on the name (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`); a chmod-000
    // directory is also one a reclaim cannot descend, so it is the child and
    // not the root, and the permissions are restored below before the guard
    // reclaims the tree (`PR7-SCRATCH-FIXTURE-LEAK`).
    #[cfg(unix)]
    let denied_tree = scratch("r2-denied");
    #[cfg(unix)]
    let denied = {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = denied_tree.path().join("denied");
        fs::create_dir(&dir).expect("a scratch directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        let reachable = fs::read_dir(&dir).is_ok();
        if reachable {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
                .expect("restore the directory the guard has to reclaim");
            None
        } else {
            cases.push((
                "a socket this process may not use",
                format!("unix://{}/docker.sock", dir.display()),
            ));
            Some(dir)
        }
    };

    for (what, host) in &cases {
        let spec = CommandSpec::new(super::DOCKER_PROGRAM)
            .arg("ps")
            .arg("--all")
            .arg("--quiet");
        let output = host::test_support::build_command(&spec)
            .env("DOCKER_HOST", host)
            .output()
            .expect("docker starts");
        assert!(!output.status.success(), "[{what}] docker succeeded");
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        assert!(
            is_unreachable_diagnostic(&stderr),
            "[{what}] the live CLI printed a diagnostic this classifier calls an answered \
             failure, so a census with no container evidence would refuse: {stderr:?}"
        );
        assert!(
            classify_docker_failure(RuntimeOp::ListByLabel, stderr.clone()).is_unreachable(),
            "[{what}] {stderr:?}"
        );
    }
    assert!(
        cases.len() >= 2 || cfg!(not(unix)),
        "the permission case did not run: this process may be root"
    );

    // The permissions go back before the guard drops: a chmod-000 directory
    // is one `remove_dir_all` cannot descend, so leaving it would turn the
    // reclaim into a reported failure. The removal itself is the guard's.
    #[cfg(unix)]
    if let Some(dir) = denied {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
            .expect("restore the directory the guard has to reclaim");
    }
}

#[test]
fn real_docker_fails_locally_without_ever_saying_a_container_is_gone() {
    let trace = ContainerTrace::recording();
    if let Err(reason) = docker_gate(
        "real_docker_fails_locally_without_ever_saying_a_container_is_gone",
        trace,
    ) {
        return skipped(&reason);
    }

    let tree = scratch("local-failure-phrases");
    let root = tree.path();
    let target = "upstroke-c";
    let phrases = [
        "no such container",
        "no such object",
        "no such volume",
        "worker is not running",
        "removal is already in progress",
        &format!("{target} no such container"),
    ];
    let mut measured = 0_usize;
    for phrase in phrases {
        let certs = root.join(phrase);
        fs::create_dir_all(&certs).expect("a certificate directory named for the phrase");
        for (what, args) in [
            ("observe", vec!["container", "inspect", target]),
            ("stop", vec!["kill", target]),
            ("remove", vec!["rm", "--force", "--volumes", target]),
            ("listing", vec!["ps", "--all"]),
        ] {
            let mut spec = CommandSpec::new(super::DOCKER_PROGRAM);
            for arg in args {
                spec = spec.arg(arg);
            }
            let output = host::test_support::build_command(&spec)
                .env("DOCKER_TLS_VERIFY", "1")
                .env("DOCKER_CERT_PATH", &certs)
                .env("DOCKER_HOST", "tcp://127.0.0.1:2376")
                .output()
                .expect("docker starts");
            assert!(
                !output.status.success(),
                "[{phrase}/{what}] the CLI succeeded with no TLS material"
            );
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            assert!(
                stderr.contains(phrase),
                "[{phrase}/{what}] the CLI no longer quotes the path it could not read, so this \
                 measurement no longer reproduces the finding: {stderr:?}"
            );
            assert!(
                !super::is_absent(target, &stderr),
                "[{phrase}/{what}] a local CLI failure established an absent container: {stderr:?}"
            );
            assert_eq!(
                super::stop_answer(target, &stderr),
                None,
                "[{phrase}/{what}] {stderr:?}"
            );
            assert_eq!(
                super::removal_answer(target, &stderr),
                None,
                "[{phrase}/{what}] {stderr:?}"
            );
            let failed = |operation| {
                Err(RuntimeError::Failed {
                    operation,
                    detail: stderr.clone(),
                })
            };
            let refused = |operation| -> Result<Settled, RuntimeError> {
                Err(RuntimeError::Failed {
                    operation,
                    detail: stderr.clone(),
                })
            };
            assert_eq!(
                super::settle_stop(target, failed(RuntimeOp::Stop), never_observed),
                refused(RuntimeOp::Stop),
                "[{phrase}/{what}] {stderr:?}"
            );
            assert_eq!(
                super::settle_remove(target, failed(RuntimeOp::Remove), never_observed),
                refused(RuntimeOp::Remove),
                "[{phrase}/{what}] {stderr:?}"
            );
            measured += 1;
        }
    }
    assert_eq!(
        measured,
        phrases.len() * 4,
        "every phrase was measured against every command"
    );
}

#[test]
fn real_docker_lists_the_state_the_settlement_observation_reads() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_lists_the_state_the_settlement_observation_reads",
        trace,
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = format!("upstroke-r6-listing-{}", std::process::id());
    let longer = format!("{name}-longer");
    let spec = |name: &str| CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "sleep 30".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    for existing in [&name, &longer] {
        let _ = docker.remove(existing);
    }

    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Gone,
        "a listing that succeeded and holds nothing is the daemon saying the container is gone"
    );

    docker
        .create(CoveredCreate::without_a_reaper(&spec(&name)))
        .expect("created");
    docker
        .create(CoveredCreate::without_a_reaper(&spec(&longer)))
        .expect("the colliding name created");
    docker
        .start(CoveredStart::without_a_reaper(&longer))
        .expect("the colliding name started");

    let listing = docker
        .raw(
            RuntimeOp::Observe,
            &name,
            &[
                "ps",
                "--all",
                "--filter",
                &format!("name={name}"),
                "--format",
                super::CONTAINER_STATE_FORMAT,
            ],
        )
        .expect("the daemon lists");
    assert!(
        listing.lines().count() >= 2,
        "the filter no longer matches the longer name, so the exact comparison is untested \
         here: {listing:?}"
    );
    assert_eq!(super::listed_state(&listing, &name), Some("created"));
    assert_eq!(super::listed_state(&listing, &longer), Some("running"));
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Exited,
        "a created container holds no process"
    );
    assert_eq!(
        docker
            .observe(&longer, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Running
    );

    docker
        .start(CoveredStart::without_a_reaper(&name))
        .expect("started");
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Running
    );
    assert_eq!(
        docker.stop(&name, StopMode::Kill).expect("killed"),
        Settled::ProcessGone
    );
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Exited
    );
    assert_eq!(
        docker.stop(&name, StopMode::Kill).expect(
            "a second kill is the daemon's `is not running`, established against its own listing"
        ),
        Settled::ProcessGone
    );

    for existing in [&name, &longer] {
        assert_eq!(
            docker.remove(existing).expect("removed"),
            Settled::ProcessGone
        );
        assert_eq!(
            docker
                .observe(existing, QuestionBound::Runtime)
                .expect("reachable"),
            Liveness::Gone
        );
    }
}

#[test]
#[ignore = "spawned as a subprocess by the_production_lock_probe_sees_a_lock_another_process_holds"]
fn container_lock_probe_child_holds_the_run() {
    let public = PathBuf::from(std::env::var("UPSTROKE_TEST_LOCK_DIR").expect("run dir"));
    let ready = PathBuf::from(std::env::var("UPSTROKE_TEST_READY").expect("readiness path"));
    let _held = crate::rundir::RunLock::acquire(&public).expect("the child takes the run lock");
    fs::write(&ready, b"held").expect("say the lock is held");
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn the_production_lock_probe_sees_a_lock_another_process_holds() {
    let tree = scratch("lock-probe-held");
    let root = tree.path();
    let paths =
        crate::rundir::RunPaths::with_private_root(root, "01KZRN48A4ZK3AEDST3RJ8HMA4", root);
    paths.create().expect("the run directories");
    let ready = root.join("held");
    let probe = super::runtime::LockProbe;

    assert!(
        !probe.is_running(&paths.public),
        "a run nobody is driving reads as live"
    );

    let exe = std::env::current_exe().expect("test binary");
    let spec = CommandSpec::new(exe.to_string_lossy().into_owned())
        .arg("--exact")
        .arg("runner::container::tests::container_lock_probe_child_holds_the_run")
        .arg("--ignored");
    let mut child = host::test_support::build_command(&spec)
        .env("UPSTROKE_TEST_LOCK_DIR", &paths.public)
        .env("UPSTROKE_TEST_READY", &ready)
        .spawn()
        .expect("spawn the owner process");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !ready.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the owner process never took the lock"
        );
        assert!(
            child.try_wait().expect("child status").is_none(),
            "the owner process ended before taking the lock"
        );
        std::thread::yield_now();
    }

    let started = std::time::Instant::now();
    assert!(
        probe.is_running(&paths.public),
        "a run another process is really driving reads as dead, so a foreign census would kill \
         its containers"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "the probe took {elapsed:?} on a held lock; a census that waits on a live neighbour \
         stalls every write command"
    );

    let _ = child.kill();
    let _ = child.wait();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while probe.is_running(&paths.public) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lock was still held long after its owner died"
        );
        std::thread::yield_now();
    }
}

#[test]
fn discarding_a_role_view_twice_converges() {
    let trace = ContainerTrace::recording();
    let view: &dyn GitView = &super::view::RoleGitView::new(trace.clone());
    let tree = scratch("role-view-twice");
    let root = tree.path();
    let path = root.join("views").join("upstroke-k-r-i-h");
    fs::create_dir_all(path.join("objects").join("pack")).expect("a view with depth");
    fs::write(path.join("HEAD"), b"0000\n").expect("a file in it");

    view.discard(&path).expect("the first reclaimer");
    assert!(!path.exists());
    view.discard(&path)
        .expect("the second reclaimer must converge, not refuse");
    assert!(!path.exists());
}

#[test]
#[cfg(unix)]
fn a_role_view_that_cannot_be_removed_refuses_and_records_nothing() {
    use std::os::unix::fs::PermissionsExt as _;

    let trace = ContainerTrace::recording();
    let view: &dyn GitView = &super::view::RoleGitView::new(trace.clone());
    let tree = scratch("role-view-protected");
    let root = tree.path();
    let parent = root.join("views");
    let path = parent.join("upstroke-k-r-i-h");
    fs::create_dir_all(&path).expect("the view");
    fs::write(path.join("HEAD"), b"0000\n").expect("a file in it");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).expect("clear the write bit");
    if fs::remove_dir_all(&path).is_ok() {
        let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o755));
        return;
    }

    let error = view
        .discard(&path)
        .expect_err("a view that is still there must not be reported discarded");
    assert!(
        matches!(error, UpstrokeError::Io { .. }),
        "the refusal must carry the IO error that stopped it: {error:?}"
    );
    assert!(
        path.exists(),
        "the fixture's premise: the view is still there"
    );
    assert!(
        !trace
            .rendered()
            .iter()
            .any(|entry| entry.contains("discard")),
        "a view that was not removed was recorded as discarded, so the census would remove the \
         intent that names it and leave R19 residue nothing can reclaim: {:#?}",
        trace.rendered()
    );

    let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o755));
}

#[cfg(windows)]
fn windows_posix_delete_pending(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileDispositionInfoEx, SetFileInformationByHandle,
    };

    let handle = fs::File::options()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .expect("open the name for deletion, as the winner's last step does");
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    let size = u32::try_from(size_of::<FILE_DISPOSITION_INFO_EX>()).expect("a small struct");
    // SAFETY: `handle` is open for the duration of the call, `disposition` is a
    // fully initialised `FILE_DISPOSITION_INFO_EX` and `size` is its size, which
    // is the contract `FileDispositionInfoEx` documents.
    let set = unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const disposition).cast(),
            size,
        )
    };
    assert_ne!(
        set,
        0,
        "mark the name delete-pending: {}",
        std::io::Error::last_os_error()
    );
    let error = fs::File::options()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .expect_err("premise: while the marking handle is open the name is still present");
    assert_eq!(
        error.raw_os_error(),
        Some(5),
        "premise: the loser's own open of a delete-pending name answers ERROR_ACCESS_DENIED, \
         not {error}"
    );
    handle
}

#[test]
#[cfg(windows)]
fn windows_a_view_whose_remover_stalls_delete_pending_converges_once_the_stall_ends() {
    let views: [(&str, Box<dyn GitView>); 2] = [
        (
            "disposable",
            Box::new(DisposableDirView::new(ContainerTrace::recording())),
        ),
        (
            "role",
            Box::new(super::view::RoleGitView::new(ContainerTrace::recording())),
        ),
    ];
    for (tag, view) in views {
        let tree = scratch(&format!("stalled-remover-{tag}"));
        let root = tree.path();
        let path = root.join("views").join("upstroke-k-r-i-h");
        fs::create_dir_all(&path).expect("an orphan view, empty as the census seeds it");
        let pending = windows_posix_delete_pending(&path);

        let mut outcome = None;
        let schedule = windows_stall_then_release(pending, || outcome = Some(view.discard(&path)));

        outcome.expect("the discard ran").unwrap_or_else(|error| {
            panic!(
                "[{tag}] the loser of a removal race refused after {} failed attempts \
                     instead of waiting out a winner stalled between marking the name and \
                     closing its handle: {error}",
                schedule.len()
            )
        });
        windows_assert_converged_through_the_wait(tag, &schedule);
        assert!(
            !path.exists(),
            "[{tag}] the view is gone once the stall ends"
        );
    }
}

#[test]
fn real_docker_creates_an_absent_named_volume_rather_than_refusing() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_creates_an_absent_named_volume_rather_than_refusing",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-r3b-implicit-volume";
    let volume = "upstroke-r3b-absent-credential-volume";
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        volume,
        &["volume", "rm", "--force", volume],
    );
    assert!(
        !docker.volume_present(volume).expect("reachable"),
        "the fixture could not clear `{volume}`, so the measurement below would be vacuous"
    );

    let created = docker.raw(
        RuntimeOp::Create,
        name,
        &[
            "create",
            "--name",
            name,
            "--mount",
            &format!("type=volume,source={volume},target=/upstroke/credentials/codex"),
            &image.id,
            "/bin/sh",
            "-c",
            "exit 0",
        ],
    );
    let now_present = docker.volume_present(volume).unwrap_or(false);
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        volume,
        &["volume", "rm", "--force", volume],
    );

    created.expect("`docker create` accepts a volume name it does not hold");
    assert!(
        now_present,
        "the daemon refused to create the absent volume, which would make \
         `expect_mounted_volumes_present` unnecessary — if this ever fails, re-derive \
         `PR6-ACCT-001` against this docker version before deleting anything"
    );
}

#[test]
fn real_docker_prints_the_transcribed_removal_in_progress_diagnostic() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_prints_the_transcribed_removal_in_progress_diagnostic",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-r3b-removal-race";
    let mut observed: Option<String> = None;
    for _ in 0..4 {
        let _ = docker.remove(name);
        docker
            .raw(
                RuntimeOp::Create,
                name,
                &[
                    "create",
                    "--name",
                    name,
                    &image.id,
                    "/bin/sh",
                    "-c",
                    "dd if=/dev/zero of=/big bs=1M count=800 2>/dev/null; sleep 5",
                ],
            )
            .expect("created");
        docker.raw(RuntimeOp::Start, name, &["start", name]).ok();
        std::thread::sleep(std::time::Duration::from_millis(1_500));

        let answers: Vec<Result<String, RuntimeError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        DockerCli::new(ContainerTrace::off()).raw(
                            RuntimeOp::Remove,
                            name,
                            &["rm", "--force", "--volumes", name],
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a racer panicked"))
                .collect()
        });
        observed = answers.into_iter().find_map(|answer| match answer {
            Err(RuntimeError::Failed { detail, .. })
                if detail
                    .to_ascii_lowercase()
                    .contains(super::REMOVAL_IN_PROGRESS) =>
            {
                Some(detail)
            }
            _ => None,
        });
        if observed.is_some() {
            break;
        }
    }
    let _ = docker.remove(name);

    let Some(detail) = observed else {
        return no_image(
            "no `docker rm` lost the race after four rounds, so the removal-in-progress \
             diagnostic was not measured on this machine and these tests never pull (non_goals[1])",
        );
    };
    assert!(
        detail
            .to_ascii_lowercase()
            .contains(super::REMOVAL_IN_PROGRESS),
        "the daemon's answer is `{detail}`, and the transcribed shape is \
         `{}`",
        super::REMOVAL_IN_PROGRESS
    );
    assert!(
        detail.contains("removal of container"),
        "the daemon's answer changed shape: {detail}"
    );
    assert_eq!(
        super::settle_remove(
            name,
            Err(RuntimeError::Failed {
                operation: RuntimeOp::Remove,
                detail: detail.clone(),
            }),
            never_observed,
        ),
        Ok(Settled::RemovalInProgress),
        "the loser of a real removal race must continue without claiming the process gone: \
         {detail}"
    );
}

/// G7's container capability observation (root direction `ecf15a9c`, contract version 2 under
/// root audit 2). E0 and P1-P5 run in order under their gates through the product's process
/// path; every endpoint-sensitive answer is reduced in memory; the binding names the source,
/// the test binary and the allowlisted CI fields. The record's own decoder must accept the
/// frame before a byte is printed. Every capability class passes; an unresolved process, a
/// binding failure or a refused record fails the test with no record printed.
#[test]
#[ignore = "container capability observation record: run only by CI's observation step, which \
            selects it by its exact name after the native host acceptance record"]
fn container_capability_record() {
    use std::io::Write as _;

    let binding = capability_binding();
    let mut observer = CapabilityObserver::default();
    let (selectors, class, reason) = capability_observe(&mut observer);
    let record = capability_record(binding, selectors, &observer, class, reason);
    let bytes =
        serde_json::to_vec(&record).expect("OBSERVER_INTEGRITY_FAILURE: the record serializes");
    let frame = capability_frame(&bytes);
    match capability_decode(&frame) {
        Ok(decoded) => assert!(
            decoded == record,
            "OBSERVER_INTEGRITY_FAILURE: the record's own decoder reconstructed another record"
        ),
        Err(refusal) => panic!(
            "OBSERVER_INTEGRITY_FAILURE: the record's own decoder refused it ({}); no record is \
             printed",
            refusal.0
        ),
    }
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(frame.as_bytes())
        .expect("the record reaches stdout");
    stdout.flush().expect("the record is flushed");
}

/// One control. This test binary runs exactly `container_capability_record` as a child,
/// through the product's bounded process path, with a fake `docker` first on a test-owned
/// `PATH` -- or, with no fake, a `PATH` holding only a `git` wrapper -- and with the Docker
/// selectors, the CI fields and `UPSTROKE_REQUIRE_DOCKER` removed and only `selectors` set.
/// The child must pass; its stream and frame are read with the record's own decoder.
#[cfg(unix)]
fn capability_control(
    tag: &str,
    fake: Option<&str>,
    selectors: &[(&str, &str)],
) -> CapabilityControl {
    let tree = scratch(tag);
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the control's program directory");
    let log = tree.path().join("docker-invocations");
    let path = if let Some(script) = fake {
        super::write_program_in_its_own_process(&bin.join(super::DOCKER_PROGRAM), script);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the fake first")
    } else {
        let git = crate::util::find_program("git").expect("git on this process's PATH");
        let git = git.to_str().expect("a UTF-8 path to git");
        assert!(
            !git.contains('\''),
            "a path to git a single-quoted shell word can carry: {git}"
        );
        super::write_program_in_its_own_process(
            &bin.join("git"),
            &format!("#!/bin/sh\nexec '{git}' \"$@\"\n"),
        );
        bin.clone().into_os_string()
    };
    let exe = std::env::current_exe().expect("this test binary");
    let spec = CommandSpec::new(exe.to_string_lossy())
        .arg(CAPABILITY_TEST)
        .arg("--exact")
        .arg("--ignored")
        .arg("--nocapture")
        .arg("--test-threads=2");
    let mut child = host::test_support::build_command(&spec);
    for name in CAPABILITY_SELECTORS.iter().chain(&CAPABILITY_CI_VARIABLES) {
        child.env_remove(name);
    }
    child
        .env_remove("UPSTROKE_REQUIRE_DOCKER")
        .env("PATH", &path)
        .env("UPSTROKE_TEST_FAKE_DOCKER_LOG", &log);
    for (name, value) in selectors {
        child.env(name, value);
    }
    let output = match crate::agent::proc::run_with_timeout_classified(
        crate::topology::effects::ProcessSite::Spawn,
        crate::topology::effects::ProcessSite::Terminate,
        child,
        &[],
        None,
        CAPABILITY_CONTROL_BOUND,
        &[],
        &|| false,
        &mut crate::agent::proc::NoHooks,
    ) {
        Ok(output) => output,
        Err(failure) => panic!(
            "[{tag}] the child observation did not run: {:?}",
            failure.fate
        ),
    };
    assert!(
        output.code == Some(0) && !output.timed_out && !output.output_limited,
        "[{tag}] the child observation did not pass: exit {:?}, timed out {}, limited {}\n\
         stdout:\n{}\nstderr:\n{}",
        output.code,
        output.timed_out,
        output.output_limited,
        output.stdout,
        output.stderr
    );
    if let Err(refusal) = capability_stream_verdict(&output.stdout) {
        panic!(
            "[{tag}] the child's stream: {}\nstdout:\n{}",
            refusal.0, output.stdout
        );
    }
    let record = capability_decode(&output.stdout)
        .unwrap_or_else(|refusal| panic!("[{tag}] the child's record: {}", refusal.0));
    let text = serde_json::to_string(&record).expect("the decoded record serializes");
    let invocations = fs::read_to_string(&log)
        .ok()
        .map(|log| log.lines().map(str::to_owned).collect());
    CapabilityControl {
        stdout: output.stdout,
        stderr: output.stderr,
        record,
        text,
        invocations,
    }
}

#[cfg(test)]
mod capabilities;
#[cfg(test)]
mod capability_codec;
#[cfg(test)]
mod capability_protocol;
#[cfg(test)]
mod censuses;
#[cfg(test)]
mod client;
#[cfg(test)]
mod fake_runtime;
#[cfg(test)]
mod funnel_and_intents;
#[cfg(test)]
mod racing_and_helpers;
#[cfg(test)]
mod reclaim;

use capabilities::{
    CapabilityObserver, capability_observe, capability_record, capability_validate,
};
use capability_codec::*;
use capability_protocol::*;
use censuses::walk;
use racing_and_helpers::*;
pub(super) use racing_and_helpers::{RacingPerformed, note_racing_attempt, note_racing_performed};

#[test]
fn the_fake_can_report_an_image_id_that_differs_from_the_one_create_asked_for() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace);
    runtime.add_image(IMAGE_ID, None);
    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };

    let honest = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    assert_eq!(honest.reported_image_id, IMAGE_ID);
    runtime.remove(&spec.name).expect("removed");

    runtime.substitute_reported_image_id(&spec.name, OTHER_IMAGE_ID);
    let substituted = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    assert_eq!(substituted.reported_image_id, OTHER_IMAGE_ID);
    assert_ne!(
        substituted.reported_image_id, spec.image_id,
        "the reported id and the requested id are separate inputs; if this ever \
         becomes impossible, every image-verification test in this slice is vacuous"
    );

    let held = runtime.container(&spec.name).expect("held");
    assert_eq!(held.requested_image_id, IMAGE_ID);
    assert_eq!(held.reported_image_id, OTHER_IMAGE_ID);
}

#[test]
fn volume_presence_is_a_toggle_and_absence_refuses_a_create() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace);
    runtime.add_image(IMAGE_ID, None);
    assert!(
        !runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );
    runtime.add_volume("upstroke-claude");
    assert!(
        runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );
    runtime.remove_volume("upstroke-claude");
    assert!(
        !runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );

    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: vec![Mount::Volume {
            name: "upstroke-claude".to_owned(),
            target: "/home/upstroke/.claude".to_owned(),
            read_only: false,
        }],
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let refused = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect_err("an absent volume refuses");
    assert!(!refused.is_unreachable(), "the runtime answered; it failed");
    runtime.add_volume("upstroke-claude");
    assert!(
        runtime
            .create(CoveredCreate::without_a_reaper(&spec))
            .is_ok(),
        "and present, it creates"
    );
}

#[test]
fn the_availability_toggle_is_per_operation_so_ps_can_answer_while_inspect_cannot() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);
    runtime.set_unreachable(RuntimeOp::InspectImageById);

    assert_eq!(
        runtime
            .containers_with_label(LABEL_PRIVATE_ROOT, "/srv/private")
            .expect("ps is reachable"),
        Vec::new()
    );
    let error = runtime
        .image_by_id(IMAGE_ID)
        .expect_err("inspect is unreachable");
    assert!(error.is_unreachable());
    assert_eq!(error.operation(), RuntimeOp::InspectImageById);

    runtime.set_all_unreachable();
    let unreachable: BTreeSet<RuntimeOp> = RuntimeOp::ALL
        .iter()
        .filter(|op| match op {
            RuntimeOp::Probe => runtime.probe().is_err(),
            RuntimeOp::InspectImageByReference => runtime.image_by_reference("x").is_err(),
            RuntimeOp::InspectImageById => runtime.image_by_id("x").is_err(),
            RuntimeOp::InspectVolume => runtime.volume_present("x").is_err(),
            RuntimeOp::ListByLabel => runtime.containers_with_label("k", "v").is_err(),
            RuntimeOp::Observe => runtime.observe("x", QuestionBound::Runtime).is_err(),
            RuntimeOp::Collect => runtime.collect("x").is_err(),
            RuntimeOp::Create => runtime
                .create(CoveredCreate::without_a_reaper(&CreateSpec {
                    name: "x".to_owned(),
                    image_id: IMAGE_ID.to_owned(),
                    labels: BTreeMap::new(),
                    mounts: Vec::new(),
                    env: Vec::new(),
                    command: Vec::new(),
                    workdir: None,
                    read_only_root: true,
                    user: None,
                    open_stdin: false,
                }))
                .is_err(),
            RuntimeOp::Start => runtime.start(CoveredStart::without_a_reaper("x")).is_err(),
            RuntimeOp::Stop => runtime.stop("x", StopMode::Kill).is_err(),
            RuntimeOp::Remove => runtime.remove("x").is_err(),
        })
        .copied()
        .collect();
    assert_eq!(
        unreachable.len(),
        RuntimeOp::ALL.len(),
        "every operation of the seam has to be able to report unreachability, \
         or a refusal that depends on one of them cannot be written"
    );
    assert_eq!(RuntimeOp::ALL.len(), 11);
}

#[test]
fn the_call_log_is_ordered_and_holds_every_operation() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    runtime.add_image(IMAGE_ID, None);
    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    runtime.probe().expect("reachable");
    runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    runtime
        .start(CoveredStart::without_a_reaper(&spec.name))
        .expect("started");
    runtime.stop(&spec.name, StopMode::Kill).expect("stopped");
    runtime
        .observe(&spec.name, QuestionBound::Runtime)
        .expect("observed");
    runtime.remove(&spec.name).expect("removed");

    assert_eq!(
        runtime.calls(),
        vec![
            RuntimeOp::Probe,
            RuntimeOp::Create,
            RuntimeOp::Start,
            RuntimeOp::Stop,
            RuntimeOp::Observe,
            RuntimeOp::Remove,
        ],
        "the call log is a sequence; a set would hold none of this slice's orderings"
    );
    assert_eq!(
        trace.rendered().first().map(String::as_str),
        Some("rt:probe:daemon")
    );
}
