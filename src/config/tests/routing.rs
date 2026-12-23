#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn missing_files_fall_back_to_derived_defaults() {
    let mut warnings = Vec::new();
    let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("load defaults");
    assert!(warnings.is_empty());
    assert_eq!(
        cfg.chain_for(TaskKind::Fix).chain,
        vec![Tier::Small, Tier::Mid, Tier::Frontier]
    );
    assert_eq!(cfg.chain_for(TaskKind::Design).chain, vec![Tier::Frontier]);
    assert_eq!(cfg.strategy.mode, "conserve");
    assert!(!cfg.strategy.from_config);
    assert!(cfg.overrides.is_empty());
    assert!(cfg.pins.is_empty());
    assert!(cfg.pools.is_empty());
    assert_eq!(cfg.review_pass_timeout, DEFAULT_REVIEW_PASS_TIMEOUT);
}

#[test]
fn explicit_config_path_must_exist() {
    let mut warnings = Vec::new();
    let absent = env::temp_dir()
        .join("upstroke-definitely-missing")
        .join("upstroke.toml");
    let err = load(Some(&absent), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("missing --config errors");
    assert!(matches!(err, UpstrokeError::Config { .. }));
}

#[test]
fn a_misspelled_top_level_section_is_refused_not_dropped() {
    for (body, typo) in [
        ("[budgts]\nrun_usd = 15.0\n", "budgts"),
        ("[interation]\nmode = \"never\"\n", "interation"),
        ("[runer]\nkind = \"container\"\n", "runer"),
    ] {
        let captured = CapturedConfig {
            repo: FileSnapshot {
                path: PathBuf::from("upstroke.toml"),
                required: true,
                content: Ok(Some(body.as_bytes().to_vec())),
            },
            machine: None,
            pools: None,
        };
        let mut warnings = Vec::new();
        let err = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect_err("an unknown top-level section is a typo, not silence");
        assert!(matches!(err, UpstrokeError::Config { .. }), "{typo}: {err}");
        let message = err.to_string();
        assert!(
            message.contains(typo),
            "the refusal names the misspelled section: {message}"
        );
        assert!(
            message.contains("`runner`") && message.contains("`budgets`"),
            "the refusal lists the accepted sections: {message}"
        );
        assert!(
            warnings.is_empty(),
            "{typo}: this is a refusal, not a degraded warning"
        );
    }
}

#[test]
fn a_misspelled_routing_strategy_key_is_refused_not_dropped() {
    let body = "[routing.strategy]\nmode = \"value-max\"\nspend_down_afer = 0.7\n";
    let captured = CapturedConfig {
        repo: FileSnapshot {
            path: PathBuf::from("upstroke.toml"),
            required: true,
            content: Ok(Some(body.as_bytes().to_vec())),
        },
        machine: None,
        pools: None,
    };
    let mut warnings = Vec::new();
    let err = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
        .expect_err("an unknown [routing.strategy] key is a typo, not silence");
    assert!(matches!(err, UpstrokeError::Config { .. }), "{err}");
    let message = err.to_string();
    assert!(
        message.contains("`spend_down_afer`"),
        "the refusal names the misspelled key: {message}"
    );
    assert!(
        message.contains("`mode`") && message.contains("`spend_down_after`"),
        "the refusal lists the accepted keys: {message}"
    );
    assert!(
        warnings.is_empty(),
        "this is a refusal, not a degraded warning: {warnings:?}"
    );
}

#[test]
fn parses_chains_overrides_pins_and_strategy() {
    let path = scratch(
        "full.toml",
        r#"
[routing.strategy]
mode = "value-max"
spend_down_after = 0.7

[routing]
fix = { chain = ["small", "mid", "frontier"], attempts_per = 3 }
implement = { tier = "frontier" }
review = { tier = "frontier", timeout_secs = 7200 }

[[routing.overrides]]
paths = ["src/auth/**", "migrations/**"]
start_at = "frontier"
second_opinion = "different-vendor"

[[pins]]
tier = "frontier"
agent = "claude-code"
model = "claude-opus-4-8"
"#,
    );
    let mut warnings = Vec::new();
    let cfg =
        load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load full config");
    assert_eq!(cfg.chain_for(TaskKind::Fix).attempts_per, 3);
    assert_eq!(
        cfg.chain_for(TaskKind::Implement).chain,
        vec![Tier::Frontier]
    );
    assert!(
        cfg.chain_for(TaskKind::Docs).chain.len() == 2
            && !cfg.chain_for(TaskKind::Docs).from_config
    );
    assert_eq!(cfg.overrides.len(), 1);
    assert!(cfg.overrides[0].globs.is_match("src/auth/login.rs"));
    assert!(!cfg.overrides[0].globs.is_match("src/api/list.rs"));
    assert_eq!(cfg.overrides[0].start_at, Some(Tier::Frontier));
    assert_eq!(
        cfg.overrides[0].second_opinion,
        Some(SecondOpinion::DifferentVendor)
    );
    assert_eq!(cfg.pins.len(), 1);
    assert_eq!(cfg.strategy.mode, "value-max");
    assert_eq!(cfg.strategy.spend_down_after, Some(0.7));

    assert_eq!(cfg.review_tier, Some(Tier::Frontier));
    assert_eq!(cfg.review_pass_timeout, Duration::from_secs(7200));
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn an_override_may_ask_for_a_second_opinion_without_raising_the_floor() {
    let path = scratch(
        "soonly.toml",
        "[[routing.overrides]]\npaths = [\"docs/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.overrides[0].start_at, None);
    assert_eq!(
        cfg.overrides[0].second_opinion,
        Some(SecondOpinion::DifferentVendor)
    );

    assert_eq!(
        cfg.chain_for(TaskKind::Fix).chain,
        vec![Tier::Small, Tier::Mid, Tier::Frontier]
    );
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn a_misspelled_second_opinion_is_a_hard_error() {
    let path = scratch(
        "badso.toml",
        "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nstart_at = \"frontier\"\n\
         second_opinion = \"different-model\"\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("unknown second_opinion must error");
    let msg = err.to_string();
    assert!(msg.contains("different-model"), "names the typo: {msg}");
    assert!(
        msg.contains("different-vendor"),
        "lists what is accepted: {msg}"
    );
}

#[test]
fn misspelled_second_opinion_key_is_a_hard_error_even_with_start_at() {
    let path = scratch(
        "bad-so-key.toml",
        "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nstart_at = \"frontier\"\n\
         second_opinon = \"different-vendor\"\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unknown override key must not silently remove a reviewer");
    let msg = err.to_string();
    assert!(
        msg.contains("second_opinon"),
        "names the misspelled key: {msg}"
    );
    assert!(
        msg.contains("second_opinion"),
        "lists the accepted spelling: {msg}"
    );
}

#[test]
fn an_override_that_does_nothing_is_a_hard_error() {
    let path = scratch(
        "emptyov.toml",
        "[[routing.overrides]]\npaths = [\"src/**\"]\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an inert override must error");
    assert!(err.to_string().contains("no effect"), "got: {err}");
}

#[test]
fn zero_attempts_per_is_rejected() {
    let path = scratch(
        "zeroattempts.toml",
        "[routing]\nfix = { chain = [\"small\"], attempts_per = 0 }\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("zero attempts must error");
    assert!(err.to_string().contains("at least 1"), "got: {err}");
}

#[test]
fn review_timeout_must_be_positive_and_is_review_only() {
    let zero = scratch(
        "zeroreviewtimeout.toml",
        "[routing]\nreview = { tier = \"frontier\", timeout_secs = 0 }\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&zero), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("zero review timeout must error");
    assert!(err.to_string().contains("timeout_secs must be at least 1"));

    let misplaced = scratch(
        "workerreviewtimeout.toml",
        "[routing]\nfix = { chain = [\"small\"], timeout_secs = 5400 }\n",
    );
    let err = load(
        Some(&misplaced),
        &hermetic(),
        Some(&missing()),
        &mut warnings,
    )
    .expect_err("review timeout on a task kind must error");
    assert!(
        err.to_string()
            .contains("applies only to the `review` role")
    );

    let misspelled = scratch(
        "misspelledreviewtimeout.toml",
        "[routing]\nreview = { tier = \"frontier\", timeout_sec = 60 }\n",
    );
    let err = load(
        Some(&misspelled),
        &hermetic(),
        Some(&missing()),
        &mut warnings,
    )
    .expect_err("an unknown review-routing key must not fall back to 5400 seconds");
    let message = err.to_string();
    assert!(message.contains("timeout_sec"), "names the typo: {message}");
    assert!(
        message.contains("timeout_secs"),
        "names the accepted key: {message}"
    );
}

#[test]
fn routing_role_fields_are_rejected_in_the_wrong_entry() {
    let review = scratch(
        "reviewattempts.toml",
        "[routing]\nreview = { tier = \"frontier\", attempts_per = 2 }\n",
    );
    let mut warnings = Vec::new();
    let error = load(Some(&review), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("review must not silently ignore task retry policy");
    assert!(
        error
            .to_string()
            .contains("applies only to task-kind roles"),
        "{error}"
    );

    let task = scratch(
        "taskenabled.toml",
        "[routing]\nfix = { chain = [\"small\"], enabled = false }\n",
    );
    let error = load(Some(&task), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("task routing must not silently ignore review-only enablement");
    assert!(
        error
            .to_string()
            .contains("applies only to the `review` role"),
        "{error}"
    );
}

#[test]
fn review_cross_family_defaults_on_parses_off_and_is_review_only() {
    let mut warnings = Vec::new();
    let off = scratch(
        "crossfamilyoff.toml",
        "[routing]\nreview = { cross_family = false }\n",
    );
    let cfg = load(Some(&off), &hermetic(), Some(&missing()), &mut warnings)
        .expect("cross_family = false is accepted on review");
    assert!(!cfg.review_cross_family);
    assert!(cfg.review_enabled, "it narrows review, not disables it");

    for (name, body) in [
        (
            "crossfamilyunset.toml",
            "[routing]\nreview = { tier = \"frontier\" }\n",
        ),
        ("crossfamilynorouting.toml", "# nothing configured\n"),
    ] {
        let path = scratch(name, body);
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("loads");
        assert!(
            cfg.review_cross_family,
            "{name}: unset keeps today's rebind"
        );
    }

    let task = scratch(
        "taskcrossfamily.toml",
        "[routing]\nfix = { chain = [\"frontier\"], cross_family = false }\n",
    );
    let error = load(Some(&task), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("task routing must not silently ignore a review-only switch");
    let message = error.to_string();
    assert!(
        message.contains("cross_family applies only to the `review` role"),
        "{message}"
    );
    assert!(message.contains("`fix`"), "names the entry: {message}");

    let misspelled = scratch(
        "misspelledcrossfamily.toml",
        "[routing]\nreview = { cross_familly = false }\n",
    );
    let error = load(
        Some(&misspelled),
        &hermetic(),
        Some(&missing()),
        &mut warnings,
    )
    .expect_err("an unknown review-routing key must not fall back to the rebind");
    let message = error.to_string();
    assert!(
        message.contains("cross_family = false"),
        "the hint names the accepted switch: {message}"
    );
}

#[test]
fn pin_with_unknown_model_is_a_hard_error() {
    let path = scratch(
        "badpin.toml",
        "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-nonexistent\"\n",
    );
    let mut warnings = Vec::new();
    let err =
        load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect_err("unknown model");
    let msg = err.to_string();
    assert!(msg.contains("claude-nonexistent"));
    assert!(
        msg.contains("claude-opus-4-8"),
        "should list known models: {msg}"
    );
}

#[test]
fn the_requested_frontier_pins_load_exactly_with_their_catalogued_family() {
    for (agent, model, family) in [
        ("claude-code", "claude-opus-5-5", catalog::Family::Anthropic),
        ("codex", "gpt-6-astra", catalog::Family::OpenAI),
    ] {
        let path = scratch(
            &format!("requestedpin-{agent}.toml"),
            &format!(
                "[[pins]]\ntier = \"frontier\"\nagent = \"{agent}\"\nmodel = \"{model}\"\n\
                 effort = \"max\"\n"
            ),
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .unwrap_or_else(|error| panic!("{agent}/{model} must load: {error}"));
        assert_eq!(cfg.pins.len(), 1, "{agent}/{model}");
        let pin = &cfg.pins[0];
        assert_eq!(
            (pin.tier, pin.agent.as_str(), pin.model.as_str(), pin.effort),
            (Tier::Frontier, agent, model, Some(Effort::Max)),
            "the pin keeps the exact pair it was given"
        );
        assert_eq!(
            catalog::lookup(&pin.agent, &pin.model).map(|entry| (entry.tier, entry.family)),
            Some((Tier::Frontier, family))
        );
        assert_eq!(cfg.implementation_effort(Tier::Frontier), Effort::Max);
        assert_eq!(cfg.review_effort(), Effort::Max);
        assert!(warnings.is_empty(), "{agent}/{model}: {warnings:?}");
    }
}

#[test]
fn a_fable_5_2_frontier_pin_loads_and_binds_the_frontier_tier_alone() {
    assert_a_claude_code_frontier_pin_binds_the_frontier_tier_alone("claude-fable-5-2");
}

#[test]
fn an_opus_5_6_frontier_pin_loads_and_binds_the_frontier_tier_alone() {
    assert_a_claude_code_frontier_pin_binds_the_frontier_tier_alone("claude-opus-5-6");
}

fn assert_a_claude_code_frontier_pin_binds_the_frontier_tier_alone(model: &str) {
    let path = scratch(
        &format!("frontierpin-{model}.toml"),
        &format!("[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"{model}\"\n"),
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .unwrap_or_else(|error| panic!("claude-code/{model} must load: {error}"));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(cfg.pins.len(), 1);
    let pin = &cfg.pins[0];
    assert_eq!(
        (pin.tier, pin.agent.as_str(), pin.model.as_str(), pin.effort),
        (Tier::Frontier, "claude-code", model, None),
        "the pin keeps the exact pair it was given"
    );
    assert_eq!(
        catalog::lookup(&pin.agent, &pin.model).map(|entry| (entry.tier, entry.family)),
        Some((Tier::Frontier, catalog::Family::Anthropic))
    );

    let task = crate::ir::Task {
        id: crate::ir::TaskId::from("t"),
        kind: TaskKind::Fix,
        title: String::new(),
        body: String::new(),
        depends_on: Vec::new(),
        acceptance: Vec::new(),
        path_hints: Vec::new(),
        suggested_tier: None,
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: Vec::new(),
    };
    let bound: Vec<(Tier, String, String, bool)> = crate::route::resolve(&task, &cfg)
        .rungs
        .into_iter()
        .map(|rung| {
            (
                rung.tier,
                rung.binding.agent,
                rung.binding.model,
                rung.binding.pinned,
            )
        })
        .collect();
    let unpinned = |tier| {
        let example = catalog::example_binding(tier);
        (
            tier,
            example.agent.to_owned(),
            example.model.to_owned(),
            false,
        )
    };
    assert_eq!(
        bound,
        [
            unpinned(Tier::Small),
            unpinned(Tier::Mid),
            (
                Tier::Frontier,
                "claude-code".to_owned(),
                model.to_owned(),
                true
            ),
        ],
        "the frontier rung binds to the pin and the tiers below keep their defaults"
    );
}

#[test]
fn astra_6_3_implementation_and_sol_review_bind_independently_at_xhigh() {
    let path = scratch(
        "astra63solreview.toml",
        r#"
[routing]
test = { chain = ["frontier"], attempts_per = 2 }
review = { tier = "mid", cross_family = false }
[routing.effort]
implementation = "xhigh"
review = "xhigh"
[[pins]]
tier = "frontier"
agent = "codex"
model = "gpt-6.3-astra"
[[pins]]
tier = "mid"
agent = "codex"
model = "gpt-6.2-sol"
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    let raw = "## Add the regression\n<!-- upstroke: id=t1 kind=test depends= -->\n";
    let plan = crate::plan::detect(raw)
        .and_then(|adapter| adapter.parse(raw))
        .expect("one-task plan");
    let [task] = plan.tasks.as_slice() else {
        panic!("exactly one task: {:?}", plan.tasks);
    };
    assert_eq!(task.kind, TaskKind::Test);

    let chain = crate::route::resolve(task, &cfg);
    let [rung] = chain.rungs.as_slice() else {
        panic!("exactly one rung: {:?}", chain.rungs);
    };
    assert_eq!((rung.tier, rung.binding.pinned), (Tier::Frontier, true));
    assert_eq!(
        (rung.binding.agent.as_str(), rung.binding.model.as_str()),
        ("codex", "gpt-6.3-astra")
    );
    assert_eq!(cfg.implementation_effort(rung.tier), Effort::XHigh);

    let chains = std::slice::from_ref(&chain);
    let review =
        crate::review::plan_for(&plan, chains, &cfg, |_| true, &mut warnings).expect("review plan");
    let sol = crate::review::PassBinding::new("codex", "gpt-6.2-sol");
    assert_eq!((review.primary, review.alternative), (Some(sol), None));
    assert_eq!(cfg.review_effort(), Effort::XHigh);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn every_catalogued_model_still_loads_as_an_explicit_pin() {
    for (index, entry) in catalog::CATALOG.iter().enumerate() {
        let path = scratch(
            &format!("catalogpin-{index}.toml"),
            &format!(
                "[[pins]]\ntier = \"{}\"\nagent = \"{}\"\nmodel = \"{}\"\n",
                entry.tier, entry.agent, entry.model
            ),
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .unwrap_or_else(|error| panic!("{}/{} must load: {error}", entry.agent, entry.model));
        assert_eq!(cfg.pins.len(), 1);
        let pin = &cfg.pins[0];
        assert_eq!(
            (pin.tier, pin.agent.as_str(), pin.model.as_str()),
            (entry.tier, entry.agent, entry.model)
        );
        assert!(warnings.is_empty(), "{}: {warnings:?}", entry.model);
    }
}

#[test]
fn a_near_miss_of_the_requested_pair_is_still_an_unknown_pin() {
    for (agent, model, spelling) in [
        ("claude-code", "claude-opus-5.5", "claude-opus-5-5"),
        ("claude-code", "gpt-6-astra", "claude-opus-5-5"),
        ("codex", "gpt-6", "gpt-6-astra"),
        ("codex", "claude-opus-5-5", "gpt-6-astra"),
        ("codex", "gpt-6-3-astra", "gpt-6.3-astra"),
    ] {
        let path = scratch(
            &format!("nearmiss-{agent}-{model}.toml"),
            &format!("[[pins]]\ntier = \"frontier\"\nagent = \"{agent}\"\nmodel = \"{model}\"\n"),
        );
        let mut warnings = Vec::new();
        let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("a near miss must not load");
        match error {
            UpstrokeError::UnknownPinnedModel {
                agent: refused_agent,
                model: refused_model,
                known,
            } => {
                assert_eq!(
                    (refused_agent.as_str(), refused_model.as_str()),
                    (agent, model)
                );
                assert!(
                    known.split(", ").any(|offered| offered == spelling),
                    "the refusal offers the exact `{spelling}`: {known}"
                );
            }
            other => panic!("{agent}/{model} refused for the wrong reason: {other}"),
        }
    }
}

#[test]
fn misspelled_pin_effort_key_is_a_hard_error() {
    let path = scratch(
        "misspelledpineffort.toml",
        "[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \
         \"claude-opus-5\"\neffrot = \"max\"\n",
    );
    let mut warnings = Vec::new();
    let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("a misspelled pin effort must not fall back to the tier default");
    let message = error.to_string();
    assert!(message.contains("effrot"), "names the typo: {message}");
    assert!(
        message.contains("effort"),
        "names the accepted key: {message}"
    );
}

#[test]
fn effort_defaults_by_tier_and_a_pin_overrides_it() {
    let path = scratch(
        "effortpin.toml",
        "[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5\"\n\
         effort = \"max\"\n",
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.effort_for(Tier::Small), Effort::Low);
    assert_eq!(cfg.effort_for(Tier::Mid), Effort::Medium);

    assert_eq!(cfg.effort_for(Tier::Frontier), Effort::Max);
    assert_eq!(cfg.implementation_effort(Tier::Frontier), Effort::Max);

    assert_eq!(cfg.review_effort(), Effort::Max);
}

#[test]
fn role_effort_policy_overrides_pin_and_tier_defaults_independently() {
    let path = scratch(
        "roleeffort.toml",
        r#"
[routing]
review = { tier = "small" }

[routing.effort]
implementation = "xhigh"
review = "max"

[[pins]]
tier = "small"
agent = "claude-code"
model = "claude-haiku-4-5"
effort = "low"
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");

    assert_eq!(
        cfg.effort_for(Tier::Small),
        Effort::Low,
        "pin default remains intact"
    );
    for tier in [Tier::Small, Tier::Mid, Tier::Frontier] {
        assert_eq!(
            cfg.implementation_effort(tier),
            Effort::XHigh,
            "the implementation role policy is global across tiers"
        );
    }
    assert_eq!(
        cfg.review_effort(),
        Effort::Max,
        "review policy outranks its small tier and low pin"
    );
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn the_repository_self_host_policy_is_frontier_only_with_fixed_role_effort() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("upstroke.toml");
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &root, Some(&missing()), &mut warnings)
        .expect("the checked-in self-host config loads");

    for kind in TaskKind::ALL {
        let chain = cfg.chain_for(kind);
        assert_eq!(
            chain.chain,
            [Tier::Frontier],
            "{kind} must not fall back to a cheaper implementation model"
        );
        assert!(
            chain.from_config,
            "{kind} must be explicit repository policy"
        );
    }
    assert_eq!(cfg.review_tier, Some(Tier::Frontier));
    assert!(cfg.review_enabled);
    assert_eq!(
        cfg.review_pass_timeout,
        Duration::from_secs(5400),
        "self-hosted max reviews get a full independent 90-minute pass"
    );
    let effort = cfg.resolved_effort_policy();
    assert_eq!(
        [effort.small, effort.mid, effort.frontier],
        [Effort::XHigh; 3]
    );
    assert_eq!(effort.review, Effort::Max);

    let pin = cfg
        .pins
        .iter()
        .find(|pin| pin.tier == Tier::Frontier)
        .expect("frontier identity is pinned for reproducible self-hosting");
    assert_eq!(
        (pin.agent.as_str(), pin.model.as_str()),
        ("codex", "gpt-6.2-astra")
    );
    assert_eq!(
        catalog::lookup(&pin.agent, &pin.model).map(|entry| entry.tier),
        Some(Tier::Frontier)
    );
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn role_effort_typos_are_config_errors_before_an_attempt_starts() {
    let path = scratch(
        "badroleeffort.toml",
        "[routing.effort]\nimplementation = \"ultra\"\nreview = \"max\"\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unsupported role effort must error");
    let msg = err.to_string();
    assert!(msg.contains("implementation"), "names the role: {msg}");
    assert!(msg.contains("ultra"), "names what was written: {msg}");
    assert!(msg.contains(Effort::KNOWN), "lists valid values: {msg}");

    let path = scratch(
        "badrolekey.toml",
        "[routing.effort]\nimplementer = \"xhigh\"\n",
    );
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unknown role key must error");
    let msg = err.to_string();
    assert!(msg.contains("implementer"), "names the typo: {msg}");
    assert!(
        msg.contains("implementation"),
        "names the accepted role: {msg}"
    );
}

#[test]
fn a_misspelled_effort_is_a_config_error_not_a_burned_attempt() {
    let path = scratch(
        "badeffort.toml",
        "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n\
         effort = \"maximum\"\n",
    );
    let mut warnings = Vec::new();
    let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
        .expect_err("an unknown effort must error");
    let msg = err.to_string();
    assert!(msg.contains("maximum"), "names what was written: {msg}");
    assert!(msg.contains(Effort::KNOWN), "lists valid: {msg}");
}

#[test]
fn duplicate_pin_tier_warns_and_first_wins() {
    let path = scratch(
        "duppin.toml",
        r#"
[[pins]]
tier = "frontier"
agent = "claude-code"
model = "claude-opus-5"

[[pins]]
tier = "frontier"
agent = "copilot"
model = "gpt-5.3-codex"
"#,
    );
    let mut warnings = Vec::new();
    let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
    assert_eq!(cfg.pins.len(), 1);
    assert_eq!(cfg.pins[0].model, "claude-opus-5");
    assert!(warnings.iter().any(|w| w.contains("duplicate pin")));
}
