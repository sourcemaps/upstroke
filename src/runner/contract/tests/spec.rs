use super::*;

#[test]
fn command_spec_carries_exactly_the_four_frozen_fields() {
    let spec = CommandSpec::new("claude")
        .arg("-p")
        .env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "8000")
        .stdin(b"prompt".to_vec());
    assert_eq!(spec.program, "claude");
    assert_eq!(spec.args, vec!["-p".to_owned()]);
    assert_eq!(
        spec.env,
        vec![(
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_owned(),
            "8000".to_owned()
        )]
    );
    assert_eq!(spec.stdin, b"prompt".to_vec());
}

pub(super) fn assert_payload_independent_of_arguments() {
    use crate::agent::bin::Invocation;

    fn run(agent: &str, resume: Option<&str>) -> crate::agent::TaskRun {
        crate::agent::TaskRun {
            prompt: "Do the thing.".to_owned(),
            profile: crate::ir::WorkerProfile {
                name: "impl-mid".to_owned(),
                agent: agent.to_owned(),
                model: "a-model".to_owned(),
                pool: "a-pool".to_owned(),
                permissions: crate::ir::PermissionMode::ReadOnly,
                effort: Some(crate::ir::Effort::Medium),
                max_turns: Some(30),
                extra_args: Vec::new(),
            },
            workspace: PathBuf::from("."),
            gate_cmds: Vec::new(),
            resume_session: resume.map(str::to_owned),
            settings_path: None,
            ordered_artifacts: Vec::new(),
        }
    }

    let mut argument_vectors: Vec<Vec<String>> = vec![
        vec!["--version".to_owned()],
        vec!["--help".to_owned()],
        vec!["exec".to_owned(), "--help".to_owned()],
        vec![
            "exec".to_owned(),
            "--ignore-user-config".to_owned(),
            "--strict-config".to_owned(),
            "-c".to_owned(),
            "model_reasoning_effort=xhigh".to_owned(),
        ],
        vec!["login".to_owned(), "status".to_owned()],
        vec!["debug".to_owned(), "models".to_owned()],
        Vec::new(),
        vec!["app-server".to_owned()],
    ];
    for id in ["claude-code", "codex", "copilot", "antigravity"] {
        for resume in [None, Some("session-1")] {
            argument_vectors.push(match id {
                "claude-code" => crate::agent::claude::build_args(&run(id, resume)),
                "codex" => {
                    crate::agent::codex::build_args(&run(id, resume)).expect("valid fixture")
                }
                "antigravity" => {
                    crate::agent::antigravity::build_args(&run(id, resume)).expect("valid fixture")
                }
                _ => crate::agent::copilot::build_args(&run(id, resume)),
            });
        }
    }
    assert!(
        argument_vectors.len() >= 16,
        "the argument vectors are production's own: {}",
        argument_vectors.len()
    );
    assert!(
        argument_vectors
            .iter()
            .any(|args| args.first().is_some_and(|arg| arg == "--version")),
        "a probe's argument vector must be among them, or the claim is untested"
    );
    assert!(
        argument_vectors
            .iter()
            .any(|args| args.first().is_some_and(|arg| arg == "exec")),
        "and a work command's"
    );

    let invocation = Invocation::at(if cfg!(windows) {
        r"C:\nowhere\claude.cmd"
    } else {
        "/nowhere/claude"
    });
    type Payload = (Vec<(String, String)>, Vec<u8>);
    let mut payloads: Vec<Payload> = Vec::new();
    for args in &argument_vectors {
        let spec = invocation.spec(args).expect("a Unicode path");
        assert_eq!(&spec.args, args, "the arguments are carried verbatim");
        payloads.push((spec.env, spec.stdin));
    }
    // Snapshot the baseline so even the first row is compared with an independent pair.
    // Each argument vector produced one payload in order, preserving the diagnostic indices.
    let first = payloads.first().expect("at least one vector").clone();
    for (index, payload) in payloads.iter().enumerate() {
        assert_eq!(
            payload, &first,
            "`Invocation::spec` gave argument vector {index} ({:?}) a different \
             payload than it gave {:?} — pre-flight would then certify an \
             environment other than the one that spends",
            argument_vectors[index], argument_vectors[0]
        );
    }
    assert_eq!(
        first,
        (Vec::new(), Vec::new()),
        "and the payload production's constructor writes is empty"
    );

    let mut shell_payloads: Vec<Payload> = Vec::new();
    use crate::gates::ShellKind;
    for shell in [
        ShellKind::Cmd,
        ShellKind::Sh,
        ShellKind::Bash,
        ShellKind::PowerShell,
        ShellKind::Pwsh,
    ] {
        for line in ["exit 0", "cargo test --all", "echo \"quoted arg\""] {
            let spec = shell.spec(line);
            shell_payloads.push((spec.env, spec.stdin));
        }
    }
    assert_eq!(
        shell_payloads.len(),
        15,
        "five dialects, three command lines"
    );
    for payload in &shell_payloads {
        assert_eq!(
            payload,
            &(Vec::new(), Vec::new()),
            "`ShellKind::spec` populated a payload field"
        );
    }
}

#[test]
fn command_payload_debug_shows_counts_in_both_layouts() {
    let names = ["SYNTH_NAME_ALPHA", "SYNTH_NAME_BRAVO"];
    let values = ["synth-value-alpha", "synth-value-bravo"];
    let stdin = "SYNTH-STDIN-MARKER";
    let spec = CommandSpec::new("prog")
        .arg("-p")
        .arg("--verbose")
        .env(names[0], values[0])
        .env(names[1], values[1])
        .stdin(stdin.as_bytes())
        .settings_file(Some(PathBuf::from("settings")));
    let expected_compact = concat!(
        "CommandSpec { program: \"prog\", args: [\"-p\", \"--verbose\"], ",
        "env_entries: 2, stdin_bytes: 18, settings_file: Some(\"settings\") }"
    );
    let expected_pretty = concat!(
        "CommandSpec {\n",
        "    program: \"prog\",\n",
        "    args: [\n",
        "        \"-p\",\n",
        "        \"--verbose\",\n",
        "    ],\n",
        "    env_entries: 2,\n",
        "    stdin_bytes: 18,\n",
        "    settings_file: Some(\n",
        "        \"settings\",\n",
        "    ),\n",
        "}"
    );
    let compact = format!("{spec:?}");
    let pretty = format!("{spec:#?}");
    assert!(
        compact == expected_compact,
        "the compact spec layout equals its complete literal"
    );
    assert!(
        pretty == expected_pretty,
        "the pretty spec layout equals its complete literal"
    );

    let other = CommandSpec::new("other")
        .arg("-q")
        .arg("-v")
        .env("OTHER_NAME", "other-value")
        .stdin("€".as_bytes().to_vec())
        .settings_file(Some(PathBuf::from("other")));
    assert!(
        other.args.len() != other.env.len(),
        "the second spec's argument count differs from its overlay entry count"
    );
    assert!(
        other.stdin.len() != String::from_utf8_lossy(&other.stdin).chars().count(),
        "the second spec's stdin byte count differs from its character count"
    );
    let expected_other = concat!(
        "CommandSpec { program: \"other\", args: [\"-q\", \"-v\"], ",
        "env_entries: 1, stdin_bytes: 3, settings_file: Some(\"other\") }"
    );
    assert!(
        format!("{other:?}") == expected_other,
        "the compact layout of a spec with other lengths equals its complete literal"
    );

    let request = worker_request(
        spec,
        PathBuf::from("workspace"),
        AgentId::new("claude-code"),
        Duration::from_secs(11),
        InvocationId::attempt(
            TaskKey(1),
            GenerationId(0),
            AttemptNumber(2),
            AttemptRole::Worker,
            0,
        ),
    );
    let request_compact = format!("{request:?}");
    let request_pretty = format!("{request:#?}");
    let decimal = stdin
        .bytes()
        .map(|byte| byte.to_string())
        .collect::<Vec<_>>()
        .join(",");
    for layout in [compact, pretty, request_compact, request_pretty] {
        for name in names {
            assert!(
                !layout.contains(name),
                "an overlay name is absent from the layout"
            );
        }
        for value in values {
            assert!(
                !layout.contains(value),
                "an overlay value is absent from the layout"
            );
        }
        assert!(
            !layout.contains(stdin),
            "the stdin text is absent from the layout"
        );
        let packed: String = layout.split_whitespace().collect();
        assert!(
            !packed.contains(&decimal),
            "the decimal stdin bytes are absent from the layout without whitespace"
        );
    }

    let overlay_name = "SYNTH_OVERLAY_ONLY_NAME";
    let overlay_value = "synth-overlay-only-value";
    let solo = CommandSpec::new("solo")
        .arg("--first")
        .arg("--second")
        .env(overlay_name, overlay_value);
    let expected_solo = concat!(
        "CommandSpec { program: \"solo\", args: [\"--first\", \"--second\"], ",
        "env_entries: 1, stdin_bytes: 0, settings_file: None }"
    );
    let solo_compact = format!("{solo:?}");
    let solo_pretty = format!("{solo:#?}");
    assert!(
        solo_compact == expected_solo,
        "the compact layout of a spec without stdin equals its complete literal"
    );
    let held = worker_request(
        solo,
        PathBuf::from("solo-workspace"),
        AgentId::new("solo-agent"),
        Duration::from_secs(7),
        InvocationId::attempt(
            TaskKey(3),
            GenerationId(1),
            AttemptNumber(1),
            AttemptRole::Worker,
            0,
        ),
    );
    let held_compact = format!("{held:?}");
    let held_pretty = format!("{held:#?}");
    for layout in [solo_compact, solo_pretty, held_compact, held_pretty] {
        assert!(
            !layout.contains(overlay_name),
            "the overlay name of a spec without stdin is absent from the layout"
        );
        assert!(
            !layout.contains(overlay_value),
            "the overlay value of a spec without stdin is absent from the layout"
        );
    }
}

#[test]
fn slotting_follows_r3_not_the_predicate() {
    let expected: Vec<(ExecutionRole, bool)> = vec![
        (ExecutionRole::Probe(ProbeTarget::Shell), false),
        (
            ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new("claude-code"))),
            true,
        ),
        (ExecutionRole::Implement, true),
        (ExecutionRole::Gate, false),
        (ExecutionRole::Review, true),
    ];
    assert_eq!(
        expected.len(),
        ExecutionRole::all().len(),
        "every role in the grid, and no more"
    );
    for (role, slotted) in expected {
        assert_eq!(role.is_slotted(), slotted, "R3 for {role}");
    }
}

#[test]
fn each_role_builder_binds_what_its_role_binds() {
    let spec = CommandSpec::new("prog")
        .arg("--go")
        .env("UPSTROKE_OVERLAY", "1")
        .stdin(b"payload".to_vec());
    let workspace = PathBuf::from("/tmp/ws");
    let agent = AgentId::new("claude-code");
    let timeout = Duration::from_secs(11);
    let worker_id = InvocationId::attempt(
        TaskKey(1),
        GenerationId(0),
        AttemptNumber(2),
        AttemptRole::Worker,
        0,
    );
    let review_id = InvocationId::attempt(
        TaskKey(1),
        GenerationId(0),
        AttemptNumber(2),
        AttemptRole::ReviewPass(0),
        0,
    );
    let gate_id = InvocationId::attempt(
        TaskKey(1),
        GenerationId(0),
        AttemptNumber(2),
        AttemptRole::Gate(3),
        0,
    );

    let built = vec![
        (
            worker_request(
                spec.clone(),
                workspace.clone(),
                agent.clone(),
                timeout,
                worker_id.clone(),
            ),
            ExecutionRole::Implement,
            Some(agent.clone()),
            worker_id,
        ),
        (
            review_request(
                spec.clone(),
                workspace.clone(),
                agent.clone(),
                timeout,
                review_id.clone(),
            ),
            ExecutionRole::Review,
            Some(agent),
            review_id,
        ),
        (
            gate_request(spec.clone(), workspace.clone(), timeout, gate_id.clone()),
            ExecutionRole::Gate,
            None,
            gate_id,
        ),
    ];
    assert_eq!(built.len(), 3, "the three in-attempt roles");

    for (request, role, agent, invocation) in &built {
        assert_eq!(&request.role, role);
        assert_eq!(&request.agent, agent, "{role}: the binding R3 gives it");
        assert_eq!(
            request.agent.is_some(),
            request.role.is_slotted(),
            "{role}: the binding and the slot pair are the same fact"
        );
        assert_eq!(&request.invocation, invocation, "{role}: the identity");
        assert_eq!(request.command, spec, "{role}: the command spec");
        assert_eq!(request.workspace, workspace, "{role}");
        assert_eq!(request.timeout, timeout, "{role}");
    }
    let roles: std::collections::BTreeSet<String> = built
        .iter()
        .map(|(request, _, _, _)| request.role.label())
        .collect();
    assert_eq!(roles.len(), 3);
    assert_eq!(
        built
            .iter()
            .filter(|(request, _, _, _)| request.agent.is_some())
            .count(),
        2
    );
}

#[test]
fn role_labels_name_the_probe_target() {
    assert_eq!(
        ExecutionRole::Probe(ProbeTarget::Shell).label(),
        "probe(shell)"
    );
    assert_eq!(
        ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new("codex"))).label(),
        "probe(codex)"
    );
    assert_eq!(ExecutionRole::Implement.label(), "implement");
    assert_eq!(ExecutionRole::Gate.label(), "gate");
    assert_eq!(ExecutionRole::Review.label(), "review");
    let labels: std::collections::BTreeSet<String> = ExecutionRole::all()
        .iter()
        .map(ExecutionRole::label)
        .collect();
    assert_eq!(labels.len(), ExecutionRole::all().len());
}

#[test]
fn the_runner_trait_is_object_safe() {
    fn takes_dyn(_: &dyn Runner) {}
    let runner = host::HostRunner::new();
    takes_dyn(&runner);
    let boxed: Box<dyn Runner> = Box::new(host::HostRunner::new());
    takes_dyn(boxed.as_ref());
}

fn exit_request(code: i32, ordinal: u32) -> RunnerRequest {
    gate_request(
        crate::gates::ShellKind::native().spec(&format!("exit {code}")),
        std::env::temp_dir(),
        Duration::from_secs(60),
        InvocationId::attempt(
            TaskKey(0),
            GenerationId(0),
            AttemptNumber(1),
            AttemptRole::Gate(ordinal),
            0,
        ),
    )
}

fn finished(code: i32) -> ProcessOutput {
    ProcessOutput {
        code: Some(code),
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_millis(1),
        timed_out: false,
        output_limited: false,
    }
}

struct Gated {
    release: Cancellation,
    polled: std::sync::mpsc::SyncSender<InvocationId>,
}

impl Runner for Gated {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        let cancellation = call.into_parts().cancellation;
        let mut announced = false;
        Box::pin(std::future::poll_fn(move |context| {
            if !announced {
                announced = true;
                self.polled
                    .try_send(request.invocation.clone())
                    .expect("the test holds the receiving end and has room");
            }
            if self.release.register(context.waker()) {
                return Poll::Ready(Ok(finished(0)));
            }
            if cancellation.register(context.waker()) {
                return Poll::Ready(Err(RunnerError::cancelled(
                    &request.invocation,
                    ProcessFate::Gone,
                )));
            }
            Poll::Pending
        }))
    }
}

fn gated() -> (Gated, std::sync::mpsc::Receiver<InvocationId>) {
    let (polled, receiver) = std::sync::mpsc::sync_channel(16);
    (
        Gated {
            release: Cancellation::new(),
            polled,
        },
        receiver,
    )
}

#[test]
fn the_runners_future_is_send_and_borrows_one_request_behind_the_same_dyn() {
    fn is_send<T: Send>(_: &T) {}
    let runner: Box<dyn Runner> = Box::new(host::HostRunner::new());
    let request = exit_request(7, 0);
    let future = runner.run(&request, RunnerCall::default());
    is_send(&future);
    let output = block_on(future).expect("the gate runs");
    assert_eq!(output.code, Some(7));
    assert_eq!(
        runner
            .run_blocking(&request)
            .expect("the gate runs again")
            .code,
        Some(7),
        "the blocking adapter drives the same future to the same output"
    );
}

#[test]
fn a_cancellation_is_idempotent_and_wakes_each_registration_once() {
    struct Count(std::sync::atomic::AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let count = Arc::new(Count(std::sync::atomic::AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&count));
    let cancellation = Cancellation::new();
    let holder = cancellation.clone();

    assert!(!cancellation.register(&waker), "nothing is cancelled yet");
    assert!(
        !cancellation.register(&waker),
        "a second registration of the same waker is the same registration"
    );
    assert!(!holder.is_cancelled());
    holder.cancel();
    assert!(cancellation.is_cancelled(), "clones share one signal");
    assert_eq!(
        count.0.load(Ordering::SeqCst),
        1,
        "one registration, one wake"
    );
    holder.cancel();
    cancellation.cancel();
    assert_eq!(
        count.0.load(Ordering::SeqCst),
        1,
        "a repeated cancel wakes nothing again"
    );
    assert!(
        cancellation.register(&waker),
        "a registration after the cancel reads it rather than waiting for a wake"
    );
    assert_eq!(count.0.load(Ordering::SeqCst), 1);
}

#[test]
fn the_blocking_adapter_parks_until_another_thread_completes_the_invocation() {
    let (runner, polled) = gated();
    let request = exit_request(0, 1);
    let output = std::thread::scope(|scope| {
        let driver = scope.spawn(|| runner.run_blocking(&request));
        let started = polled
            .recv_timeout(Duration::from_secs(30))
            .expect("the blocking adapter polled the invocation");
        assert_eq!(started, request.invocation);
        runner.release.cancel();
        driver.join().expect("the driving thread")
    });
    assert_eq!(output.expect("released").code, Some(0));
}

#[test]
fn a_pending_invocation_cancelled_from_another_thread_resolves_as_cancelled() {
    let (runner, polled) = gated();
    let request = exit_request(0, 2);
    let cancellation = Cancellation::new();
    let outcome = std::thread::scope(|scope| {
        let driver = scope
            .spawn(|| runner.run_blocking_with(&request, RunnerCall::new(cancellation.clone())));
        polled
            .recv_timeout(Duration::from_secs(30))
            .expect("the invocation started");
        cancellation.cancel();
        driver.join().expect("the driving thread")
    });
    let error = outcome.expect_err("a cancelled invocation reports an error");
    assert!(error.is_cancelled(), "{error}");
    assert_eq!(error.fate, ProcessFate::Gone);
    assert_eq!(error.invocation, request.invocation);
}

#[test]
fn a_tokio_pool_awaits_the_runners_future_and_drives_the_host_on_a_blocking_thread() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .expect("a multi-thread runtime");

    let host: Arc<dyn Runner> = Arc::new(host::HostRunner::new());
    let request = exit_request(9, 3);
    let blocking = runtime.spawn_blocking(move || host.run_blocking(&request));
    let supervised = runtime
        .block_on(blocking)
        .expect("the blocking thread returned");
    assert_eq!(supervised.expect("the gate runs").code, Some(9));

    let (runner, polled) = gated();
    let runner = Arc::new(runner);
    let awaiting = Arc::clone(&runner);
    let task = runtime.spawn(async move {
        let request = exit_request(0, 4);
        awaiting.run(&request, RunnerCall::default()).await
    });
    polled
        .recv_timeout(Duration::from_secs(30))
        .expect("a runtime worker polled the invocation");
    runner.release.cancel();
    let output = runtime
        .block_on(task)
        .expect("the task completed")
        .expect("released");
    assert_eq!(output.code, Some(0));
}

#[test]
fn no_implementor_overrides_the_blocking_adapter() {
    fn walk(dir: &std::path::Path, into: &mut Vec<PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read src")
            .map(|entry| entry.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    walk(&root.join("src"), &mut files);
    assert!(
        files.len() > 100,
        "the walk found the tree: {}",
        files.len()
    );
    let mut found: Vec<(String, &str)> = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).expect("read a source file");
        let code = crate::effects::blank_comments_and_strings(&source);
        for needle in ["fn run_blocking(", "fn run_blocking_with<"] {
            for _ in code.matches(needle) {
                let relative = file
                    .strip_prefix(&root)
                    .expect("under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push((relative, needle));
            }
        }
    }
    found.sort();
    assert_eq!(
        found,
        vec![
            ("src/runner/contract.rs".to_owned(), "fn run_blocking("),
            ("src/runner/contract.rs".to_owned(), "fn run_blocking_with<"),
        ],
        "the blocking adapter is defined once, as the trait's provided methods; an \
         implementor that overrides it would bypass the future every caller is promised"
    );
}

#[test]
fn invocation_ids_are_unique_within_a_run_incl_agent_and_shell_probes() {
    const TASKS: u32 = 7;
    const ATTEMPTS: u32 = 3;
    const GATES: u32 = 4;
    const SEQUENCES: u32 = 2;
    const AGENTS: [&str; 4] = ["claude-code", "copilot", "codex", "antigravity"];

    fn run_requests() -> Vec<RunnerRequest> {
        let mut requests: Vec<RunnerRequest> = Vec::new();
        let mut push = |role: ExecutionRole, agent: Option<AgentId>, invocation| {
            requests.push(RunnerRequest {
                command: CommandSpec::new("prog"),
                workspace: PathBuf::from("/tmp"),
                role,
                timeout: Duration::from_secs(1),
                agent,
                invocation,
                credential_profile: None,
            });
        };

        push(
            ExecutionRole::Probe(ProbeTarget::Shell),
            None,
            InvocationId::probe(ProbeTarget::Shell, 0).expect("shell probe identity"),
        );
        for agent in AGENTS {
            let id = AgentId::new(agent);
            push(
                ExecutionRole::Probe(ProbeTarget::Agent(id.clone())),
                Some(id.clone()),
                InvocationId::probe(ProbeTarget::Agent(id), 0).expect("agent probe identity"),
            );
        }
        for task in 0..TASKS {
            for attempt in 1..=ATTEMPTS {
                let agent = AgentId::new(AGENTS[(task + attempt) as usize % AGENTS.len()]);
                let key = TaskKey(task);
                let generation = GenerationId(0);
                let attempt_no = AttemptNumber(attempt);
                push(
                    ExecutionRole::Implement,
                    Some(agent.clone()),
                    InvocationId::attempt(key, generation, attempt_no, AttemptRole::Worker, 0),
                );
                for gate in 0..GATES {
                    push(
                        ExecutionRole::Gate,
                        None,
                        InvocationId::attempt(
                            key,
                            generation,
                            attempt_no,
                            AttemptRole::Gate(gate),
                            0,
                        ),
                    );
                }
                push(
                    ExecutionRole::Review,
                    Some(agent),
                    InvocationId::attempt(
                        key,
                        generation,
                        attempt_no,
                        AttemptRole::ReviewPass(0),
                        0,
                    ),
                );
            }
        }
        for sequence in 0..SEQUENCES {
            push(
                ExecutionRole::Gate,
                None,
                InvocationId::sequence(SequenceId(sequence), SequenceRole::Gate(0), 0),
            );
            push(
                ExecutionRole::Review,
                Some(AgentId::new(AGENTS[sequence as usize % AGENTS.len()])),
                InvocationId::sequence(SequenceId(sequence), SequenceRole::ReviewPass(0), 0),
            );
        }
        requests
    }

    let requests = run_requests();
    let expected =
        1 + AGENTS.len() + (TASKS * ATTEMPTS * (1 + GATES + 1)) as usize + (SEQUENCES * 2) as usize;
    assert_eq!(requests.len(), expected, "the grid is the size it claims");
    assert_eq!(expected, 135, "a run's worth of processes, not a handful");

    let ids: std::collections::BTreeSet<String> = requests
        .iter()
        .map(|request| request.invocation.render())
        .collect();
    assert_eq!(
        ids.len(),
        requests.len(),
        "two Runner processes of one run share an InvocationId"
    );
    let counted = |prefix: &str| ids.iter().filter(|id| id.starts_with(prefix)).count();
    assert_eq!(counted("p."), 1 + AGENTS.len(), "the pre-flight probes");
    assert_eq!(
        counted("k"),
        (TASKS * ATTEMPTS * (1 + GATES + 1)) as usize,
        "the attempt form"
    );
    assert_eq!(counted("s"), (SEQUENCES * 2) as usize, "the sequence form");

    assert_eq!(
        requests
            .iter()
            .filter(|request| request.agent.is_some() != request.role.is_slotted())
            .count(),
        0,
        "a request bound an agent to a non-slotted role, or left a slotted one unbound"
    );
    let bound = requests
        .iter()
        .filter(|request| request.agent.is_some())
        .count();
    assert_eq!(
        bound,
        AGENTS.len() + (TASKS * ATTEMPTS * 2) as usize + SEQUENCES as usize,
        "the agent probes, every worker and reviewer of every attempt, and the sequence \
         reviews — counted"
    );
    assert_eq!(
        requests.len() - bound,
        1 + (TASKS * ATTEMPTS * GATES) as usize + SEQUENCES as usize,
        "the shell probe and every gate — counted"
    );

    let again: Vec<String> = run_requests()
        .iter()
        .map(|request| request.invocation.render())
        .collect();
    let first: Vec<String> = requests
        .iter()
        .map(|request| request.invocation.render())
        .collect();
    assert_eq!(
        first, again,
        "the run's identities are not a function of the run"
    );

    let probes: Vec<&RunnerRequest> = requests
        .iter()
        .filter(|request| matches!(request.role, ExecutionRole::Probe(_)))
        .collect();
    assert_eq!(probes.len(), 1 + AGENTS.len());
    assert_eq!(
        probes.iter().filter(|p| p.role.is_slotted()).count(),
        AGENTS.len(),
        "agent probes are slotted"
    );
    assert_eq!(
        probes.iter().filter(|p| !p.role.is_slotted()).count(),
        1,
        "the shell probe is not"
    );
    assert_eq!(
        probes
            .iter()
            .filter(|p| p.invocation.probe_target().is_some())
            .count(),
        probes.len(),
        "every probe request carries a probe identity"
    );

    let workers: Vec<&InvocationId> = requests
        .iter()
        .filter(|request| request.role == ExecutionRole::Implement)
        .map(|request| &request.invocation)
        .collect();
    assert_eq!(workers.len(), (TASKS * ATTEMPTS) as usize);
    assert_eq!(
        workers
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        workers.len()
    );
    let first_task: Vec<String> = workers
        .iter()
        .filter(|id| matches!(id, InvocationId::Attempt { key, .. } if *key == TaskKey(0)))
        .map(|id| id.render())
        .collect();
    assert_eq!(
        first_task,
        vec![
            "k0.g0.a1.worker.o0".to_owned(),
            "k0.g0.a2.worker.o0".to_owned(),
            "k0.g0.a3.worker.o0".to_owned(),
        ],
        "a retry attempt has a new attempt number"
    );
}
