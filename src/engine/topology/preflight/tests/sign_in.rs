use super::*;

#[test]
fn a_second_profiled_pool_that_is_signed_out_refuses_naming_that_pool_and_its_profile() {
    let cli = Arc::new(ClaudeCli::answering(
        answers_signed_in_under_the_first_profile_only,
    ));
    let pools = two_profiled_pools();
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    let error = preflight
        .certify(&host_policy())
        .expect_err("the second pool's account is signed out, so the pre-flight refuses");

    let text = a_sign_in_refusal(&error);
    assert!(
        text.contains(&format!(
            "pool `spare`'s account, the credential profile directory `{SECOND_DIRECTORY}`"
        )),
        "the refusal names the signed-out pool and its profile: {text}"
    );
    assert!(
        text.contains(&format!(
            "`claude auth login` with `CLAUDE_CONFIG_DIR` set to `{SECOND_DIRECTORY}`"
        )),
        "and says how to sign that profile in: {text}"
    );
    assert!(
        !text.contains("`max`") && !text.contains(&format!("`{EXISTING_DIRECTORY}`")),
        "the signed-in pool is not the one named: {text}"
    );
    assert_eq!(
        cli.discoveries(),
        vec![
            (
                "p.agent-claude-code.o2".to_owned(),
                Some(PathBuf::from(EXISTING_DIRECTORY))
            ),
            (
                "p.agent-claude-code.o18".to_owned(),
                Some(PathBuf::from(SECOND_DIRECTORY))
            ),
        ],
        "the first pool's discovery keeps the adapter's identity, the second's has its own, \
         and each runs under its own pool's profile"
    );
    assert!(preflight.probed().is_none(), "nothing was certified");
    assert!(preflight.ledgers_balance(), "{:?}", preflight.running());
}

#[test]
fn every_profiled_pool_signed_in_certifies_and_every_discovery_is_registered_and_settled() {
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in));
    let pools = [
        pool("max", AGENT, Some(EXISTING_DIRECTORY)),
        pool("spare", AGENT, Some(SECOND_DIRECTORY)),
        pool("third", AGENT, Some(THIRD_DIRECTORY)),
    ];
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    preflight
        .certify(&host_policy())
        .expect("every account the run would use is signed in");

    let identities: Vec<String> = cli
        .requests()
        .iter()
        .map(|request| request.invocation.render())
        .collect();
    assert_eq!(
        identities,
        [
            "p.shell.o0",
            "p.agent-claude-code.o0",
            "p.agent-claude-code.o1",
            "p.agent-claude-code.o2",
            "p.agent-claude-code.o18",
            "p.agent-claude-code.o34",
        ],
        "the shell, the two capability probes, then one discovery per profiled pool, the two \
         further pools' at identities of their own"
    );
    assert_eq!(
        cli.discoveries()
            .into_iter()
            .map(|(_, profile)| profile)
            .collect::<Vec<_>>(),
        [EXISTING_DIRECTORY, SECOND_DIRECTORY, THIRD_DIRECTORY]
            .map(|profile| Some(PathBuf::from(profile)))
            .to_vec(),
        "each pool's discovery under its own profile, in file order"
    );
    assert_eq!(
        preflight.settlements(),
        (6, 0),
        "six processes registered and each completed once"
    );
    assert!(preflight.running().is_empty(), "{:?}", preflight.running());
    assert!(preflight.ledgers_balance());
    assert_eq!(
        preflight.probed().map(|probed| probed.agents),
        Some(vec![AGENT.to_owned()])
    );
}

#[test]
fn an_unprofiled_agent_whose_default_account_is_signed_out_refuses_naming_that_account() {
    let cli = ClaudeCli::answering(answers_signed_out);
    let pools = [pool("max", AGENT, None)];
    let preflight = claude_code_preflight(&cli, &pools);

    let error = preflight
        .certify(&host_policy())
        .expect_err("the default account is signed out, so the pre-flight refuses");

    let text = a_sign_in_refusal(&error);
    assert!(
        text.contains(
            "under pool `max`'s account, as `max` names no credential profile, so it runs under \
             the agent's default account"
        ),
        "the refusal names the agent's default account: {text}"
    );
    assert!(
        text.ends_with("(`claude auth login`)") && !text.contains("CLAUDE_CONFIG_DIR"),
        "and how to sign it in, with no profile: {text}"
    );
    assert_eq!(
        cli.discoveries(),
        vec![("p.agent-claude-code.o2".to_owned(), None)],
        "one discovery, under no profile"
    );
    assert!(preflight.ledgers_balance());
}

#[test]
fn a_discovery_that_cannot_say_whether_the_account_is_signed_in_certifies() {
    fn no_json(_profile: Option<&Path>) -> ProcessOutput {
        answered(1, "error: unknown command 'auth'")
    }
    fn timed_out(_profile: Option<&Path>) -> ProcessOutput {
        ProcessOutput {
            code: None,
            timed_out: true,
            ..answered(0, "")
        }
    }

    for (label, auth_status) in [
        ("no JSON", no_json as fn(Option<&Path>) -> ProcessOutput),
        ("a timeout", timed_out),
    ] {
        for pools in [Vec::new(), two_profiled_pools().to_vec()] {
            let cli = Arc::new(ClaudeCli::answering(auth_status));
            let runner = profiled_over(&cli, &pools);
            let preflight = claude_code_preflight(&*runner, &pools);

            preflight.certify(&host_policy()).unwrap_or_else(|error| {
                panic!("{label} is an unknown sign-in, which passes: {error}")
            });
            assert_eq!(
                cli.discoveries().len(),
                pools.len().max(1),
                "{label}: one discovery per profiled pool, or one under the default account"
            );
            assert!(preflight.ledgers_balance(), "{label}");
        }
    }
}

#[test]
fn a_fresh_runs_probes_refuse_a_signed_out_pool_in_the_resumes_words() {
    use crate::engine::topology::create::Probes as _;

    let pools = two_profiled_pools();
    let cli = Arc::new(ClaudeCli::answering(
        answers_signed_in_under_the_first_profile_only,
    ));
    let runner = profiled_over(&cli, &pools);
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = crate::engine::topology::create::ProbePair::grant(&ledger);
    let probes = crate::engine::topology::create::RunnerProbes::new(
        ShellKind::Bash,
        PathBuf::from("."),
        &crate::agent::BuiltinAdapters,
        String::new(),
    )
    .with_pools(&pools);

    let on_fresh = probes
        .agent(AGENT, &pair.agent_probe(&*runner))
        .expect_err("the second pool's account is signed out, so the fresh run's probe refuses");

    let text = a_sign_in_refusal(&on_fresh);
    assert!(text.contains("pool `spare`"), "{text}");
    assert!(
        probes.probed_caps().is_empty(),
        "a refused agent's capabilities are not recorded"
    );
    assert_eq!(
        cli.discoveries()
            .into_iter()
            .map(|(identity, _)| identity)
            .collect::<Vec<_>>(),
        ["p.agent-claude-code.o2", "p.agent-claude-code.o18"]
    );
    assert!(pair.balances(), "every process the fresh probe ran settled");

    let resumed_cli = Arc::new(ClaudeCli::answering(
        answers_signed_in_under_the_first_profile_only,
    ));
    let resumed_runner = profiled_over(&resumed_cli, &pools);
    let on_resume = claude_code_preflight(&*resumed_runner, &pools)
        .certify(&host_policy())
        .expect_err("a resume refuses the same pool");
    assert_eq!(
        text,
        on_resume.to_string(),
        "one refusal, worded once, on both paths"
    );
}

#[test]
fn a_profiled_pool_on_the_container_runner_is_refused_before_any_discovery() {
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in));
    let pools = two_profiled_pools();
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    let error = preflight
        .certify(&container_policy())
        .expect_err("a profile on the container runner is refused");

    let text = error.to_string();
    assert!(
        text.ends_with(PROFILE_REFUSAL_CLOSING) && text.contains("host runner only"),
        "the profile refusal, as before: {text}"
    );
    assert!(
        cli.discoveries().is_empty(),
        "no discovery ran: {:?}",
        cli.discoveries()
    );
    assert!(
        cli.requests().is_empty(),
        "nor anything else: {:?}",
        cli.requests()
    );
    assert_eq!(preflight.settlements(), (0, 0), "nothing was registered");
}

#[test]
fn lists_each_account_an_agents_pools_use_once_in_file_order() {
    let pools = [
        pool("max", AGENT, None),
        pool("work", OTHER, Some(THIRD_DIRECTORY)),
        pool("spare", AGENT, Some(SECOND_DIRECTORY)),
        pool("again", AGENT, None),
        pool("twice", AGENT, Some(SECOND_DIRECTORY)),
    ];

    assert_eq!(
        Account::of_agent(&pools, AGENT).expect("two accounts are within the cap"),
        vec![
            Account::Default {
                pool: Some("max".to_owned())
            },
            Account::Profile {
                pool: "spare".to_owned(),
                profile: PathBuf::from(SECOND_DIRECTORY)
            },
        ],
        "the default account, named by the first pool that uses it, then the profile, named by \
         the first pool that names it; another agent's pool is not one of them"
    );
    assert_eq!(
        Account::of_agent(&pools, "nobody-pools-this").expect("one account is within the cap"),
        vec![Account::Default { pool: None }],
        "an agent with no pool in the run uses its default account alone"
    );
}

#[test]
fn refuses_a_first_pools_signed_out_default_account_though_its_profiled_spare_is_signed_in() {
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in_under_a_profile_only));
    let pools = a_default_pool_then_a_profiled_spare();
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    let error = preflight
        .certify(&host_policy())
        .expect_err("the first pool's default account is signed out, so the pre-flight refuses");

    let text = a_sign_in_refusal(&error);
    assert!(
        text.contains(&format!("is not signed in under {MAX_DEFAULT_ACCOUNT}; ")),
        "the refusal names the first pool and the agent's default account: {text}"
    );
    assert!(
        text.ends_with("(`claude auth login`)") && !text.contains("CLAUDE_CONFIG_DIR"),
        "and how to sign the default account in, with no profile: {text}"
    );
    assert!(
        !text.contains("`spare`") && !text.contains(SECOND_DIRECTORY),
        "the signed-in spare is not the one named: {text}"
    );
    assert_eq!(
        cli.discoveries(),
        vec![("p.agent-claude-code.o2".to_owned(), None)],
        "the default account's discovery reaches the CLI under no profile, at the adapter's own \
         identity, and refuses there: the spare is not discovered"
    );
    assert!(preflight.probed().is_none(), "nothing was certified");
    assert!(preflight.ledgers_balance(), "{:?}", preflight.running());
}

#[test]
fn certifies_a_signed_in_default_account_and_profiled_spare_settling_every_discovery() {
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in));
    let pools = a_default_pool_then_a_profiled_spare();
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    preflight
        .certify(&host_policy())
        .expect("both accounts the run would use are signed in");

    let identities: Vec<String> = cli
        .requests()
        .iter()
        .map(|request| request.invocation.render())
        .collect();
    assert_eq!(
        identities,
        [
            "p.shell.o0",
            "p.agent-claude-code.o0",
            "p.agent-claude-code.o1",
            "p.agent-claude-code.o2",
            "p.agent-claude-code.o18",
        ],
        "the shell, the two capability probes, then the default account's discovery and the \
         spare's, at an identity of its own"
    );
    assert_eq!(
        cli.discoveries()
            .into_iter()
            .map(|(_, profile)| profile)
            .collect::<Vec<_>>(),
        vec![None, Some(PathBuf::from(SECOND_DIRECTORY))],
        "the default account's discovery under no profile, then the spare's under its own"
    );
    assert_eq!(
        preflight.settlements(),
        (5, 0),
        "five processes registered and each completed once"
    );
    assert!(preflight.running().is_empty(), "{:?}", preflight.running());
    assert!(preflight.ledgers_balance());
    assert_eq!(
        preflight.probed().map(|probed| probed.agents),
        Some(vec![AGENT.to_owned()])
    );
}

#[test]
fn refuses_a_signed_out_default_account_on_a_fresh_run_in_the_resumes_words() {
    use crate::engine::topology::create::Probes as _;

    let pools = a_default_pool_then_a_profiled_spare();
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in_under_a_profile_only));
    let runner = profiled_over(&cli, &pools);
    let ledger = Mutex::new(InvocationLedger::new());
    let pair = crate::engine::topology::create::ProbePair::grant(&ledger);
    let probes = crate::engine::topology::create::RunnerProbes::new(
        ShellKind::Bash,
        PathBuf::from("."),
        &crate::agent::BuiltinAdapters,
        String::new(),
    )
    .with_pools(&pools);

    let on_fresh = probes
        .agent(AGENT, &pair.agent_probe(&*runner))
        .expect_err("the first pool's default account is signed out, so the fresh probe refuses");

    let text = a_sign_in_refusal(&on_fresh);
    assert!(text.contains(MAX_DEFAULT_ACCOUNT), "{text}");
    assert!(
        probes.probed_caps().is_empty(),
        "a refused agent's capabilities are not recorded"
    );
    assert_eq!(
        cli.discoveries(),
        vec![("p.agent-claude-code.o2".to_owned(), None)],
        "the default account's discovery refuses, and the spare is not discovered"
    );
    assert!(pair.balances(), "every process the fresh probe ran settled");

    let resumed_cli = Arc::new(ClaudeCli::answering(answers_signed_in_under_a_profile_only));
    let resumed_runner = profiled_over(&resumed_cli, &pools);
    let on_resume = claude_code_preflight(&*resumed_runner, &pools)
        .certify(&host_policy())
        .expect_err("a resume refuses the same account");
    assert_eq!(
        text,
        on_resume.to_string(),
        "one refusal, worded once, on both paths"
    );
}

#[test]
fn refuses_a_later_unprofiled_pools_signed_out_default_account_discovered_under_no_profile() {
    let cli = Arc::new(ClaudeCli::answering(answers_signed_in_under_a_profile_only));
    let pools = [
        pool("max", AGENT, Some(EXISTING_DIRECTORY)),
        pool("spare", AGENT, None),
    ];
    let runner = profiled_over(&cli, &pools);
    let preflight = claude_code_preflight(&*runner, &pools);

    let error = preflight
        .certify(&host_policy())
        .expect_err("the later pool's default account is signed out, so the pre-flight refuses");

    let text = a_sign_in_refusal(&error);
    assert!(
        text.contains(
            "is not signed in under pool `spare`'s account, as `spare` names no credential \
             profile, so it runs under the agent's default account; "
        ),
        "the refusal names the later pool and the agent's default account: {text}"
    );
    assert!(
        text.ends_with("(`claude auth login`)") && !text.contains("CLAUDE_CONFIG_DIR"),
        "and how to sign the default account in, with no profile: {text}"
    );
    assert!(
        !text.contains("`max`") && !text.contains(EXISTING_DIRECTORY),
        "the signed-in profile is not the one named: {text}"
    );
    assert_eq!(
        cli.discoveries(),
        vec![
            (
                "p.agent-claude-code.o2".to_owned(),
                Some(PathBuf::from(EXISTING_DIRECTORY))
            ),
            ("p.agent-claude-code.o18".to_owned(), None),
        ],
        "the later pool's discovery reaches the CLI with no profile, though `profiled` stamps \
         the agent's first pool's profile on a probe that carries none"
    );
    assert!(preflight.ledgers_balance(), "{:?}", preflight.running());
}

#[test]
fn discovers_each_account_once_however_many_pools_use_it() {
    for (label, pools, discovered) in [
        (
            "two unprofiled pools",
            [pool("max", AGENT, None), pool("spare", AGENT, None)],
            None,
        ),
        (
            "two pools naming one profile",
            [
                pool("max", AGENT, Some(EXISTING_DIRECTORY)),
                pool("spare", AGENT, Some(EXISTING_DIRECTORY)),
            ],
            Some(PathBuf::from(EXISTING_DIRECTORY)),
        ),
    ] {
        let cli = Arc::new(ClaudeCli::answering(answers_signed_in));
        let runner = profiled_over(&cli, &pools);
        let preflight = claude_code_preflight(&*runner, &pools);

        preflight
            .certify(&host_policy())
            .unwrap_or_else(|error| panic!("{label}: the one account is signed in: {error}"));
        assert_eq!(
            cli.discoveries(),
            vec![("p.agent-claude-code.o2".to_owned(), discovered)],
            "{label}: one account, so one discovery"
        );
        assert!(preflight.ledgers_balance(), "{label}");

        let signed_out_cli = Arc::new(ClaudeCli::answering(answers_signed_out));
        let signed_out_runner = profiled_over(&signed_out_cli, &pools);
        let error = claude_code_preflight(&*signed_out_runner, &pools)
            .certify(&host_policy())
            .expect_err("the one account is signed out");
        let text = a_sign_in_refusal(&error);
        assert!(
            text.contains("under pool `max`'s account") && !text.contains("`spare`"),
            "{label}: the first pool that uses the account names it: {text}"
        );
        assert_eq!(
            signed_out_cli.discoveries().len(),
            1,
            "{label}: one discovery, signed out or not"
        );
    }
}
