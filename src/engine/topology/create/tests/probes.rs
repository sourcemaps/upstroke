use super::*;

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
