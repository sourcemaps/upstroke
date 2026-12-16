#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn pools_file_names_are_collected() {
    let path = scratch(
        "pools.toml",
        r#"
[pools.claude-max]
kind = "subscription-window"
agent = "claude-code"

[pools.copilot]
kind = "credits"
agent = "copilot"
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load pools");
    assert_eq!(
        cfg.pools
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["claude-max", "copilot"]
    );
}

#[test]
fn every_pool_key_parses_into_the_shape_the_estimator_reads() {
    let path = scratch(
        "fullpools.toml",
        r#"
[pools.claude-max]
kind = "subscription-window"
agent = "claude-code"
window = "5h"
weekly = true
sources = ["signals", "self", "local-logs"]
safety_margin = 0.25
reserve = 0.10
profile = "personal"

[pools.claude-max-work]
kind = "subscription-window"
agent = "claude-code"
profile = "work"

[pools.copilot]
kind = "credits"
agent = "copilot"
sources = ["signals", "self"]
monthly_allowance = 300
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load pools");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");

    let max = &cfg.pools[0];
    assert_eq!(max.kind, PoolKind::SubscriptionWindow);
    assert_eq!(max.window, Some(Duration::from_secs(5 * 3600)));
    assert!(max.weekly);
    assert_eq!(
        max.sources,
        [Source::Signals, Source::SelfMetered, Source::LocalLogs]
    );
    assert_eq!(max.safety_margin, 0.25);
    assert_eq!(max.reserve, 0.10);
    assert_eq!(max.monthly_allowance, Allowance::Auto);
    assert!(max.usable);

    assert_eq!(max.profile.as_deref(), Some("personal"));
    assert_eq!(cfg.pools[1].profile.as_deref(), Some("work"));
    assert_eq!(
        capacity::pool_for("claude-code", &cfg.pools).map(|p| p.name.as_str()),
        Some("claude-max"),
        "first match in file order wins"
    );

    assert_eq!(cfg.pools[2].kind, PoolKind::Credits);
    assert_eq!(cfg.pools[2].monthly_allowance, Allowance::Units(300.0));
}

#[test]
fn pool_mistakes_error_where_they_would_change_the_estimate_and_warn_where_they_degrade_it() {
    let mut warnings = Vec::new();
    let load_pools = |name: &str, body: &str, warnings: &mut Vec<String>| {
        let path = scratch(name, body);
        load(None, &hermetic(), Some(&path), warnings)
    };

    let err = load_pools(
        "badkind.toml",
        "[pools.p]\nkind = \"subscription\"\nagent = \"claude-code\"\n",
        &mut warnings,
    )
    .expect_err("unknown kind must error");
    assert!(
        err.to_string().contains("subscription-window"),
        "lists what is accepted: {err}"
    );

    let err = load_pools(
        "badsource.toml",
        "[pools.p]\nkind = \"credits\"\nagent = \"copilot\"\nsources = [\"signal\"]\n",
        &mut warnings,
    )
    .expect_err("unknown source must error");
    assert!(err.to_string().contains("signals"), "got: {err}");

    for bad in ["safety_margin = 1.5", "reserve = -0.2"] {
        let err = load_pools(
            "badfraction.toml",
            &format!("[pools.p]\nkind = \"credits\"\nagent = \"copilot\"\n{bad}\n"),
            &mut warnings,
        )
        .expect_err("an out-of-range fraction must error");
        assert!(err.to_string().contains("fraction"), "got: {err}");
    }

    let err = load_pools(
        "badwindow.toml",
        "[pools.p]\nkind = \"subscription-window\"\nagent = \"claude-code\"\nwindow = \
         \"five hours\"\n",
        &mut warnings,
    )
    .expect_err("an unparseable window must error");
    assert!(err.to_string().contains("duration"), "got: {err}");

    warnings.clear();
    let cfg = load_pools(
        "aider.toml",
        "[pools.local]\nkind = \"unmetered\"\nagent = \"aider\"\nendpoint = \
         \"http://homeserver:11434/v1\"\nbogus = 1\n",
        &mut warnings,
    )
    .expect("a pool for an agent this build cannot drive is still a pool");
    assert_eq!(cfg.pools.len(), 1);
    assert!(!cfg.pools[0].usable);
    assert_eq!(
        cfg.pools[0].endpoint.as_deref(),
        Some("http://homeserver:11434/v1")
    );
    assert!(
        warnings.iter().any(|w| w.contains("no adapter")),
        "warnings: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("bogus")),
        "an unknown key warns by name: {warnings:?}"
    );
}

#[test]
fn wrong_section_shapes_get_actionable_errors() {
    let path = scratch("gatestable.toml", "[gates]\ncheck = \"cargo check\"\n");
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("table shape must error");
    let msg = err.to_string();
    assert!(msg.contains("[[gates]]"), "names the expected shape: {msg}");

    let path = scratch(
        "gatestype.toml",
        "[[gates]]\nname = \"t\"\ncmd = \"cargo test\"\ntimeout_secs = \"600\"\n",
    );
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("string timeout must error");
    assert!(err.to_string().contains("timeout_secs"), "got: {err}");

    let path = scratch("enginetype.toml", "[engine]\nshell = 5\n");
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("numeric shell must error");
    assert!(err.to_string().contains("[engine]"), "got: {err}");
}

#[test]
fn zero_gate_timeout_is_rejected_at_load() {
    let path = scratch(
        "zerotimeout.toml",
        "[[gates]]\nname = \"test\"\ncmd = \"cargo test\"\ntimeout_secs = 0\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("zero timeout must error");
    assert!(err.to_string().contains("at least 1"), "got: {err}");
}

#[test]
fn gates_parse_with_default_timeout() {
    let path = scratch(
        "gates.toml",
        r#"
[engine]
shell = "powershell"

[[gates]]
name = "check"
cmd = "cargo check --all-targets"

[[gates]]
name = "test"
cmd = "cargo test"
timeout_secs = 1200
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load gates");
    let gates = cfg.gates.expect("gates configured");
    assert_eq!(gates.len(), 2);
    assert_eq!(gates[0].timeout, DEFAULT_GATE_TIMEOUT);
    assert_eq!(gates[1].timeout, Duration::from_secs(1200));
    assert_eq!(cfg.shell, ShellKind::PowerShell);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn absent_gates_mean_derive_and_empty_means_none() {
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
    assert!(cfg.gates.is_none(), "absent section derives at run time");
    assert_eq!(cfg.shell, ShellKind::native());

    let path = scratch("nogates.toml", "gates = []\n");
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("empty gates");
    assert_eq!(cfg.gates.expect("explicit").len(), 0);
}

#[test]
fn interaction_and_failure_policy_default_without_config() {
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
    assert_eq!(cfg.interaction_mode, InteractionMode::OnBlock);
    assert_eq!(cfg.notify, ["cli"]);
    assert_eq!(cfg.on_task_failure, OnTaskFailure::Halt, "§17's default");
    assert_eq!(cfg.wait_on_block, DEFAULT_WAIT_ON_BLOCK);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn wait_on_block_is_configurable_and_zero_means_do_not_wait() {
    let path = scratch("wait.toml", "[interaction]\nwait_on_block_secs = 90\n");
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.wait_on_block, Duration::from_secs(90));

    let path = scratch("nowait.toml", "[interaction]\nwait_on_block_secs = 0\n");
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.wait_on_block, Duration::ZERO);
}

#[test]
fn interaction_and_failure_policy_parse_from_config() {
    let path = scratch(
        "interaction.toml",
        r#"
[engine]
on_task_failure = "continue"

[interaction]
mode = "never"
notify = ["cli", "desktop"]
wait_on_block_secs = 120
ask_before = { frontier_escalation_over_usd = 5.0 }
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.interaction_mode, InteractionMode::Never);
    assert_eq!(cfg.notify, ["cli", "desktop"]);
    assert_eq!(cfg.wait_on_block, Duration::from_secs(120));
    assert_eq!(cfg.on_task_failure, OnTaskFailure::Continue);

    assert_eq!(cfg.ask_before.frontier_escalation_over_usd, Some(5.0));
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn a_misspelled_ask_before_key_is_a_hard_error() {
    let path = scratch(
        "badask.toml",
        "[interaction]\nask_before = { frontier_escalation_over_usdd = 5.0 }\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unknown ask_before key must error");
    let msg = err.to_string();
    assert!(msg.contains("ask_before"), "names the section: {msg}");
    assert!(
        msg.contains("frontier_escalation_over_usd"),
        "lists what is accepted: {msg}"
    );
}

#[test]
fn budgets_parse_and_a_meaningless_ceiling_is_refused() {
    let path = scratch(
        "budgets.toml",
        "[budgets]\nrun_usd = 15.0\ntask_usd = 4.0\n",
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.budgets.run_usd, Some(15.0));
    assert_eq!(cfg.budgets.task_usd, Some(4.0));
    assert!(cfg.budgets.any());

    for bad in ["run_usd = 0.0", "task_usd = -1.0"] {
        let path = scratch("badbudget.toml", &format!("[budgets]\n{bad}\n"));
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("a non-positive ceiling must error");
        assert!(err.to_string().contains("ceiling"), "got: {err}");
    }

    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
    assert!(!cfg.budgets.any());
}

#[test]
fn misspelled_mode_or_failure_policy_is_a_hard_error() {
    let path = scratch("badmode.toml", "[interaction]\nmode = \"always\"\n");
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("unknown mode must error");
    assert!(err.to_string().contains("on_block"), "got: {err}");

    let path = scratch("badfailure.toml", "[engine]\non_task_failure = \"stop\"\n");
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("unknown policy must error");
    assert!(err.to_string().contains("continue"), "got: {err}");
}

#[test]
fn blank_gate_fields_and_unknown_shell_are_handled() {
    let path = scratch(
        "badgate.toml",
        "[[gates]]\nname = \"\"\ncmd = \"cargo test\"\n",
    );
    let mut warnings = Vec::new();
    let err =
        load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect_err("blank name");
    assert!(err.to_string().contains("non-empty"));

    let path = scratch("badshell.toml", "[engine]\nshell = \"fish\"\n");
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("tolerated");
    assert_eq!(cfg.shell, ShellKind::native());
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("unknown [engine] shell"))
    );
}

#[test]
fn pools_keep_the_order_they_were_written_in() {
    let path = scratch(
        "orderpools.toml",
        "[pools.work]
kind = \"subscription-window\"
agent = \"claude-code\"

         [pools.personal]
kind = \"subscription-window\"
agent = \"claude-code\"
",
    );
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load");
    assert_eq!(
        cfg.pools
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["work", "personal"],
        "file order, not alphabetical"
    );
    assert_eq!(
        capacity::pool_for("claude-code", &cfg.pools).map(|p| p.name.as_str()),
        Some("work"),
        "the first pool in the FILE is the preferred one"
    );
}

#[test]
fn an_unbuilt_budget_key_is_refused_rather_than_ignored() {
    let path = scratch(
        "poolbudget.toml",
        "[budgets]
run_usd = 10.0
pool_fraction = 0.5
",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unknown budget key must not pass");
    assert!(err.to_string().contains("pool_fraction"), "got: {err}");
}

#[test]
fn an_explicit_pools_path_that_does_not_exist_is_a_typo_not_an_empty_machine() {
    let absent = env::temp_dir()
        .join("upstroke-definitely-missing")
        .join("pools.toml");
    let mut warnings = Vec::new();
    let err = load(None, &hermetic(), Some(&absent), &mut warnings)
        .expect_err("an explicit pools path must exist");
    assert!(
        err.to_string().contains("pools file not found"),
        "got: {err}"
    );
}

#[test]
fn a_blank_pool_name_is_refused() {
    let path = scratch(
        "blankname.toml",
        "[pools.\"\"]
kind = \"credits\"
agent = \"copilot\"
",
    );
    let mut warnings = Vec::new();
    let err = load(None, &hermetic(), Some(&path), &mut warnings)
        .expect_err("a blank pool name must error");
    assert!(err.to_string().contains("non-empty name"), "got: {err}");
}

#[test]
fn a_pool_that_names_a_usage_provider_reads_it_and_its_sources_say_so() {
    let mut warnings = Vec::new();
    let pool = pool_from(
        &format!(
            "{API_POOL}sources = [\"signals\", \"self\"]\nusage_provider = \"anthropic-cost\"\n\
             usage_token_env = \"ANTHROPIC_ADMIN_KEY\"\n"
        ),
        &mut warnings,
    )
    .expect("the usage keys parse");
    assert_eq!(
        pool.usage,
        Some(capacity::UsageSource {
            provider: capacity::UsageProvider::AnthropicCost,
            token_env: Some("ANTHROPIC_ADMIN_KEY".to_owned()),
            account: None,
        })
    );
    assert_eq!(
        pool.sources,
        vec![
            Source::Signals,
            Source::SelfMetered,
            Source::ProviderEndpoint
        ],
        "naming a provider is what turns the source on; it is not listed twice"
    );
    assert!(warnings.is_empty(), "{warnings:?}");

    let listed = pool_from(
        &format!(
            "{API_POOL}sources = [\"provider-endpoint\", \"signals\"]\n\
             usage_provider = \"openai-cost\"\nusage_token_env = \"_K1\"\n"
        ),
        &mut warnings,
    )
    .expect("an operator may list the source as well");
    assert_eq!(
        listed.sources,
        vec![Source::ProviderEndpoint, Source::Signals]
    );
    assert_eq!(
        listed.usage.map(|usage| usage.provider),
        Some(capacity::UsageProvider::OpenaiCost)
    );
}

#[test]
fn a_pool_with_no_usage_provider_is_exactly_what_it_was() {
    let mut warnings = Vec::new();
    let pool = pool_from(API_POOL, &mut warnings).expect("a plain pool");
    assert_eq!(pool.usage, None);
    assert!(!pool.sources.contains(&Source::ProviderEndpoint));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_unknown_usage_provider_is_refused_naming_the_accepted_ones() {
    for written in ["claude-subscription", "OpenAI-Cost", " openai-cost", ""] {
        let mut warnings = Vec::new();
        let error = pool_from(
            &format!("{API_POOL}usage_provider = \"{written}\"\n"),
            &mut warnings,
        )
        .expect_err("an endpoint this build does not know is not silently never asked");
        let message = error.to_string();
        assert!(
            message.contains(&format!(
                "`usage_provider = \"{written}\"` is not recognized"
            )),
            "{message}"
        );
        for accepted in capacity::UsageProvider::ACCEPTED {
            assert!(message.contains(accepted), "{accepted}: {message}");
        }
    }
}

#[test]
fn a_credential_written_where_its_variables_name_belongs_is_refused_and_not_repeated() {
    for written in [
        "sk-ant-admin01-NOT-A-REAL-KEY",
        "Bearer abc",
        "1TOKEN",
        "",
        "A B",
        "TOKEN=abc",
    ] {
        let mut warnings = Vec::new();
        let error = pool_from(
            &format!(
                "{API_POOL}usage_provider = \"anthropic-cost\"\nusage_token_env = \"{written}\"\n"
            ),
            &mut warnings,
        )
        .expect_err("only a variable's name belongs in the pools file");
        let message = error.to_string();
        assert!(
            message.contains("NAME of an environment variable"),
            "{message}"
        );
        assert!(
            written.is_empty() || !message.contains(written),
            "the refusal must not repeat what may be the credential: {message}"
        );
    }
}

#[test]
fn a_usage_account_is_a_name_and_is_asked_for_only_where_the_provider_reads_one() {
    let github = |account: &str| {
        format!(
            "[pools.copilot]\nkind = \"credits\"\nagent = \"copilot\"\n\
             usage_provider = \"github-ai-credits\"\nusage_token_env = \"GH_PLAN_TOKEN\"\n{account}"
        )
    };
    let mut warnings = Vec::new();
    let pool = pool_from(&github("usage_account = \"octo-cat_1.x\"\n"), &mut warnings)
        .expect("a GitHub login is a name");
    assert_eq!(
        pool.usage.and_then(|usage| usage.account).as_deref(),
        Some("octo-cat_1.x")
    );
    assert!(warnings.is_empty(), "{warnings:?}");

    for bad in ["octo/cat", "octo cat", "../octo", "-octo", "octo?x=1", ""] {
        let mut warnings = Vec::new();
        let error = pool_from(
            &github(&format!("usage_account = \"{bad}\"\n")),
            &mut warnings,
        )
        .expect_err("an account goes into the request's address");
        assert!(
            error
                .to_string()
                .contains("`usage_account` must be an account name"),
            "{bad:?}: {error}"
        );
    }

    let mut warnings = Vec::new();
    pool_from(&github(""), &mut warnings).expect("a missing account only warns");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("no `usage_account`") && warning.contains("skip")),
        "{warnings:?}"
    );

    let mut warnings = Vec::new();
    pool_from(
        &format!(
            "{API_POOL}usage_provider = \"openai-cost\"\nusage_token_env = \"K\"\n\
             usage_account = \"acme\"\n"
        ),
        &mut warnings,
    )
    .expect("an account a provider does not read only warns");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("does not read (ignored)")),
        "{warnings:?}"
    );
}

#[test]
fn a_usage_key_with_no_provider_is_refused_and_a_provider_with_no_credential_warns() {
    let mut warnings = Vec::new();
    let error = pool_from(
        &format!("{API_POOL}usage_token_env = \"ANTHROPIC_ADMIN_KEY\"\n"),
        &mut warnings,
    )
    .expect_err("a credential for no provider is a misspelled provider key");
    let message = error.to_string();
    assert!(
        message.contains("`usage_token_env`") && message.contains("no `usage_provider`"),
        "{message}"
    );

    let mut warnings = Vec::new();
    let pool = pool_from(
        &format!("{API_POOL}usage_provider = \"anthropic-cost\"\n"),
        &mut warnings,
    )
    .expect("a provider with no credential is not a reason to refuse a run");
    assert!(pool.usage.is_some());
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("no `usage_token_env`")),
        "{warnings:?}"
    );
}
