#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn plan_with(second: Option<PassBinding>) -> ReviewPlan {
    ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(true),
        primary: Some(binding("claude-code", "claude-opus-5")),
        alternative: Some(binding("copilot", "gpt-5.3-codex")),
        second_opinion: vec![second],
        ..ReviewPlan::default()
    }
}

#[test]
fn a_task_reviewed_by_its_own_author_rebinds_to_another_family() {
    let plan = plan_with(None);
    let passes = plan.passes_for(0, &binding("claude-code", "claude-opus-5"));
    assert_eq!(passes.len(), 1);
    assert_eq!(passes[0].lens, Lens::Acceptance);
    assert_eq!(passes[0].binding, binding("copilot", "gpt-5.3-codex"));
}

#[test]
fn a_different_model_from_the_same_family_is_left_alone() {
    let plan = plan_with(None);
    let passes = plan.passes_for(0, &binding("claude-code", "claude-sonnet-5"));
    assert_eq!(passes[0].binding, binding("claude-code", "claude-opus-5"));
}

#[test]
fn without_an_alternative_the_primary_stands_even_when_it_wrote_the_code() {
    let mut plan = plan_with(None);
    plan.drop_alternative();
    let passes = plan.passes_for(0, &binding("claude-code", "claude-opus-5"));
    assert_eq!(passes[0].binding, binding("claude-code", "claude-opus-5"));
}

#[test]
fn a_second_opinion_adds_a_pass_and_suppresses_the_rebind() {
    let plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));
    let passes = plan.passes_for(0, &binding("claude-code", "claude-opus-5"));
    assert_eq!(passes.len(), 2, "both verdicts must pass (§11.3)");
    assert_eq!(passes[0].lens, Lens::Acceptance);
    assert_eq!(passes[0].binding, binding("claude-code", "claude-opus-5"));
    assert_eq!(passes[1].lens, Lens::SecondOpinion);
    assert_eq!(passes[1].binding, binding("copilot", "gpt-5.3-codex"));
    assert_ne!(
        passes[0].binding, passes[1].binding,
        "two passes on one model is one pass wearing a hat"
    );
}

#[test]
fn review_disabled_yields_no_passes_at_all() {
    let plan = ReviewPlan {
        second_opinion: vec![None],
        ..ReviewPlan::default()
    };
    assert!(
        plan.passes_for(0, &binding("claude-code", "claude-opus-5"))
            .is_empty()
    );
    assert!(plan.agents().is_empty());
}

#[test]
fn the_probe_set_separates_required_agents_from_the_optional_one() {
    let plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));
    assert_eq!(plan.agents(), ["claude-code", "copilot"]);
    assert_eq!(plan.required_agents(), ["claude-code", "copilot"]);

    let optional_only = ReviewPlan {
        enabled: Some(true),
        alternative_available: Some(true),
        primary: Some(binding("claude-code", "claude-opus-5")),
        alternative: Some(binding("copilot", "gpt-5.3-codex")),
        second_opinion: vec![None],
        ..ReviewPlan::default()
    };
    assert_eq!(optional_only.agents(), ["claude-code", "copilot"]);
    assert_eq!(
        optional_only.required_agents(),
        ["claude-code"],
        "copilot is only wanted, not needed, when nothing configured it"
    );
}

#[test]
fn passes_name_their_artifacts_apart_and_the_primary_keeps_its_old_names() {
    assert_eq!(Lens::Acceptance.file_suffix(), "");
    assert_eq!(Lens::SecondOpinion.file_suffix(), "-second-opinion");
    let pass = ReviewPass {
        lens: Lens::SecondOpinion,
        binding: binding("copilot", "gpt-5.3-codex"),
    };
    assert_eq!(
        pass.profile(Effort::High).name,
        "second-opinion-gpt-5.3-codex"
    );
    assert_eq!(
        pass.profile(Effort::High).permissions,
        PermissionMode::ReadOnly
    );
}

fn both_vendors(agent: &str) -> bool {
    matches!(agent, "claude-code" | "copilot")
}

#[test]
fn a_matching_override_earns_a_second_opinion_from_another_family() {
    let cfg = scratch_config(
        "so.toml",
        "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert_eq!(
        resolved.primary,
        Some(binding("claude-code", "claude-opus-5"))
    );
    assert_eq!(
        resolved.second_opinion[0],
        Some(binding("copilot", "gpt-5.3-codex"))
    );
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn a_task_the_override_does_not_match_gets_no_second_opinion() {
    let cfg = scratch_config(
        "somiss.toml",
        "[[routing.overrides]]\npaths = [\"migrations/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert_eq!(resolved.second_opinion[0], None);
}

#[test]
fn a_second_opinion_that_cannot_resolve_refuses_and_says_what_to_do() {
    let cfg = scratch_config(
        "sononone.toml",
        "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let error = plan_for(&plan, &chains, &cfg, claude_only, &mut warnings)
        .expect_err("no other family is reachable");
    let message = error.to_string();
    assert!(message.contains("t1"), "names the task: {message}");
    assert!(
        message.contains("src/auth/**"),
        "names the paths: {message}"
    );
    assert!(message.contains("Copilot CLI"), "says the fix: {message}");
}

#[test]
fn a_single_vendor_build_warns_that_a_task_will_review_itself() {
    let cfg = scratch_config(
        "selfrev.toml",
        "[routing]\nimplement = { tier = \"frontier\" }\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved =
        plan_for(&plan, &chains, &cfg, claude_only, &mut warnings).expect("still resolves");
    assert_eq!(resolved.alternative, None);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("t1") && w.contains("also the reviewer")),
        "warnings: {warnings:?}"
    );

    let mut quiet = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut quiet).expect("resolves");
    assert_eq!(
        resolved.alternative,
        Some(binding("copilot", "gpt-5.3-codex"))
    );
    assert!(quiet.is_empty(), "warnings: {quiet:?}");
}

#[test]
fn a_task_that_never_runs_at_the_review_tier_is_not_warned_about() {
    let cfg = scratch_config(
        "lowrung.toml",
        "[routing]\nimplement = { tier = \"mid\" }\n",
    );
    let mut task = task();
    task.path_hints = vec!["src/api/list.rs".to_owned()];
    let plan = Plan {
        source: crate::ir::PlanSource {
            adapter: "markdown".to_owned(),
            hash: "test".to_owned(),
        },
        tasks: vec![task],
        artifacts: Vec::new(),
    };
    let chains: Vec<ResolvedChain> = plan
        .tasks
        .iter()
        .map(|t| crate::route::resolve(t, &cfg))
        .collect();
    let mut warnings = Vec::new();
    plan_for(&plan, &chains, &cfg, claude_only, &mut warnings).expect("resolves");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn review_disabled_and_a_second_opinion_asked_for_is_a_contradiction() {
    let cfg = scratch_config(
        "contradiction.toml",
        "[routing]\nreview = { enabled = false }\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let error = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings)
        .expect_err("the config contradicts itself");
    assert!(
        error.to_string().contains("cannot both be what you meant"),
        "got: {error}"
    );
}

#[test]
fn review_disabled_alone_resolves_to_nothing_without_complaint() {
    let cfg = scratch_config("off.toml", "[routing]\nreview = { enabled = false }\n");
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert_eq!(resolved.primary, None);
    assert_eq!(resolved.second_opinion.len(), plan.tasks.len());
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
}

#[test]
fn plan_for_freezes_the_configured_per_pass_timeout() {
    let cfg = scratch_config(
        "reviewtimeout.toml",
        "[routing]\nreview = { tier = \"frontier\", timeout_secs = 7200 }\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert_eq!(resolved.pass_timeout_secs, Some(7200));
    assert_eq!(
        resolved.pass_timeout().expect("valid"),
        Duration::from_secs(7200)
    );
}

#[test]
fn a_pinned_review_tier_still_gets_a_cross_family_partner() {
    let cfg = scratch_config(
        "pinned.toml",
        "[[pins]]\ntier = \"frontier\"\nagent = \"copilot\"\nmodel = \"gpt-5.3-codex\"\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert_eq!(resolved.primary, Some(binding("copilot", "gpt-5.3-codex")));
    assert_eq!(
        resolved.second_opinion[0],
        Some(binding("claude-code", "claude-opus-5")),
        "the partner crosses back to the other family using its preferred frontier model"
    );
}

const OPUS_ASTRA_PROFILE: &str = "[routing]\n\
     implement = { chain = [\"frontier\"] }\n\
     review = { tier = \"frontier\" }\n\n\
     [routing.effort]\nimplementation = \"max\"\nreview = \"max\"\n\n\
     [[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5-5\"\n";

#[test]
fn an_explicit_opus_5_5_worker_is_reviewed_by_astra_6_alone_at_max() {
    let cfg = scratch_config("opus55-astra6.toml", OPUS_ASTRA_PROFILE);
    let (plan, chains) = auth_plan(&cfg);
    assert_eq!(chains[0].rungs.len(), 1, "{:?}", chains[0].rungs);
    let rung = &chains[0].rungs[0];
    assert_eq!(
        (
            rung.tier,
            rung.binding.agent.as_str(),
            rung.binding.model.as_str()
        ),
        (Tier::Frontier, "claude-code", "claude-opus-5-5")
    );
    assert!(rung.binding.pinned, "the worker is the explicit pin");
    let effort = cfg.resolved_effort_policy();
    assert_eq!(effort.implementation_for(rung.tier), Effort::Max);
    assert_eq!(effort.review, Effort::Max);

    let implementer = binding(&rung.binding.agent, &rung.binding.model);
    let mut warnings = Vec::new();
    let resolved = plan_for(
        &plan,
        &chains,
        &cfg,
        crate::validate::builtin_adapter,
        &mut warnings,
    )
    .expect("resolves on the shipped adapter registry");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("claude-code", "claude-opus-5-5"))
    );
    assert_eq!(resolved.alternative, Some(binding("codex", "gpt-6-astra")));
    assert_eq!(resolved.second_opinion, [None::<PassBinding>]);
    assert_eq!(resolved.agents(), ["claude-code", "codex"]);

    let passes = resolved.passes_for(0, &implementer);
    assert_eq!(passes.len(), 1, "one independent pass: {passes:?}");
    assert_eq!(passes[0].lens, Lens::Acceptance);
    assert_eq!(passes[0].binding, binding("codex", "gpt-6-astra"));
    let reviewer = passes[0].profile(effort.review);
    assert_eq!(
        (
            reviewer.agent.as_str(),
            reviewer.model.as_str(),
            reviewer.effort,
            reviewer.permissions
        ),
        (
            "codex",
            "gpt-6-astra",
            Some(Effort::Max),
            PermissionMode::ReadOnly
        )
    );

    let harness =
        |id: &str| crate::agent::AdapterSource::get(&crate::agent::BuiltinAdapters, id).is_some();
    let claude_and_codex = |agent: &str| matches!(agent, "claude-code" | "codex");
    let mut quiet = Vec::new();
    let via_harness = plan_for(&plan, &chains, &cfg, harness, &mut quiet)
        .expect("resolves on run's built-in harness");
    assert_eq!(via_harness, resolved, "run's built-in harness");
    let restricted = plan_for(&plan, &chains, &cfg, claude_and_codex, &mut quiet)
        .expect("resolves on a Claude and Codex build");
    assert_eq!(restricted, resolved, "a Claude and Codex build");
    assert!(quiet.is_empty(), "warnings: {quiet:?}");

    let mut lonely = Vec::new();
    let single = plan_for(&plan, &chains, &cfg, claude_only, &mut lonely)
        .expect("a Claude-only build still resolves");
    assert_eq!(single.alternative, None);
    assert_eq!(
        single.passes_for(0, &implementer)[0].binding,
        implementer,
        "no other family: the same-model review stands, and says so"
    );
    assert!(
        lonely.iter().any(|w| w.contains("also the reviewer")),
        "warnings: {lonely:?}"
    );
}

#[test]
fn cross_family_off_names_no_alternative_and_says_the_primary_reviews_its_own_work() {
    let cfg = scratch_config(
        "crossoff.toml",
        "[routing]\nimplement = { tier = \"frontier\" }\nreview = { cross_family = false }\n",
    );
    assert!(!cfg.review_cross_family);
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    let primary = binding("claude-code", "claude-opus-5");
    assert_eq!(resolved.enabled, Some(true));
    assert_eq!(resolved.primary, Some(primary.clone()));
    assert_eq!(
        resolved.alternative, None,
        "another family is reachable, but the operator asked for none"
    );
    assert_eq!(resolved.alternative_available, Some(false));
    assert_eq!(resolved.second_opinion, [None::<PassBinding>]);
    assert_eq!(
        resolved.agents(),
        ["claude-code"],
        "the run's probe set names only the primary's agent"
    );
    assert_eq!(
        resolved.passes_for(0, &primary)[0].binding,
        primary,
        "the primary reviews the task its own model implemented"
    );
    assert_eq!(warnings.len(), 1, "exactly one warning: {warnings:?}");
    assert!(
        warnings[0].contains("cross_family = false")
            && warnings[0].contains("claude-code/claude-opus-5"),
        "says why and names the primary: {warnings:?}"
    );
    assert!(warnings[0].contains("t1"), "names the task: {warnings:?}");
}

#[test]
fn cross_family_off_drops_astra_from_an_opus_5_5_run() {
    let profile = OPUS_ASTRA_PROFILE.replace(
        "review = { tier = \"frontier\" }",
        "review = { tier = \"frontier\", cross_family = false }",
    );
    assert_ne!(profile, OPUS_ASTRA_PROFILE, "the switch was written in");
    let cfg = scratch_config("opus55-crossoff.toml", &profile);
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(
        &plan,
        &chains,
        &cfg,
        crate::validate::builtin_adapter,
        &mut warnings,
    )
    .expect("resolves on the shipped adapter registry");
    assert_eq!(
        resolved.primary,
        Some(binding("claude-code", "claude-opus-5-5"))
    );
    assert_eq!(resolved.alternative, None);
    assert_eq!(
        resolved.agents(),
        ["claude-code"],
        "codex is neither probed nor needed"
    );
    assert_eq!(warnings.len(), 1, "warnings: {warnings:?}");
    assert!(
        warnings[0].contains("claude-code/claude-opus-5-5"),
        "names the primary: {warnings:?}"
    );
}

#[test]
fn cross_family_unset_or_true_keeps_the_alternative() {
    for (name, body) in [
        (
            "crossunset.toml",
            "[routing]\nimplement = { tier = \"frontier\" }\nreview = { tier = \"frontier\" }\n",
        ),
        (
            "crosson.toml",
            "[routing]\nimplement = { tier = \"frontier\" }\nreview = { cross_family = true }\n",
        ),
    ] {
        let cfg = scratch_config(name, body);
        assert!(cfg.review_cross_family, "{name}");
        let (plan, chains) = auth_plan(&cfg);
        let mut warnings = Vec::new();
        let resolved =
            plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
        assert_eq!(
            resolved.alternative,
            Some(binding("copilot", "gpt-5.3-codex")),
            "{name}"
        );
        assert_eq!(resolved.alternative_available, Some(true), "{name}");
        assert_eq!(resolved.agents(), ["claude-code", "copilot"], "{name}");
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
    }
}

#[test]
fn cross_family_off_leaves_an_explicit_second_opinion_alone() {
    let body = "[routing]\nreview = { cross_family = false }\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n";
    let cfg = scratch_config("crossoffso.toml", body);
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    let primary = binding("claude-code", "claude-opus-5");
    let second = binding("copilot", "gpt-5.3-codex");
    assert_eq!(resolved.alternative, None);
    assert_eq!(resolved.second_opinion, [Some(second.clone())]);
    assert_eq!(resolved.agents(), ["claude-code", "copilot"]);
    assert_eq!(resolved.required_agents(), ["claude-code", "copilot"]);
    let passes = resolved.passes_for(0, &primary);
    assert_eq!(
        passes
            .iter()
            .map(|p| (p.lens, p.binding.clone()))
            .collect::<Vec<_>>(),
        [(Lens::Acceptance, primary), (Lens::SecondOpinion, second)]
    );

    let error = plan_for(&plan, &chains, &cfg, claude_only, &mut Vec::new())
        .expect_err("an explicit second opinion still refuses when it cannot resolve");
    assert!(error.to_string().contains("Copilot CLI"), "{error}");
}

#[test]
fn cross_family_off_warns_only_for_tasks_that_can_run_on_the_primary() {
    let cfg = scratch_config(
        "lowrungoff.toml",
        "[routing]\nimplement = { tier = \"mid\" }\nreview = { cross_family = false }\n",
    );
    assert!(!cfg.review_cross_family);
    let mut task = task();
    task.path_hints = vec!["src/api/list.rs".to_owned()];
    let plan = Plan {
        source: crate::ir::PlanSource {
            adapter: "markdown".to_owned(),
            hash: "test".to_owned(),
        },
        tasks: vec![task],
        artifacts: Vec::new(),
    };
    let chains: Vec<ResolvedChain> = plan
        .tasks
        .iter()
        .map(|t| crate::route::resolve(t, &cfg))
        .collect();
    let mut warnings = Vec::new();
    plan_for(&plan, &chains, &cfg, claude_only, &mut warnings).expect("resolves");
    assert!(
        warnings.is_empty(),
        "no chain reaches the primary's model: {warnings:?}"
    );

    let cfg = scratch_config(
        "crossoffsoquiet.toml",
        "[routing]\nreview = { cross_family = false }\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n",
    );
    assert!(!cfg.review_cross_family);
    let (plan, chains) = auth_plan(&cfg);
    let mut warnings = Vec::new();
    plan_for(&plan, &chains, &cfg, both_vendors, &mut warnings).expect("resolves");
    assert!(
        warnings.is_empty(),
        "the only task has an explicit second opinion: {warnings:?}"
    );
}

#[test]
fn the_recorded_plan_survives_the_wire() {
    let mut plan = plan_with(Some(binding("copilot", "gpt-5.3-codex")));
    plan.pass_timeout_secs = Some(7200);
    let json = serde_json::to_string(&plan).expect("serialize");
    let back: ReviewPlan = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, plan);

    let empty: ReviewPlan = serde_json::from_str("{}").expect("absent field defaults");
    assert_eq!(empty.pass_timeout_secs, None);
    assert_eq!(empty.enabled, None);
    assert_eq!(empty.alternative_available, None);
    assert_eq!(empty.primary, None);
    assert_eq!(empty.alternative, None);
    assert!(empty.second_opinion.is_empty());
    assert!(
        empty.pass_timeout().is_err(),
        "wire absence must remain observable until the schema-aware resume establishes it"
    );

    let corrupt = ReviewPlan {
        pass_timeout_secs: Some(0),
        ..ReviewPlan::default()
    };
    assert!(
        corrupt.pass_timeout().is_err(),
        "a corrupt recorded zero fails closed on resume"
    );
}

#[test]
fn reviewer_profiles_are_read_only() {
    let profile = profile_for(
        "claude-code",
        "claude-opus-5",
        "review-frontier",
        Effort::High,
    );
    assert_eq!(profile.permissions, PermissionMode::ReadOnly);
    let settings = crate::agent::claude::permission_settings(&profile, &["cargo test".into()]);
    let allow = settings["permissions"]["allow"].to_string();
    assert!(!allow.contains("Edit"), "reviewers never edit: {allow}");
    assert!(
        !allow.contains("Bash"),
        "reviewers run nothing, not even gates: {allow}"
    );
}

#[test]
fn the_obliged_lenses_do_not_depend_on_who_implemented() {
    let primary = PassBinding::new("claude-code", "claude-opus-5");
    let alternative = PassBinding::new("copilot", "gpt-5.6");
    let second = PassBinding::new("codex", "gpt-5.6-codex");
    let implementers = [
        PassBinding::new("claude-code", "claude-sonnet-5"),
        PassBinding::new("copilot", "claude-opus-5"),
        PassBinding::new("antigravity", "claude-opus-5-5"),
        primary.clone(),
        alternative.clone(),
        second.clone(),
        PassBinding::new("", ""),
    ];

    let configurations = [
        ("nothing configured", None, None, None),
        ("primary alone", Some(&primary), None, None),
        (
            "primary and alternative",
            Some(&primary),
            Some(&alternative),
            None,
        ),
        ("primary and second", Some(&primary), None, Some(&second)),
        (
            "all three",
            Some(&primary),
            Some(&alternative),
            Some(&second),
        ),
        ("second alone", None, None, Some(&second)),
    ];

    let mut arities: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for (label, primary, alternative, second_opinion) in configurations {
        let bindings = ReviewBindings {
            primary,
            alternative,
            second_opinion,
        };
        let obliged = obliged_lenses(bindings);
        arities.insert(obliged.len());
        for implementer in &implementers {
            let ran: Vec<Lens> = passes_for(bindings, implementer)
                .into_iter()
                .map(|pass| pass.lens)
                .collect();
            assert_eq!(
                ran,
                obliged,
                "{label}: `{}` implementing changes the lenses the plan obliges",
                implementer.describe()
            );
        }
    }
    assert_eq!(
        arities,
        [0_usize, 1, 2].into_iter().collect(),
        "the grid does not reach all three arities, so the invariance is untested at one of them"
    );
}
