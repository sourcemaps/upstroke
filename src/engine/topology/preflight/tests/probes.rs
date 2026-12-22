use super::*;

#[test]
fn a_preflight_is_the_shell_probe_then_one_probe_per_recorded_agent() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[OTHER, AGENT]);

    preflight
        .certify(&container_policy())
        .expect("every probe answers");

    assert_eq!(
        runner.programs(),
        vec!["bash".to_owned(), OTHER.to_owned(), AGENT.to_owned()],
        "the shell probe is first and the agents follow in the order the run recorded them"
    );
    let slotted: Vec<bool> = runner
        .requests()
        .iter()
        .map(|request| is_slotted(&request.invocation))
        .collect();
    assert_eq!(
        slotted,
        vec![false, true, true],
        "`permits.agent_pool_slots` excludes the shell probe by name and slots every agent probe"
    );
    let probed = preflight
        .probed()
        .expect("a successful certify records what it probed");
    assert_eq!(probed.agents(), [OTHER.to_owned(), AGENT.to_owned()]);
    assert_eq!(
        preflight.settlements(),
        (3, 0),
        "three processes ran and three completed; nothing was cancelled"
    );
    assert_eq!(
        probed
            .caps
            .iter()
            .map(|(agent, caps)| (agent.as_str(), caps.version.as_str()))
            .collect::<Vec<_>>(),
        vec![(OTHER, "9.9.9"), (AGENT, "9.9.9")],
        "and what each CLI said about itself"
    );
    assert!(preflight.ledgers_balance());
    assert!(preflight.running().is_empty());
}

#[test]
fn every_probe_carries_the_identity_the_preflight_mints_for_it() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[AGENT]);
    preflight
        .certify(&host_policy())
        .expect("both probes answer");

    let identities: Vec<InvocationId> = runner
        .requests()
        .iter()
        .map(|request| request.invocation.clone())
        .collect();
    assert_eq!(
        identities,
        vec![
            PreflightIdentities::shell(0).expect("the shell identity"),
            PreflightIdentities::agent(AGENT, 0).expect("the agent identity"),
        ]
    );
}

#[test]
fn a_failing_shell_refuses_before_any_agent_is_probed() {
    let runner = Recording::failing("bash");
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[AGENT]);

    let error = preflight
        .certify(&container_policy())
        .expect_err("a shell that cannot run `exit 0` refuses");
    let text = error.to_string();
    assert!(text.contains("the recorded shell"), "{text}");
    assert!(
        text.contains("ghcr.io/example/runner:2") && text.contains("sha256:abc"),
        "the refusal names the image and its id: {text}"
    );
    assert_eq!(
        runner.programs(),
        vec!["bash".to_owned()],
        "no agent is probed after the shell fails"
    );
    assert!(preflight.ledgers_balance(), "and the ledgers still balance");
    assert!(preflight.probed().is_none(), "nothing was certified");
}

#[test]
fn a_failing_agent_cli_refuses_naming_the_agent_and_releases_its_slot() {
    let runner = Recording::failing(AGENT);
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[AGENT]);

    let error = preflight
        .certify(&host_policy())
        .expect_err("a CLI that does not answer refuses");
    let text = error.to_string();
    assert!(text.contains(AGENT), "{text}");
    assert!(
        text.contains("this host"),
        "a host record names the host rather than an image: {text}"
    );
    assert!(
        preflight.ledgers_balance(),
        "R3 releases on cancel as well as on complete; still running: {:?}",
        preflight.running()
    );
}

#[test]
fn a_refused_spawn_cancels_its_registration_rather_than_completing_it() {
    let runner = Recording::refusing();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[AGENT]);

    preflight
        .certify(&host_policy())
        .expect_err("a boundary that will not spawn refuses");
    assert!(preflight.ledgers_balance());
    assert!(
        preflight.running().is_empty(),
        "the registration was settled: {:?}",
        preflight.running()
    );
    assert_eq!(
        preflight.settlements(),
        (0, 1),
        "settled as cancelled, not completed: nothing ran, so nothing completed"
    );
}

#[test]
fn an_agent_with_no_adapter_refuses_naming_it() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &["nobody-ships-this"]);

    let error = preflight
        .certify(&host_policy())
        .expect_err("an unknown agent refuses");
    assert!(error.to_string().contains("nobody-ships-this"), "{error}");
    assert!(preflight.ledgers_balance());
}

#[test]
fn a_probe_refusal_ends_saying_the_run_is_resumable_and_without_a_full_stop() {
    const PROBE_REFUSAL_ENDING: &str = "so the run is resumable";

    for policy in [host_policy(), container_policy()] {
        let error = refused(&policy, &format!("no adapter is registered for `{AGENT}`"));
        let text = error.to_string();
        assert!(
            matches!(error, UpstrokeError::Refused { .. }),
            "a refusal, not some other failure: {text}"
        );
        assert!(
            text.starts_with("pre-flight: "),
            "the refusal shape: {text}"
        );
        assert!(
            text.ends_with(PROBE_REFUSAL_ENDING),
            "a probe refusal ends saying the run is resumable: {text}"
        );
        assert!(
            !text.ends_with('.'),
            "and with no full stop, as `Display` text takes no trailing period: {text}"
        );
        assert_eq!(
            text.matches(PROBE_REFUSAL_ENDING).count(),
            1,
            "and says it once: {text}"
        );
    }
}

#[test]
fn a_slotted_invocation_without_an_agent_binding_is_refused() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[]);
    let registering = preflight.registering();

    let request = RunnerRequest {
        command: CommandSpec::new("claude"),
        workspace: PathBuf::from("."),
        role: crate::runner::ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new(AGENT))),
        timeout: Duration::from_secs(1),
        agent: None,
        invocation: PreflightIdentities::agent(AGENT, 0).expect("a slotted probe identity"),
        credential_profile: None,
    };
    let error = registering
        .run_blocking(&request)
        .expect_err("a slotted invocation with no agent binding cannot be accounted");
    assert!(error.to_string().contains("no agent binding"), "{error}");
    assert!(
        preflight.running().is_empty(),
        "the registration was cancelled: {:?}",
        preflight.running()
    );
    assert!(preflight.ledgers_balance());
    assert!(runner.programs().is_empty(), "and nothing was spawned");
}

#[test]
fn one_identity_cannot_be_registered_twice() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[]);
    let registering = preflight.registering();

    let request = RunnerRequest {
        command: CommandSpec::new("bash"),
        workspace: PathBuf::from("."),
        role: crate::runner::ExecutionRole::Probe(ProbeTarget::Shell),
        timeout: Duration::from_secs(1),
        agent: None,
        invocation: PreflightIdentities::shell(0).expect("the shell identity"),
        credential_profile: None,
    };
    registering.run_blocking(&request).expect("the first runs");
    let error = registering
        .run_blocking(&request)
        .expect_err("the second shares an identity with the first");
    assert!(error.to_string().contains("already registered"), "{error}");
}

#[test]
fn a_gate_invocation_through_the_boundary_takes_no_slot() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[]);
    let registering = preflight.registering();

    let gate = InvocationId::attempt(
        TaskKey(0),
        GenerationId(0),
        AttemptNumber(1),
        AttemptRole::Gate(0),
        0,
    );
    assert!(!is_slotted(&gate), "the rule itself");
    let request = RunnerRequest {
        command: CommandSpec::new("bash"),
        workspace: PathBuf::from("."),
        role: crate::runner::ExecutionRole::Gate,
        timeout: Duration::from_secs(1),
        agent: None,
        invocation: gate,
        credential_profile: None,
    };
    registering
        .run_blocking(&request)
        .expect("a gate needs no slot pair");
    assert!(preflight.ledgers_balance());
}

struct Composing {
    inner: Recording,
    composed: ComposedCommonDir,
}

impl Runner for Composing {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        self.inner.run(request, call)
    }

    fn composed_common_dir(&self, request: &RunnerRequest) -> ComposedCommonDir {
        let _ = request;
        self.composed.clone()
    }
}

#[test]
fn the_boundary_forwards_its_runners_report_and_keeps_one_per_admitted_request() {
    let composed = ComposedCommonDir::Present(std::ffi::OsString::from("/the/runs/common"));
    let runner = Composing {
        inner: Recording::default(),
        composed: composed.clone(),
    };
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[]);
    let registering = preflight.registering();

    let gate = RunnerRequest {
        command: CommandSpec::new("bash"),
        workspace: PathBuf::from("."),
        role: crate::runner::ExecutionRole::Gate,
        timeout: Duration::from_secs(1),
        agent: None,
        invocation: InvocationId::attempt(
            TaskKey(0),
            GenerationId(0),
            AttemptNumber(1),
            AttemptRole::Gate(0),
            0,
        ),
        credential_profile: None,
    };
    assert_eq!(
        registering.composed_common_dir(&gate),
        composed,
        "the boundary reports what the runner it wraps composes"
    );
    registering
        .run_blocking(&gate)
        .expect("a gate needs no slot pair");
    let unbound = RunnerRequest {
        command: CommandSpec::new("claude"),
        workspace: PathBuf::from("."),
        role: crate::runner::ExecutionRole::Probe(ProbeTarget::Agent(AgentId::new(AGENT))),
        timeout: Duration::from_secs(1),
        agent: None,
        invocation: PreflightIdentities::agent(AGENT, 0).expect("a slotted probe identity"),
        credential_profile: None,
    };
    registering
        .run_blocking(&unbound)
        .expect_err("a slotted invocation with no agent binding is refused at admission");
    assert_eq!(
        registering.into_composed(),
        vec![composed],
        "one report for the admitted request, none for the one refused before its runner"
    );
    assert!(preflight.ledgers_balance());
    assert_eq!(
        runner.inner.programs(),
        vec!["bash".to_owned()],
        "only the admitted request reached the runner"
    );
}

#[test]
fn a_carried_rebuild_keeps_the_calls_marker() {
    let carried = Carried::new(Cancellation::new(), Vec::new());
    let rebuilt = carried.rebuild(RunnerCall::default().holding_input_until(b"QX7"));
    assert_eq!(
        rebuilt.into_parts().input_marker,
        Some(b"QX7".as_slice()),
        "the rebuilt call takes the carried cancellation and leases, and must keep the marker \
         the call holds its input until"
    );
}

#[test]
fn the_debug_rendering_names_the_boundary_and_not_the_ledgers() {
    let runner = Recording::default();
    let adapters = Registry;
    let preflight = preflight(&runner, &adapters, &[AGENT]);
    let rendered = format!("{preflight:?}");
    assert!(rendered.contains("RunPreflight"), "{rendered}");
    assert!(rendered.contains("Bash"), "{rendered}");
    assert!(rendered.contains(AGENT), "{rendered}");
    assert!(
        !rendered.contains("Mutex"),
        "the ledgers are not part of the rendering: {rendered}"
    );
}
