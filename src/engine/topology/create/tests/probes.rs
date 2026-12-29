use super::*;
use crate::agent::ListedModel;
use crate::ir::Effort;
use crate::review::{PassBinding, ReviewPlan};

#[test]
fn the_creation_ledger_accounts_every_probe_process() {
    let runner = FailsTheSecondRequest::default();
    let source = TwoRequestSource::default();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);
    let probes = RunnerProbes {
        shell: crate::gates::ShellKind::Sh,
        workspace: std::env::temp_dir(),
        adapters: &source,
        policy_digest: host_digest(),
        probed: Default::default(),
        pools: Vec::new(),
    };

    probes
        .agent(AGENT, &pair.agent_probe(&runner))
        .expect_err("the adapter's second request refuses");

    let ledger = ledger.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        (ledger.completed(), ledger.cancelled()),
        (1, 1),
        "the ledger accounts {} completed and {} cancelled; two processes ran, one \
         answered and one did not, so it must hold both — (0, 1) is the pre-repair \
         reading, in which the *successful* process is the one recorded cancelled",
        ledger.completed(),
        ledger.cancelled()
    );
    assert!(
        ledger.balances(),
        "every registration is settled exactly once on the failure path too"
    );
    assert!(
        ledger.running().is_empty(),
        "a refused probe left an invocation running: {:?}",
        ledger.running()
    );

    let slots = ledger.slots();
    assert!(
        slots.is_empty(),
        "the refused probe kept its slot pair: held {:?}, pending {:?}",
        slots.holders(),
        slots.pending()
    );
}

#[test]
fn the_production_probes_run_both_halves_through_the_runs_runner() {
    let runner = RecordingRunner::default();
    let source = OneSource::default();
    let ledger = std::sync::Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);
    let probes = RunnerProbes {
        shell: crate::gates::ShellKind::Sh,
        workspace: std::env::temp_dir(),
        adapters: &source,
        policy_digest: host_digest(),
        probed: Default::default(),
        pools: Vec::new(),
    };
    assert_eq!(probes.policy_digest(), host_digest());

    let shell_id = PreflightIdentities::shell(0).expect("the shell probe identity");
    probes
        .shell(shell_id.clone(), &pair.shell_probe(&runner))
        .expect("the recorded shell runs `exit 0`");
    let requests = runner.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].invocation, shell_id, "the identity is carried");
    assert_eq!(
        requests[0].role,
        crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Shell),
        "the shell probe is non-slotted, and the role says so"
    );
    assert!(requests[0].agent.is_none(), "it certifies no CLI");
    assert_eq!(
        requests[0].command.program,
        crate::gates::ShellKind::Sh.program(),
        "the recorded shell, not some other one"
    );

    probes
        .agent(AGENT, &pair.agent_probe(&runner))
        .expect("the adapter is probed");
    assert_eq!(
        *source
            .adapter
            .probed
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
        1,
        "the agent probe did not reach its adapter"
    );
    let requests = runner.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(
        requests[1].role,
        crate::runner::ExecutionRole::Probe(crate::runner::ProbeTarget::Agent(
            crate::runner::AgentId::new(AGENT)
        )),
        "an agent probe is slotted, and the role says so"
    );

    let refusal = probes
        .agent("no-such-agent", &pair.agent_probe(&runner))
        .expect_err("an unregistered agent refuses");
    assert!(
        refusal.to_string().contains("no-such-agent"),
        "the refusal does not name the agent: {refusal}"
    );
    assert_eq!(
        runner.requests().len(),
        2,
        "a process was started for an agent with no adapter"
    );
}

#[test]
fn an_agent_probe_registers_only_into_the_pair_its_caller_bound() {
    let runner = RecordingRunner::default();
    let probes = RunsThroughWhatItIsHanded::new(false);

    let ledger = Mutex::new(InvocationLedger::new());
    let granted = ProbePair::grant(&ledger);

    let other_ledger = Mutex::new(InvocationLedger::new());
    let unbound = ProbePair::grant(&other_ledger);

    probes
        .agent(AGENT, &granted.agent_probe(&runner))
        .expect("the probe runs through the boundary it was handed");
    assert!(
        RunsThroughWhatItIsHanded::taken(&probes.agent_result).is_ok(),
        "the boundary refused the probe's own request"
    );

    let accounted = ledger.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        (accounted.completed(), accounted.cancelled()),
        (1, 0),
        "the granted pair did not account the process the probe ran"
    );
    drop(accounted);
    assert!(
        other_ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .completed()
            == 0,
        "a pair nobody was handed accounted a probe process, so the two alias"
    );
    assert!(granted.balances() && unbound.balances());
}

#[test]
fn the_two_probe_paths_refuse_each_others_identities() {
    let runner = RecordingRunner::default();
    let probes = RunsThroughWhatItIsHanded::new(true);
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);

    let shell_id = PreflightIdentities::shell(0).expect("the shell identity");
    probes
        .shell(shell_id, &pair.shell_probe(&runner))
        .expect_err("a slotted identity on the non-slotted boundary is refused");
    let refusal = RunsThroughWhatItIsHanded::taken(&probes.shell_result)
        .expect_err("the boundary refused it");
    assert!(
        refusal.contains("holds no slots"),
        "the shell boundary refused for some other reason: {refusal}"
    );

    probes
        .agent(AGENT, &pair.agent_probe(&runner))
        .expect_err("a non-slotted identity on the slotted boundary is refused");
    let refusal = RunsThroughWhatItIsHanded::taken(&probes.agent_result)
        .expect_err("the boundary refused it");
    assert!(
        refusal.contains("takes no slot"),
        "the agent boundary refused for some other reason: {refusal}"
    );

    assert!(
        runner.requests().is_empty(),
        "a refused identity reached the run's Runner: {:?}",
        runner.requests()
    );
    assert!(
        pair.balances(),
        "a refusal left the pair unbalanced: {:?}",
        ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .running()
    );
}

#[test]
fn the_shell_probe_registers_without_taking_a_slot() {
    let runner = RecordingRunner::default();
    let probes = RunsThroughWhatItIsHanded::new(false);
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);

    let shell_id = PreflightIdentities::shell(0).expect("the shell identity");
    probes
        .shell(shell_id.clone(), &pair.shell_probe(&runner))
        .expect("the shell probe runs");

    let accounted = ledger.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        (accounted.completed(), accounted.cancelled()),
        (1, 0),
        "the shell probe was not accounted in the granted pair"
    );
    assert!(
        accounted.slots().is_empty() && accounted.slots().granted() == 0,
        "the shell probe took a slot pair"
    );
    drop(accounted);
    assert_eq!(runner.requests().len(), 1);
    assert_eq!(runner.requests()[0].invocation, shell_id);
    assert!(pair.balances());
}

#[test]
fn a_probe_that_registers_nothing_does_not_move_the_grant() {
    let runner = RecordingRunner::default();
    let probes = IgnoresTheCapability::agent_only();
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);

    let before = pair.accounted();
    probes
        .agent(AGENT, &pair.agent_probe(&runner))
        .expect("the double returns Ok having run through an authority of its own");
    assert_eq!(
        pair.accounted(),
        before,
        "the substituted probe moved the grant, so this proves nothing about the empty case"
    );
    assert_eq!(
        probes.elsewhere.requests().len(),
        1,
        "the double ran nothing at all, so the substitution is not what is measured"
    );
    assert!(
        runner.requests().is_empty(),
        "the run's own Runner served the substituted probe"
    );
    assert!(
        pair.balances(),
        "an empty pair balances — which is exactly why the balance alone was never \
         evidence that a probe had used it, and why P4 asks the grant instead"
    );
}

#[test]
fn a_probe_that_substitutes_its_own_authority_is_refused_at_p4() {
    for (label, probes) in [
        ("shell", IgnoresTheCapability::shell_only()),
        ("agent", IgnoresTheCapability::agent_only()),
    ] {
        let fixture = Fixture::new(&format!("substituted-{label}"));
        let refs = FakeRefs::empty();
        let mut hooks = TestHooks::new();
        let mut driver = Driver::new(&fixture, &probes, &refs);
        let refused = driver.run(&mut hooks).err().unwrap_or_else(|| {
            panic!(
                "{label}: creation certified a pre-flight whose probe ran nothing through the \
                 granted pair"
            )
        });
        let text = format!("{}", refused.error);
        assert!(
            text.contains("registered nothing"),
            "{label}: refused for some other reason: {text}"
        );
        assert!(
            matches!(*refused.disposition, Disposition::BothHalvesRemoved { .. }),
            "{label}: {:?}",
            refused.disposition
        );
        assert!(!fixture.private().exists(), "{label}");
        assert!(!fixture.public().exists(), "{label}");
        assert_eq!(
            probes.elsewhere.requests().len(),
            1,
            "{label}: the double did not substitute anything"
        );
    }

    let fixture = Fixture::new("substituted-second-agent");
    let probes = IgnoresTheCapability::only_the_agent(SECOND_AGENT);
    let refs = FakeRefs::empty();
    let mut hooks = TestHooks::new();
    let mut driver = Driver::new(&fixture, &probes, &refs);
    driver.agents = vec![AGENT.to_owned(), SECOND_AGENT.to_owned()];
    let refused = driver
        .run(&mut hooks)
        .expect_err("the second agent's probe substituted its own authority");
    let text = format!("{}", refused.error);
    assert!(
        text.contains("registered nothing") && text.contains(SECOND_AGENT),
        "the refusal does not name the agent that substituted: {text}"
    );
    assert!(
        !text.contains(&format!("`{AGENT}`")),
        "the refusal blames the agent that did use its capability: {text}"
    );
}

#[test]
fn the_grant_counts_a_probe_process_that_started_and_failed() {
    let runner = RefusesEveryRequest::default();
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);

    let before = pair.accounted();
    pair.agent_probe(&runner)
        .run_blocking(&probe_request_for(
            PreflightIdentities::agent(AGENT, 0).expect("an agent identity"),
            Some(AGENT),
        ))
        .expect_err("the runner refuses every request");

    assert_eq!(
        *runner.seen.lock().unwrap_or_else(PoisonError::into_inner),
        1,
        "the request never reached the runner, so this measures nothing"
    );
    let accounted = ledger.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        (accounted.completed(), accounted.cancelled()),
        (0, 1),
        "the failing process was not accounted as a cancel"
    );
    drop(accounted);
    assert!(
        pair.accounted() > before,
        "a probe process that started and failed did not move the grant, so P4 would refuse \
         it with `registered nothing` — which is not what happened"
    );
    assert!(
        pair.balances(),
        "the failure path did not settle its registration"
    );
}

#[test]
fn the_granted_pairs_balance_answers_for_the_ledger_and_the_slots() {
    use crate::engine::topology::identity::{Admission, SlotPair};
    use crate::engine::topology::select::Standing;

    let ledger = Mutex::new(InvocationLedger::new());
    let pair = ProbePair::grant(&ledger);
    assert!(pair.balances(), "a fresh pair balances");

    let slotted = |id: &crate::runner::InvocationId| {
        ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .register_slotted(
                id,
                SlotPair {
                    agent: AGENT.to_owned(),
                    pool: None,
                },
                &Standing::preflight(),
            )
            .expect("the registration")
    };
    let settle = |id: &crate::runner::InvocationId, complete: bool| {
        let mut ledger = ledger.lock().unwrap_or_else(PoisonError::into_inner);
        if complete {
            ledger.complete(id)
        } else {
            ledger.cancel(id)
        }
        .expect("the settlement")
    };

    let first = PreflightIdentities::agent(AGENT, 0).expect("a probe identity");
    assert_eq!(slotted(&first), Admission::Granted);
    assert!(
        !pair.balances(),
        "a registration running with its pair held balanced"
    );

    let second = PreflightIdentities::agent(AGENT, 1).expect("a probe identity");
    assert_eq!(
        slotted(&second),
        Admission::Pending,
        "the one slot of `{AGENT}` is held, so the second waits"
    );
    assert_eq!(
        settle(&second, false),
        Vec::<crate::runner::InvocationId>::new(),
        "withdrawing the waiting request grants nothing"
    );
    assert!(
        !pair.balances(),
        "the first still holds its pair, so the table cannot balance"
    );

    assert_eq!(
        settle(&first, true),
        Vec::<crate::runner::InvocationId>::new(),
        "nothing waits behind the first once the second withdrew"
    );
    assert!(
        pair.balances(),
        "a settled registration and a released pair did not balance"
    );
    assert!(
        ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .slots()
            .is_empty(),
        "and the slot table is empty again"
    );
}

const PRIMARY: &str = "gpt-6.2-sol";
const ALTERNATIVE: &str = "gpt-6.2-astra";
const SECOND_OPINION: &str = "gpt-6.3-astra";

/// The run record of the fixture with its rung on `rung_model` and with reviews on, by
/// [`PRIMARY`], [`ALTERNATIVE`] and the second opinion given.
fn reviewed_record(rung_model: &str, second_opinion: Option<&str>) -> RunStarted4 {
    let codex = |model: &str| PassBinding::new(AGENT, model);
    let mut reviewed = record(&agents(), crate::runner::policy::host_policy());
    for chain in &mut reviewed.chains {
        for rung in chain.bindings.iter_mut().flatten() {
            rung.model = rung_model.to_owned();
        }
    }
    reviewed.reviews = ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(true),
        primary: Some(codex(PRIMARY)),
        alternative: Some(codex(ALTERNATIVE)),
        second_opinion: vec![second_opinion.map(codex)],
        ..ReviewPlan::default()
    };
    with_its_registry(reviewed)
}

/// The list that supports exactly what `reviewed_record(RUNG_MODEL, Some(SECOND_OPINION))` binds:
/// the rung at `low`, the effort of tier `small`, and the reviewers at `high`.
fn reviewed_models() -> Vec<ListedModel> {
    vec![
        listed(RUNG_MODEL, &[Effort::Low]),
        listed(PRIMARY, &[Effort::High]),
        listed(ALTERNATIVE, &[Effort::High]),
        listed(SECOND_OPINION, &[Effort::High]),
    ]
}

/// Creates a run from `record` where the Codex CLI lists `models` and the clock shows `clock`'s
/// time, or returns the error the command ends with.
fn create_listing(
    fixture: &Fixture,
    record: RunStarted4,
    models: Vec<ListedModel>,
    clock: Fixed,
) -> Result<(), String> {
    let mut probes = RecordingProbes::new(&host_digest());
    probes.reported = vec![(AGENT.to_owned(), codex_caps(models))];
    let refs = FakeRefs::empty();
    let mut driver = Driver::new(fixture, &probes, &refs);
    driver.record = Some(record);
    driver.clock = clock;
    driver
        .run(&mut TestHooks::new())
        .map(drop)
        .map_err(|refused| refused.into_error().to_string())
}

/// Checks that creation from `record` over `models` ends with `expected` right after the probes,
/// and that both halves of the run are gone.
#[track_caller]
fn assert_not_created(record: RunStarted4, models: Vec<ListedModel>, clock: Fixed, expected: &str) {
    let fixture = Fixture::new("unsupported-binding");
    let refusal = create_listing(&fixture, record, models, clock)
        .expect_err("a run with a binding its CLI does not support was created");
    assert!(
        refusal.contains(&format!(
            "stopped at {}: {expected} both halves were reclaimed",
            Prefix::P3c.name()
        )),
        "expected: {expected}\nrefused with: {refusal}"
    );
    assert!(!fixture.public().exists(), "the public half is left behind");
    assert!(
        !fixture.private().exists(),
        "the private half is left behind"
    );
}

#[test]
fn a_new_run_checks_each_role_at_its_own_effort() {
    const ADVICE: &str = "No new work started. Pin a model that `codex debug models` lists with \
                          this effort level, or upgrade the Codex CLI.";
    const WITHOUT_ALTERNATIVE: &str = " To run without a reviewer from another model family, set \
                                       `[routing] review = { cross_family = false }`; a model can \
                                       then review its own work.";

    let record = reviewed_record(RUNG_MODEL, Some(SECOND_OPINION));
    let asked = record
        .reviews
        .passes_for(0, &PassBinding::new(AGENT, RUNG_MODEL));
    assert_eq!(
        asked
            .iter()
            .map(|pass| pass.binding.model.as_str())
            .collect::<Vec<_>>(),
        [PRIMARY, SECOND_OPINION],
        "the one task of this record must not reach the alternative"
    );

    for (role, model, effort, more) in [
        (
            "the implementer of task `alpha` at tier `small`",
            RUNG_MODEL,
            Effort::Low,
            "",
        ),
        ("the primary reviewer", PRIMARY, Effort::High, ""),
        (
            "the alternative reviewer",
            ALTERNATIVE,
            Effort::High,
            WITHOUT_ALTERNATIVE,
        ),
        (
            "the second opinion of task `alpha`",
            SECOND_OPINION,
            Effort::High,
            "",
        ),
    ] {
        let bound =
            format!("cannot start this run: {role} is `codex/{model}` at effort `{effort}`");

        let mut without_the_model = reviewed_models();
        without_the_model.retain(|entry| entry.name != model);
        assert_not_created(
            record.clone(),
            without_the_model,
            Fixed::default(),
            &format!("{bound}, and codex 1.0 does not list model `{model}`. {ADVICE}{more}"),
        );

        let mut without_the_effort = reviewed_models();
        for entry in &mut without_the_effort {
            if entry.name == model {
                entry.efforts = Effort::ALL.into_iter().filter(|e| *e != effort).collect();
            }
        }
        assert_not_created(
            record.clone(),
            without_the_effort,
            Fixed::default(),
            &format!(
                "{bound}, and codex 1.0 lists model `{model}` without the effort level \
                 `{effort}`. {ADVICE}{more}"
            ),
        );
    }

    let on_the_reviewers_model = reviewed_record(PRIMARY, None);
    let asked = on_the_reviewers_model
        .reviews
        .passes_for(0, &PassBinding::new(AGENT, PRIMARY));
    assert_eq!(
        asked
            .iter()
            .map(|pass| pass.binding.model.as_str())
            .collect::<Vec<_>>(),
        [ALTERNATIVE],
        "the task of this record must reach the alternative"
    );
    assert_not_created(
        on_the_reviewers_model,
        vec![listed(PRIMARY, &[Effort::Low, Effort::High])],
        Fixed::default(),
        &format!(
            "cannot start this run: the alternative reviewer is `codex/{ALTERNATIVE}` at effort \
             `high`, and codex 1.0 does not list model `{ALTERNATIVE}`. \
             {ADVICE}{WITHOUT_ALTERNATIVE}"
        ),
    );
}

#[test]
fn a_new_run_ignores_models_it_does_not_bind() {
    let only_the_bound = reviewed_models();
    let mut and_an_unusable_one = reviewed_models();
    and_an_unusable_one.push(ListedModel {
        retirement_at: Some("2020-01-01T00:00:00Z".to_owned()),
        ..listed("gpt-6-astra", &[])
    });
    for models in [only_the_bound, and_an_unusable_one] {
        let fixture = Fixture::new("unbound-models");
        create_listing(
            &fixture,
            reviewed_record(RUNG_MODEL, Some(SECOND_OPINION)),
            models,
            Fixed::default(),
        )
        .expect("every model the record binds is supported");
        assert!(committed_first_line(&fixture.public()).is_some());
    }
}

#[test]
fn a_new_run_refuses_a_retired_model_by_its_own_clock() {
    const RETIREMENT: &str = "2031-05-06T07:08:09Z";
    let showing = |now: &str| Fixed {
        now: now.to_owned(),
        ..Fixed::default()
    };
    let retiring = || {
        vec![ListedModel {
            retirement_at: Some(RETIREMENT.to_owned()),
            ..listed(RUNG_MODEL, &[Effort::Low])
        }]
    };
    let record = record(&agents(), crate::runner::policy::host_policy());

    let fixture = Fixture::new("before-the-retirement");
    create_listing(
        &fixture,
        record.clone(),
        retiring(),
        showing("2031-05-06T07:08:08Z"),
    )
    .expect("the model works until the second it retires");
    assert!(committed_first_line(&fixture.public()).is_some());

    assert_not_created(
        record,
        retiring(),
        showing(RETIREMENT),
        &format!(
            "cannot start this run: the implementer of task `alpha` at tier `small` is \
             `codex/{RUNG_MODEL}` at effort `low`, and model `{RUNG_MODEL}` was retired on \
             {RETIREMENT}. No new work started. Pin a model that `codex debug models` lists with \
             this effort level, or upgrade the Codex CLI."
        ),
    );
}

#[test]
fn a_new_run_with_reviews_off_checks_no_reviewer() {
    let mut record = reviewed_record(RUNG_MODEL, Some(SECOND_OPINION));
    record.reviews.enabled = Some(false);
    let fixture = Fixture::new("reviews-off");
    create_listing(
        &fixture,
        with_its_registry(record),
        bound_models(),
        Fixed::default(),
    )
    .expect("the reviewers this record names never run");
    assert!(committed_first_line(&fixture.public()).is_some());
}
