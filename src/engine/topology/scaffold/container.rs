use super::wide::durable_repo_key;
use super::*;

pub(in crate::engine::topology) struct DurableIdentity {
    pub(in crate::engine::topology) incarnation: String,
    pub(in crate::engine::topology) runner: Option<RunnerPolicy>,
}

pub(in crate::engine::topology) struct ResumingOver<'a> {
    pub(in crate::engine::topology) runtime:
        &'a dyn crate::runner::container::runtime::ContainerRuntime,
    pub(in crate::engine::topology) liveness:
        &'a dyn crate::runner::container::runtime::OwnerLiveness,
    pub(in crate::engine::topology) preflight:
        &'a dyn crate::runner::container::resolve::RunnerPreflight,
    pub(in crate::engine::topology) awaits_release: bool,
}

pub(in crate::engine::topology) const CONTAINER_IMAGE_REFERENCE: &str =
    "ghcr.io/example/upstroke-runner:concurrent";

pub(in crate::engine::topology) const CONTAINER_IMAGE_ID: &str =
    "sha256:5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

pub(in crate::engine::topology) const CONTAINER_IMAGE_DIGEST: &str =
    "sha256:5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b";

pub(in crate::engine::topology) const WORKER_VOLUME: &str = "upstroke-credentials-claude-code";

pub(in crate::engine::topology) const REVIEWER_VOLUME: &str = "upstroke-credentials-copilot";

pub(in crate::engine::topology) fn container_policy() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(crate::topology::events::ImageIdentity {
            reference: CONTAINER_IMAGE_REFERENCE.to_owned(),
            id: CONTAINER_IMAGE_ID.to_owned(),
            digest: Some(CONTAINER_IMAGE_DIGEST.to_owned()),
        }),
        credential_volumes: Some(
            [(AGENT, WORKER_VOLUME), (REVIEW_AGENT, REVIEWER_VOLUME)]
                .into_iter()
                .map(|(agent, volume)| (agent.to_owned(), volume.to_owned()))
                .collect(),
        ),
        mounts: Vec::new(),
    }
}

pub(in crate::engine::topology) fn container_host() -> crate::runner::container::FakeRuntime {
    let host = crate::runner::container::FakeRuntime::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    );
    host.add_image(CONTAINER_IMAGE_ID, Some(CONTAINER_IMAGE_DIGEST));
    host.tag(CONTAINER_IMAGE_REFERENCE, CONTAINER_IMAGE_ID);
    host.add_volume(WORKER_VOLUME);
    host.add_volume(REVIEWER_VOLUME);
    host
}

fn image_environment() -> crate::runner::container::env::ContainerEnvironment {
    crate::runner::container::env::ContainerEnvironment::from_image(vec![
        (
            "PATH".to_owned(),
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".to_owned(),
        ),
        ("HOME".to_owned(), "/root".to_owned()),
    ])
}

pub(in crate::engine::topology) fn container_runner(
    identity: crate::runner::container::exec::RunIdentity,
    repo_root: &Path,
    runtime: Box<dyn crate::runner::container::runtime::ContainerRuntime>,
    poll: Duration,
) -> crate::runner::container::exec::ContainerRunner {
    crate::runner::container::exec::ContainerRunner::new(
        container_policy(),
        identity,
        repo_root,
        crate::runner::container::resolve::fixtures::plain_checkout(&repo_root.join(".git")),
        image_environment(),
        runtime,
    )
    .expect("the recorded container policy builds a runner")
    .with_view(Box::new(crate::runner::container::DisposableDirView::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    )))
    .with_poll(poll)
}

fn exit_zero() -> crate::runner::container::runtime::ContainerExecution {
    crate::runner::container::runtime::ContainerExecution {
        exit_code: Some(0),
        stdout: Vec::new(),
        stderr: Vec::new(),
        output_limited: false,
    }
}

fn launched_invocation(launch: &crate::runner::container::Launch<'_>) -> Option<InvocationId> {
    launch
        .labels
        .get(crate::runner::container::intent::LABEL_INVOCATION)
        .and_then(|rendered| InvocationId::parse(rendered).ok())
}

pub(in crate::engine::topology) fn exiting() -> crate::runner::container::StartPolicy {
    Arc::new(|_: &crate::runner::container::Launch<'_>| {
        crate::runner::container::Start::Exit(exit_zero())
    })
}

pub(in crate::engine::topology) fn exiting_probes() -> crate::runner::container::StartPolicy {
    Arc::new(|launch: &crate::runner::container::Launch<'_>| {
        if matches!(
            launched_invocation(launch),
            Some(InvocationId::Probe { .. })
        ) {
            crate::runner::container::Start::Exit(exit_zero())
        } else {
            crate::runner::container::Start::Hold
        }
    })
}

type Expected = Arc<Mutex<std::collections::BTreeMap<String, RunnerRequest>>>;

fn played_by(
    double: Arc<RecordingRunner>,
    expected: Expected,
) -> crate::runner::container::StartPolicy {
    Arc::new(move |launch: &crate::runner::container::Launch<'_>| {
        let request = launch
            .labels
            .get(crate::runner::container::intent::LABEL_INVOCATION)
            .and_then(|rendered| {
                expected
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(rendered)
            });
        let Some(request) = request else {
            return crate::runner::container::Start::Hold;
        };
        let double = Arc::clone(&double);
        crate::runner::container::Start::Run(Box::new(move |kill: Cancellation| {
            match double.run_blocking_with(&request, RunnerCall::new(kill)) {
                Ok(output) => crate::runner::container::runtime::ContainerExecution {
                    exit_code: output.code,
                    stdout: output.stdout.into_bytes(),
                    stderr: output.stderr.into_bytes(),
                    output_limited: false,
                },
                Err(error) => crate::runner::container::runtime::ContainerExecution {
                    exit_code: None,
                    stdout: Vec::new(),
                    stderr: error.to_string().into_bytes(),
                    output_limited: false,
                },
            }
        }))
    })
}

pub(in crate::engine::topology) struct Contained {
    runner: crate::runner::container::exec::ContainerRunner,
    expected: Expected,
}

impl Runner for Contained {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        self.expected
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request.invocation.render(), request.clone());
        self.runner.run(request, call)
    }
}

impl WideEnv {
    pub(in crate::engine::topology) fn identity(
        &self,
        incarnation: &str,
    ) -> crate::runner::container::exec::RunIdentity {
        crate::runner::container::exec::RunIdentity {
            private_root: self.fixture.private.clone(),
            run_id: crate::workspace_manager::fixture::RUN_ID.to_owned(),
            run_dir: self.paths.public.clone(),
            incarnation: incarnation.to_owned(),
            repo_key: durable_repo_key(&self.fixture).as_str().to_owned(),
        }
    }

    pub(in crate::engine::topology) fn contained(
        &self,
        host: &crate::runner::container::FakeRuntime,
        incarnation: &str,
    ) -> Arc<Contained> {
        let expected: Expected = Arc::default();
        let runtime = host
            .acting_as(incarnation)
            .starting(played_by(Arc::clone(&self.runner), Arc::clone(&expected)));
        Arc::new(Contained {
            runner: container_runner(
                self.identity(incarnation),
                &self.fixture.base,
                Box::new(runtime),
                Duration::from_millis(2),
            ),
            expected,
        })
    }

    pub(in crate::engine::topology) fn pipelines_over(
        &self,
        runner: Arc<dyn Runner>,
    ) -> super::super::coordinator::PipelineSeams {
        super::super::coordinator::PipelineSeams {
            runner,
            ..self.pipelines()
        }
    }

    pub(in crate::engine::topology) fn seams_over<'a>(
        &'a self,
        runner: &'a dyn Runner,
    ) -> super::super::run::RunSeams<'a> {
        super::super::run::RunSeams {
            runner,
            ..self.seams()
        }
    }
}

pub(in crate::engine::topology) struct Served {
    child: Arc<crate::workspace_manager::fixture::LinkedChild>,
    events: std::sync::mpsc::Receiver<serde_json::Value>,
    daemon: Option<std::thread::JoinHandle<Vec<String>>>,
    stderr: PathBuf,
}

impl Served {
    pub(in crate::engine::topology) fn spawn(
        test: &str,
        env: &[(&str, &std::ffi::OsStr)],
        stderr: &Path,
        runtime: crate::runner::container::FakeRuntime,
    ) -> Self {
        let (child, lines) =
            crate::workspace_manager::fixture::LinkedChild::spawn(test, env, stderr);
        let (sent, events) = std::sync::mpsc::channel();
        let link = Arc::clone(&child);
        let daemon = std::thread::Builder::new()
            .name(
                std::thread::current()
                    .name()
                    .unwrap_or("served-child")
                    .to_owned(),
            )
            .spawn(move || runtime.serve(&lines, &link, &sent))
            .expect("start the daemon serving the child");
        Self {
            child,
            events,
            daemon: Some(daemon),
            stderr: stderr.to_path_buf(),
        }
    }

    pub(in crate::engine::topology) fn event(&self, what: &str) -> serde_json::Value {
        match self
            .events
            .recv_timeout(crate::workspace_manager::fixture::LINK_BOUND)
        {
            Ok(event) => event,
            Err(error) => panic!(
                "{what}: the child sent no event ({error}); its stderr:\n{}",
                self.stderr()
            ),
        }
    }

    pub(in crate::engine::topology) fn kill(&self) -> std::process::ExitStatus {
        self.child.kill()
    }

    pub(in crate::engine::topology) fn exited(&self, what: &str) -> std::process::ExitStatus {
        self.child
            .wait_within(crate::workspace_manager::fixture::LINK_BOUND)
            .unwrap_or_else(|| {
                panic!(
                    "{what}: the child did not end within {:?}; its stderr:\n{}",
                    crate::workspace_manager::fixture::LINK_BOUND,
                    self.stderr()
                )
            })
    }

    pub(in crate::engine::topology) fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr).unwrap_or_default()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.join();
        }
    }
}

pub(in crate::engine::topology) struct ParentSide {
    link: Arc<crate::workspace_manager::fixture::ParentLink>,
}

impl ParentSide {
    pub(in crate::engine::topology) fn attach() -> Self {
        Self {
            link: crate::workspace_manager::fixture::ParentLink::attach(),
        }
    }

    pub(in crate::engine::topology) fn event(&self, event: &serde_json::Value) {
        self.link
            .send(&format!("{}{event}", crate::runner::container::CHILD_EVENT));
    }

    pub(in crate::engine::topology) fn runtime(&self) -> crate::runner::container::LinkedRuntime {
        crate::runner::container::LinkedRuntime::over(Arc::clone(&self.link))
    }
}
