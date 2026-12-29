#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::ProbeContainerRunner;
use crate::agent::ListedModel;
use crate::engine::topology::preflight::{BindingRole, registry_bindings};

#[derive(Debug)]
struct StubAdapter;

impl AgentAdapter for StubAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            AGENT,
            CommandSpec::new("claude").arg("--version"),
            0,
            Duration::from_secs(30),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("`claude --version` exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: output.stdout.trim().to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: true,
            models: None,
        })
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        Ok(CommandSpec::new("claude"))
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "the fixture adapter runs no attempt".to_owned(),
        })
    }
}

pub(super) struct StubAdapters;

impl AdapterSource for StubAdapters {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == AGENT).then_some(&StubAdapter as &dyn AgentAdapter)
    }
}

pub(super) fn real_preflight<'a>(
    runner: &'a dyn Runner,
    adapters: &'a StubAdapters,
    fixture: &Fixture,
) -> RunPreflight<'a> {
    RunPreflight::new(
        runner,
        adapters,
        ShellKind::Bash,
        &fixture.repo_root,
        fixture.started.probed_agents.clone(),
    )
}

pub(super) fn resume_rebuilds_runner_from_record_and_warns_on_config_drift() {
    let fixture = Fixture::healthy("config-drift");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.today.credential_volumes = [(AGENT.to_owned(), "somebody-elses-volume".to_owned())]
        .into_iter()
        .collect();
    runtime.add_volume("somebody-elses-volume");

    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a config that differs is a warning, not a refusal");

    assert!(
        recovered
            .warnings
            .iter()
            .any(|warning| warning.contains("credential volume set")),
        "the warning names which field differs: {:?}",
        recovered.warnings
    );
    let log = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let resumed = log.lines().last().expect("run_resumed is last");
    assert!(
        resumed.contains(VOLUME) && !resumed.contains("somebody-elses-volume"),
        "run_resumed records the recorded runner, not today's config: {resumed}"
    );
}

pub(super) fn resume_warns_when_reference_moved_and_uses_recorded_image_id() {
    let fixture = Fixture::healthy("moved-reference");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let other = format!("sha256:{}", "3".repeat(64));
    runtime.add_image(&other, None);
    runtime.move_tag(IMAGE_REF, &other);
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a moved reference is a warning, not a refusal");

    assert!(
        recovered
            .warnings
            .iter()
            .any(|warning| warning.contains(IMAGE_REF) && warning.contains(&other)),
        "the warning names the reference and where it now points: {:?}",
        recovered.warnings
    );
    let log = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let resumed = log.lines().last().expect("run_resumed is last");
    assert!(
        resumed.contains(IMAGE_ID) && !resumed.contains(&other),
        "the run continues from its recorded image id: {resumed}"
    );
}

pub(super) fn resume_refuses_by_inspection_before_any_spawn_when_runtime_image_id_or_volume_absent()
{
    struct NeverRuns;

    impl RunnerPreflight for NeverRuns {
        fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
            unreachable!("an inspection refusal precedes every spawn");
        }
    }

    type Damage = fn(&FakeRuntime);
    let cases: [(&str, Damage, &str); 3] = [
        (
            "runtime",
            |runtime| runtime.set_all_unreachable(),
            "cannot be reached",
        ),
        (
            "image-id",
            |runtime| runtime.move_tag(IMAGE_REF, "sha256:absent"),
            "no longer holds the recorded image id",
        ),
        (
            "volume",
            |runtime| runtime.remove_volume(VOLUME),
            "credential volume",
        ),
    ];
    for (tag, damage, expected) in cases {
        let fixture = Fixture::healthy(&format!("inspection-{tag}"));
        let harness = harness();
        let runtime = runtime_holding_the_record();
        if tag == "image-id" {
            runtime.add_image("sha256:absent", None);
        }
        damage(&runtime);
        if tag == "image-id" {
            let fresh = FakeRuntime::new(ContainerTrace::default());
            fresh.add_image("sha256:absent", None);
            fresh.tag(IMAGE_REF, "sha256:absent");
            fresh.add_volume(VOLUME);
            let never = NeverRuns;
            let mut given = Given::healthy(&fixture, &runtime, &never);
            given.runtime = &fresh;
            let (result, _) = resume(&fixture, &harness, &given);
            let text = message(&result.expect_err("an absent recorded id refuses"));
            assert!(
                text.contains(expected) && text.contains(IMAGE_ID),
                "the refusal names the recorded id ({tag}): {text}"
            );
            continue;
        }
        let never = NeverRuns;
        let given = Given::healthy(&fixture, &runtime, &never);
        let (result, _) = resume(&fixture, &harness, &given);
        let text = message(&result.expect_err("an inspection refusal"));
        assert!(
            text.contains(expected),
            "the refusal names what could not be re-established ({tag}): {text}"
        );
    }
}

pub(super) fn run_resumed_records_identical_runner_identity() {
    let fixture = Fixture::healthy("identical-runner");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (result, _) = resume(&fixture, &harness, &given);
    result.expect("the healthy resume completes");

    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    let resumed = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            TopologyEventBody::RunResumed { data } => Some(data.clone()),
            _ => None,
        })
        .expect("the log ends with a run_resumed");

    assert_eq!(
        fixture.started.runner.difference(&resumed.runner),
        None,
        "the incarnation established exactly the recorded runner"
    );
    assert_eq!(resumed.incarnation.0, RESUMER, "and recorded its own id");
    assert_eq!(
        resumed.probed_agents, fixture.started.probed_agents,
        "and the agents its pre-flight certified"
    );
}

pub(super) fn forged_run_resumed_with_different_runner_identity_refused_on_replay() {
    let fixture = Fixture::healthy("forged-runner");
    let mut forged = fixture.started.runner.clone();
    if let Some(image) = forged.image.as_mut() {
        image.id = format!("sha256:{}", "9".repeat(64));
    }
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open(EventSite::OpenLog, &fixture.log(), &mut warnings).expect("the log reopens");
    let (line, _) = TopologyLine::round_trip(&event(TopologyEventBody::RunResumed {
        data: Box::new(RunResumed4 {
            incarnation: IncarnationId(RESUMER.to_owned()),
            runner: forged,
            probed_agents: vec![AGENT.to_owned()],
            upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        }),
    }))
    .expect("the forged event serializes — the wire format is not the check");
    log.append_topology(EventSite::Append, &line)
        .expect("nothing stops a forged line reaching the file");
    drop(log);

    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the forged log still parses");
    let error = TopologyFold::replay(fixture.inputs(), &events)
        .expect_err("the checked fold refuses the forged identity");
    assert!(
        format!("{error}").contains("image id"),
        "the refusal names which field moved: {error}"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let text = message(&result.expect_err("the barrier refuses a forged prefix"));
    assert!(
        text.contains(BarrierStep::CheckedReplay.name()),
        "the refusal names the barrier step: {text}"
    );
}

pub(super) fn resume_after_append_error_follows_surviving_prefix() {
    let fixture = Fixture::healthy("append-error");
    let first = harness();
    first
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("the Synced point supports an error return");
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let lines_before = fixture.log_bytes().iter().filter(|b| **b == b'\n').count();
    let (result, _) = resume(&fixture, &first, &given);
    let text = message(&result.expect_err("an errored append ends the command"));
    assert!(
        text.contains(crate::events::log::INJECTED_PREFIX),
        "the error is the funnel's own: {text}"
    );
    assert!(
        !text.contains(crate::events::log::POISONED_PREFIX),
        "the command ended at the errored append; it did not attempt a second one: {text}"
    );
    let lines_after = fixture.log_bytes().iter().filter(|b| **b == b'\n').count();
    assert_eq!(
        lines_after,
        lines_before + 1,
        "the line is durable — this is the after-append order of T-APPEND (e-s)"
    );

    assert!(text.contains(RUN_ID), "the report names the run: {text}");
    assert!(
        text.contains("run_resumed"),
        "and the event kind whose outcome is unknown: {text}"
    );
    assert!(
        text.contains("Event.Append"),
        "and the site it was filed at: {text}"
    );
    assert!(
        text.contains("the proven prefix contains the line"),
        "and whether the proven prefix contains the line. Present here, and asserted as the \
         sentence rather than as \"some outcome\": the injection is at `Synced`, after the bytes \
         reached the file, so a protocol that reported `absent` would be wrong in the direction \
         that loses a durable transition: {text}"
    );
    assert!(
        text.contains("resumable"),
        "and the run is reported resumable, which is what makes ending here safe: {text}"
    );

    let seen = first.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        seen.count(EffectSiteId::Event(EventSite::OpenLog), HookPhase::Before),
        2,
        "`Event.OpenLog` twice: recovery step (a1)'s barrier, then the protocol's reopen after \
         the failed append. Once means no reopen happened and the outcome was never established."
    );
    assert_eq!(
        seen.count(
            EffectSiteId::Event(EventSite::ProvePrefixStable),
            HookPhase::Before
        ),
        2,
        "and the stable-prefix barrier is re-established over the reopened log before anything is \
         reported"
    );
    assert_eq!(
        seen.count(EffectSiteId::Event(EventSite::Append), HookPhase::Before),
        1,
        "and the append itself is never retried"
    );
    drop(seen);

    let second = harness();
    let runtime = runtime_holding_the_record();
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume_holding(&fixture, &second, &given);
    let (recovered, handle) =
        result.expect("the next resume establishes its own barrier and continues");
    assert_eq!(
        recovered.resumed.epoch, 2,
        "the surviving prefix already carried one resume, so this is the second epoch"
    );
    assert!(
        first_observation(&second, EffectSiteId::Event(EventSite::ProvePrefixStable)).is_some(),
        "and it proved the prefix before acting on it"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the next resume");
}

pub(super) fn an_append_error_during_recovery_cancels_the_reservation_and_every_running_invocation()
{
    let fixture = Fixture::healthy("append-error-ledgers");
    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("the Synced point supports an error return");
    let runtime = runtime_holding_the_record();
    let incarnation = IncarnationId(RESUMER.to_owned());

    let censused =
        chain_to_census(&fixture, &harness, &runtime, &incarnation).expect("the census completes");
    let rebuilt = RunnerRebuilt::rebuild(censused, &container_selection(), Some(&runtime))
        .expect("the recorded runner rebuilds by inspection");
    let certified = PreflightCertified::certify(rebuilt, &AlwaysCertifies, &Frozen)
        .expect("the pre-flight certifies");

    let mut reservations = Reservations::new();
    reservations
        .take(ALPHA, ReservationKind::Dispatch)
        .expect("a provisional reservation is held");
    let mut invocations = InvocationLedger::new();
    let invocation = crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 11)
        .expect("an invocation identity");
    invocations
        .register(&invocation)
        .expect("and one invocation is running");
    assert!(
        !reservations.is_empty() && invocations.running().len() == 1,
        "the ledgers must be non-empty, or this test proves nothing"
    );

    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let mut warnings = Vec::new();
    let mut context = EmitContext {
        clock: &Frozen,
        hooks: &mut hooks,
        inputs: fixture.inputs(),
        reservations: &mut reservations,
        invocations: &mut invocations,
        warnings: &mut warnings,
    };
    let error = run_resumed(certified, &mut context, &incarnation)
        .expect_err("the injected append error ends the command");
    let text = message(&error);
    assert!(
        text.contains(crate::events::log::INJECTED_PREFIX),
        "the report carries the funnel's own error as its cause: {text}"
    );

    assert!(
        reservations.is_empty(),
        "obligation (2): whatever reservation was held is cancelled"
    );
    assert!(
        reservations.balances(),
        "and the reservation ledger balances — taken once, cancelled once"
    );
    assert_eq!(
        invocations.cancelled(),
        1,
        "obligation (3): every still-running invocation is cancelled"
    );
    assert!(
        invocations.running().is_empty() && invocations.balances(),
        "and the invocation ledger balances: no entry is left running"
    );
}

pub(super) fn resume_refuses_by_preflight_probe_when_shell_or_cli_fails_before_any_recovery_event()
{
    for (tag, program, expected) in [
        ("shell", "bash", "the recorded shell"),
        ("cli", "claude", "the `claude-code` CLI"),
    ] {
        let fixture = Fixture::healthy(&format!("probe-{tag}"));
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let runner = RecordingRunner::failing(program);
        let adapters = StubAdapters;
        let preflight = real_preflight(&runner, &adapters, &fixture);
        let given = Given::healthy(&fixture, &runtime, &preflight);

        let before = fixture.log_bytes();
        let (result, _) = resume(&fixture, &harness, &given);

        let text = message(&result.expect_err("a failing probe refuses"));
        assert!(
            text.contains(expected),
            "the refusal names what did not answer ({tag}): {text}"
        );
        assert!(
            text.contains(IMAGE_REF),
            "and the image it was probed inside ({tag}): {text}"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "a probe refusal precedes every recovery event ({tag})"
        );
        assert!(
            preflight.ledgers_balance(),
            "every probe invocation is settled and every slot released ({tag}); still running: \
             {:?}",
            preflight.running()
        );
        let programs: Vec<String> = runner
            .requests()
            .into_iter()
            .map(|request| request.command.program)
            .collect();
        if tag == "shell" {
            assert_eq!(
                programs,
                vec!["bash".to_owned()],
                "no agent is probed after the shell fails"
            );
        } else {
            assert_eq!(
                programs,
                vec!["bash".to_owned(), "claude".to_owned()],
                "the shell probe runs first and the agent probe second"
            );
        }
    }
}

pub(super) fn ledgers_empty_after_resume() {
    let fixture = Fixture::healthy("ledgers-empty");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let runner = RecordingRunner::default();
    let adapters = StubAdapters;
    let preflight = real_preflight(&runner, &adapters, &fixture);
    let given = Given::healthy(&fixture, &runtime, &preflight);

    let (result, _) = resume(&fixture, &harness, &given);
    result.expect("the healthy resume completes");

    let probed = preflight.probed().expect("the pre-flight certified");
    assert_eq!(probed.caps.len(), 1, "one agent was probed: {probed:?}");
    assert_eq!(
        preflight.reported_caps(),
        probed.caps,
        "the check of the recorded bindings reads what the probes reported"
    );
    assert!(
        preflight.ledgers_balance(),
        "R3 and R4 balance at the end of the pre-flight"
    );
    assert!(
        preflight.running().is_empty(),
        "no invocation is still registered as running: {:?}",
        preflight.running()
    );
    let roles: Vec<(String, bool)> = runner
        .requests()
        .into_iter()
        .map(|request| {
            (
                request.command.program.clone(),
                crate::engine::topology::identity::is_slotted(&request.invocation),
            )
        })
        .collect();
    assert_eq!(
        roles,
        vec![("bash".to_owned(), false), ("claude".to_owned(), true)],
        "the shell probe is non-slotted and the agent probe is slotted"
    );
    assert!(crate::engine::topology::identity::Reservations::new().is_empty());
    assert!(crate::engine::topology::identity::SlotTable::new().is_empty());
    assert!(crate::engine::topology::identity::InvocationLedger::new().balances());
}

pub(super) fn resume_preflight_probe_containers_reclaimed_after_refusal() {
    let fixture = Fixture::healthy("probe-reclaim");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let runner = ProbeContainerRunner {
        runtime: &runtime,
        private_root: fixture.private_root.clone(),
        run_dir: fixture.public(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        incarnation: RESUMER.to_owned(),
        policy_digest: crate::runner::policy::runner_policy_sha256(&fixture.started.runner),
        failing: "bash".to_owned(),
    };
    let adapters = StubAdapters;
    let preflight = real_preflight(&runner, &adapters, &fixture);
    let given = Given::healthy(&fixture, &runtime, &preflight);

    let before = fixture.log_bytes();
    let (result, _) = resume(&fixture, &harness, &given);

    let text = message(&result.expect_err("a shell that fails inside the image refuses"));
    assert!(text.contains("the recorded shell"), "{text}");
    assert_eq!(
        fixture.log_bytes(),
        before,
        "the refusal precedes every recovery event"
    );
    assert!(
        runtime.container_names().is_empty(),
        "every probe container is reclaimed: {:?}",
        runtime.container_names()
    );
    assert!(
        crate::runner::container::list_intents(&fixture.private_root)
            .expect("the namespace scans")
            .is_empty(),
        "and its intent went with it"
    );
    assert!(
        preflight.ledgers_balance(),
        "and the probe invocations are settled: {:?}",
        preflight.running()
    );
}

/// What a one-off binding for [`CODEX`] picks at the repair floor.
const ONE_OFF: &str = "gpt-6-astra";

/// A pre-flight that passes and reports a Codex CLI that lists these models.
struct Lists(Vec<ListedModel>);

impl RunnerPreflight for Lists {
    fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        Ok(())
    }

    fn reported_caps(&self) -> Vec<(String, Caps)> {
        let caps = Caps {
            version: "1.0".to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: false,
            read_only_mode: true,
            acp: false,
            model_list: true,
            models: Some(self.0.clone()),
        };
        vec![(CODEX.to_owned(), caps)]
    }
}

fn listed(model: &str, effort: Effort) -> ListedModel {
    ListedModel {
        name: model.to_owned(),
        efforts: vec![effort],
        retirement_at: None,
    }
}

/// The list that supports exactly what `Damage::codex_bindings` binds, where the first rung of
/// the chain runs at `rung_effort`.
fn recorded_models(rung_effort: Effort) -> Vec<ListedModel> {
    vec![
        listed(CODEX_RUNG, rung_effort),
        listed(CODEX_PRIMARY, Effort::Medium),
        listed(CODEX_ALTERNATIVE, Effort::Medium),
        listed(CODEX_SECOND_OPINION, Effort::Medium),
    ]
}

fn resume_listing(
    fixture: &Fixture,
    models: Vec<ListedModel>,
) -> Result<(Recovered, RunHandle), UpstrokeError> {
    resume_as_certified_by(
        fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &Lists(models),
        &mut HarnessTopologyHooks::new(harness()),
    )
}

/// Checks that a resume over `models` is refused because `bound` cannot run for `reason`, and that
/// it leaves the log as it was.
#[track_caller]
fn assert_cannot_continue(fixture: &Fixture, models: Vec<ListedModel>, bound: &str, reason: &str) {
    let before = fixture.log_bytes();
    let Err(error) = resume_listing(fixture, models) else {
        panic!("the run went on although {bound}, and {reason}");
    };
    assert_eq!(
        message(&error),
        format!(
            "cannot continue this run: {bound}, and {reason}. No new work started, no events were \
             appended and recorded decisions are unchanged. Restore support in the recorded runner \
             and retry, or start a new run with supported bindings."
        )
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "a refused binding changed the log"
    );
}

/// [`assert_cannot_continue`] over `supported` without `model`.
#[track_caller]
fn assert_needs_model(
    fixture: &Fixture,
    mut supported: Vec<ListedModel>,
    role: &str,
    model: &str,
    effort: Effort,
) {
    let all = supported.len();
    supported.retain(|entry| entry.name != model);
    assert_eq!(supported.len() + 1, all, "the case takes one model away");
    assert_cannot_continue(
        fixture,
        supported,
        &format!("{role} is `{CODEX}/{model}` at effort `{effort}`"),
        &format!("codex 1.0 does not list model `{model}`"),
    );
}

#[test]
fn a_continued_run_checks_every_recorded_binding() {
    the_rung_of_a_finished_task_and_every_reviewer_are_checked();
    a_chosen_one_off_binding_is_checked();
    the_rung_of_a_repair_is_in_the_list_under_its_own_name();
}

fn the_rung_of_a_finished_task_and_every_reviewer_are_checked() {
    let fixture = Fixture::build(
        "bindings-of-a-finished-task",
        Damage {
            codex_bindings: true,
            two_tasks: true,
            ..Damage::default()
        },
    );
    publish_alpha(&fixture);
    assert_eq!(
        replayed(&fixture).task_state(ALPHA),
        Some(TaskState::Merged)
    );
    for index in 0..fixture.plan.tasks.len() {
        let asked = fixture
            .started
            .reviews
            .passes_for(index, &PassBinding::new(CODEX, CODEX_RUNG));
        assert!(
            asked
                .iter()
                .all(|pass| pass.binding.model != CODEX_ALTERNATIVE),
            "no task of this fixture may reach the alternative: {asked:?}"
        );
    }

    for (role, model, effort) in [
        (
            "the implementer of task `alpha` at tier `mid`",
            CODEX_RUNG,
            Effort::High,
        ),
        ("the primary reviewer", CODEX_PRIMARY, Effort::Medium),
        (
            "the alternative reviewer",
            CODEX_ALTERNATIVE,
            Effort::Medium,
        ),
        (
            "the second opinion of task `alpha`",
            CODEX_SECOND_OPINION,
            Effort::Medium,
        ),
    ] {
        assert_needs_model(&fixture, recorded_models(Effort::High), role, model, effort);
    }
    resume_listing(&fixture, recorded_models(Effort::High))
        .map(drop)
        .expect("the list each case took one model from supports the whole run");
}

fn a_chosen_one_off_binding_is_checked() {
    let fixture = Fixture::build(
        "chosen-one-off-binding",
        Damage {
            codex_bindings: true,
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a repair without a rung asks for an agent");
    let option_index = question
        .options
        .iter()
        .position(|option| option == CODEX)
        .and_then(|index| u32::try_from(index).ok())
        .expect("codex is among the agents the question offers");
    let (chosen, display_id) = {
        let fold = replayed(&fixture);
        let entry = fold
            .registry()
            .and_then(|registry| registry.get(repair))
            .expect("the repair is registered");
        let chosen = crate::engine::topology::repair::one_off_binding(
            entry,
            repair,
            &question.id,
            option_index,
            CODEX,
        )
        .expect("the catalogue has a Codex model at the floor");
        (chosen, entry.display_id.to_string())
    };
    assert_eq!(
        (chosen.model.as_str(), chosen.effort),
        (ONE_OFF, Effort::High)
    );
    append_events(
        &fixture,
        &[TopologyEventBody::QuestionAnswered {
            data: crate::topology::events::QuestionAnswered4 {
                key: repair,
                question: question.id.clone(),
                answer: crate::topology::events::Answer4::Answered {
                    option_index,
                    binding_override: Some(chosen),
                },
                via: "terminal".to_owned(),
                text: Some(CODEX.to_owned()),
            },
        }],
    );

    let mut supported = recorded_models(Effort::Low);
    supported.push(listed(ONE_OFF, Effort::High));
    assert_needs_model(
        &fixture,
        supported.clone(),
        &format!("the binding chosen for task `{display_id}`"),
        ONE_OFF,
        Effort::High,
    );
    resume_listing(&fixture, supported)
        .map(drop)
        .expect("the list the case took one model from supports the whole run");
}

fn the_rung_of_a_repair_is_in_the_list_under_its_own_name() {
    let fixture = Fixture::build(
        "bindings-of-a-repair",
        Damage {
            codex_bindings: true,
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_rejected_repair(&fixture);
    let fold = replayed(&fixture);
    let registry = fold.registry().expect("the run has started");
    let display_id = registry
        .get(repair)
        .expect("the repair is registered")
        .display_id
        .to_string();
    let rungs: Vec<String> = registry_bindings(registry, |key| fold.binding_override(key))
        .iter()
        .filter(|bound| matches!(bound.role, BindingRole::Implementer { .. }))
        .map(ToString::to_string)
        .collect();
    let expected: Vec<String> = ["alpha", "beta", &display_id]
        .into_iter()
        .map(|task| {
            format!(
                "the implementer of task `{task}` at tier `mid` is `{CODEX}/{CODEX_RUNG}` at \
                 effort `high`"
            )
        })
        .collect();
    assert_eq!(rungs, expected);
}

#[test]
fn a_continued_run_ignores_options_nobody_chose() {
    let fixture = Fixture::build(
        "options-nobody-chose",
        Damage {
            codex_bindings: true,
            two_tasks: true,
            small_only: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let question = rejection
        .repair
        .admission
        .question()
        .expect("a repair without a rung asks for an agent");
    assert!(
        question.options.iter().any(|option| option == CODEX),
        "the question must offer codex: {:?}",
        question.options
    );
    assert_eq!(
        replayed(&fixture).task_state(repair),
        Some(TaskState::AwaitingInput)
    );
    resume_listing(&fixture, recorded_models(Effort::Low))
        .map(drop)
        .expect("nobody chose the agent whose model the list lacks");
}

#[test]
fn a_refused_binding_appends_nothing_and_a_later_try_goes_on() {
    let fixture = Fixture::build(
        "refused-binding-then-restored",
        Damage {
            codex_bindings: true,
            ..Damage::default()
        },
    );
    let bindings_of = |fold: &TopologyFold| {
        registry_bindings(fold.registry().expect("the run has started"), |key| {
            fold.binding_override(key)
        })
    };
    let recorded = bindings_of(&replayed(&fixture));
    let rung = "the implementer of task `alpha` at tier `mid` is `codex/gpt-5.6-sol` at effort \
                `high`";
    let with_the_rung = |rung: ListedModel| {
        let mut models = recorded_models(Effort::High);
        models.retain(|entry| entry.name != CODEX_RUNG);
        models.push(rung);
        models
    };
    let retiring = |at: &str| ListedModel {
        retirement_at: Some(at.to_owned()),
        ..listed(CODEX_RUNG, Effort::High)
    };

    assert_needs_model(
        &fixture,
        recorded_models(Effort::High),
        "the implementer of task `alpha` at tier `mid`",
        CODEX_RUNG,
        Effort::High,
    );
    assert_cannot_continue(
        &fixture,
        with_the_rung(ListedModel {
            efforts: Effort::ALL
                .into_iter()
                .filter(|effort| *effort != Effort::High)
                .collect(),
            ..listed(CODEX_RUNG, Effort::High)
        }),
        rung,
        "codex 1.0 lists model `gpt-5.6-sol` without the effort level `high`",
    );
    assert_cannot_continue(
        &fixture,
        with_the_rung(retiring(TS)),
        rung,
        &format!("model `gpt-5.6-sol` was retired on {TS}"),
    );

    // One second after the time that `Frozen` shows, and long past by the clock of the system.
    let (_recovered, handle) =
        resume_listing(&fixture, with_the_rung(retiring("2026-08-23T09:41:03Z")))
            .expect("the run goes on once its bindings are supported");
    assert_eq!(bindings_of(&handle.fold), recorded);
}

#[test]
fn a_finished_run_closes_although_its_model_is_retired() {
    let tag = "finished-with-a-retired-model";
    let fixture = Fixture::build(
        tag,
        Damage {
            codex_bindings: true,
            ..Damage::default()
        },
    );
    publish_alpha(&fixture);
    prune_the_planted_candidate_pins(&fixture, &[ALPHA], tag);
    let retired = || {
        let mut models = recorded_models(Effort::High);
        for entry in &mut models {
            if entry.name == CODEX_RUNG {
                entry.retirement_at = Some(TS.to_owned());
            }
        }
        models
    };
    assert_cannot_continue(
        &fixture,
        retired(),
        "the implementer of task `alpha` at tier `mid` is `codex/gpt-5.6-sol` at effort `high`",
        &format!("model `gpt-5.6-sol` was retired on {TS}"),
    );

    append_events(&fixture, &[run_finished(RunOutcome::Complete, None)]);
    fixture
        .manager()
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("the execution root the run left behind");
    let Err(error) = resume_listing(&fixture, retired()) else {
        panic!("a finished run went on");
    };
    let text = message(&error);
    assert!(text.contains("already finished as `complete`"), "{text}");
    assert!(
        fixture.public().join("report.json").is_file(),
        "the run is closed with its report"
    );
}
