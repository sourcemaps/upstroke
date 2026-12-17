#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn cross_adapter_same_model_rebinds_to_alternative_and_warns_when_unprotected() {
    let shipped = crate::validate::builtin_adapter;

    // 1. Primary antigravity/claude-opus-5-5 vs implementer claude-code/claude-opus-5-5.
    let agy_primary_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [routing.effort]\nreview = \"high\"\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5-5\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\nmodel = \"claude-opus-5-5\"\n";
    let cfg = scratch_config("cross-agy-primary.toml", agy_primary_body);
    let (plan, chains) = implement_plan(&cfg);
    let [chain] = chains.as_slice() else {
        panic!("expected one task chain: {chains:?}");
    };
    let [rung] = chain.rungs.as_slice() else {
        panic!("expected one mid rung: {:?}", chain.rungs);
    };
    assert_eq!(
        (
            rung.tier,
            rung.binding.agent.as_str(),
            rung.binding.model.as_str()
        ),
        (Tier::Mid, "claude-code", "claude-opus-5-5")
    );

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, shipped, &mut warnings)
        .expect("resolves on shipped adapters");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("antigravity", "claude-opus-5-5"))
    );
    assert_eq!(resolved.alternative, Some(binding("codex", "gpt-6-astra")));
    assert_eq!(
        resolved.passes_for(0, &binding("claude-code", "claude-opus-5-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("codex", "gpt-6-astra"),
        }]
    );

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, claude_and_antigravity, &mut warnings)
        .expect("resolves on claude-code + antigravity");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.alternative,
        Some(binding("antigravity", "gemini-4-neon"))
    );
    let passes = resolved.passes_for(0, &binding("claude-code", "claude-opus-5-5"));
    assert_eq!(
        passes,
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("antigravity", "gemini-4-neon"),
        }]
    );

    let off_body = agy_primary_body.replace(
        "review = { tier = \"frontier\" }",
        "review = { tier = \"frontier\", cross_family = false }",
    );
    assert_ne!(off_body, agy_primary_body);
    let cfg_off = scratch_config("cross-agy-primary-off.toml", &off_body);
    let (plan_off, chains_off) = implement_plan(&cfg_off);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings)
        .expect("resolves with cross_family = false");
    assert_eq!(resolved.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one cross-adapter self-review warning: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "cross_family = false",
            "t1 (via claude-code/claude-opus-5-5)",
            "can run on the same underlying model as reviewer antigravity/claude-opus-5-5",
        ],
    );
    assert!(
        !warning.contains("can run on antigravity/claude-opus-5-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    // 2. Reverse direction: primary claude-code/claude-opus-5-5 vs implementer
    //    antigravity/claude-opus-5-5 (and effort-suffixed antigravity/claude-opus-5-5-high).
    let claude_primary_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"claude-opus-5-5\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5-5\"\n";
    let cfg = scratch_config("cross-claude-primary.toml", claude_primary_body);
    let (plan, chains) = implement_plan(&cfg);
    let [chain] = chains.as_slice() else {
        panic!("expected one task chain: {chains:?}");
    };
    let [rung] = chain.rungs.as_slice() else {
        panic!("expected one mid rung: {:?}", chain.rungs);
    };
    assert_eq!(
        (
            rung.tier,
            rung.binding.agent.as_str(),
            rung.binding.model.as_str()
        ),
        (Tier::Mid, "antigravity", "claude-opus-5-5")
    );

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, shipped, &mut warnings)
        .expect("resolves on shipped adapters");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("claude-code", "claude-opus-5-5"))
    );
    assert_eq!(resolved.alternative, Some(binding("codex", "gpt-6-astra")));
    for implementer in [
        binding("antigravity", "claude-opus-5-5"),
        binding("antigravity", "claude-opus-5-5-high"),
    ] {
        assert_eq!(
            resolved.passes_for(0, &implementer),
            [ReviewPass {
                lens: Lens::Acceptance,
                binding: binding("codex", "gpt-6-astra"),
            }],
            "implementer {} must rebind away from claude-code/claude-opus-5-5",
            implementer.describe()
        );
    }

    let off_body = claude_primary_body.replace(
        "review = { tier = \"frontier\" }",
        "review = { tier = \"frontier\", cross_family = false }",
    );
    assert_ne!(off_body, claude_primary_body);
    let cfg_off = scratch_config("cross-claude-primary-off.toml", &off_body);
    let (plan_off, chains_off) = implement_plan(&cfg_off);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings)
        .expect("resolves with cross_family = false");
    assert_eq!(resolved.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "cross_family = false",
            "t1 (via antigravity/claude-opus-5-5)",
            "can run on the same underlying model as reviewer claude-code/claude-opus-5-5",
        ],
    );
    assert!(
        !warning.contains("can run on claude-code/claude-opus-5-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, claude_only, &mut warnings)
        .expect("resolves on claude_only");
    assert_eq!(resolved.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning without alternative: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "t1 (via antigravity/claude-opus-5-5)",
            "can run on the same underlying model as reviewer claude-code/claude-opus-5-5",
            "weak check",
        ],
    );
    assert!(
        !warning.contains("can run on claude-code/claude-opus-5-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    let max_body = format!("{claude_primary_body}\n[routing.effort]\nreview = \"max\"\n");
    let cfg_max = scratch_config("cross-claude-primary-max.toml", &max_body);
    let (plan_max, chains_max) = implement_plan(&cfg_max);
    let message = refused_result(
        plan_for(
            &plan_max,
            &chains_max,
            &cfg_max,
            claude_and_antigravity,
            &mut Vec::new(),
        ),
        "cross-adapter self-review must refuse unreachable antigravity alternative at max",
    );
    assert_names(
        &message,
        &[
            "`cross-family` review role",
            "`gemini-4-neon`",
            "effort `max`",
            "supported levels: low, medium, high, xhigh.",
        ],
    );

    // 3. copilot/claude-opus-5 <-> claude-code/claude-opus-5 in both directions.
    let copilot_impl_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"copilot\"\nmodel = \"claude-opus-5\"\n";
    let cfg = scratch_config("cross-copilot-impl-opus5.toml", copilot_impl_body);
    let (plan, chains) = implement_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, shipped, &mut warnings).expect("resolves");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("claude-code", "claude-opus-5"))
    );
    assert_eq!(resolved.alternative, Some(binding("codex", "gpt-6-astra")));
    assert_eq!(
        resolved.passes_for(0, &binding("copilot", "claude-opus-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("codex", "gpt-6-astra"),
        }]
    );
    let mut warnings = Vec::new();
    let lonely = plan_for(&plan, &chains, &cfg, claude_only, &mut warnings)
        .expect("resolves on claude_only");
    assert_eq!(lonely.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "t1 (via copilot/claude-opus-5)",
            "can run on the same underlying model as reviewer claude-code/claude-opus-5",
            "weak check",
        ],
    );
    assert!(
        !warning.contains("can run on claude-code/claude-opus-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    let copilot_primary_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"copilot\"\nmodel = \"claude-opus-5\"\n";
    let cfg = scratch_config("cross-copilot-primary-opus5.toml", copilot_primary_body);
    let (plan, chains) = implement_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, shipped, &mut warnings).expect("resolves");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(resolved.primary, Some(binding("copilot", "claude-opus-5")));
    assert_eq!(resolved.alternative, Some(binding("codex", "gpt-6-astra")));
    assert_eq!(
        resolved.passes_for(0, &binding("claude-code", "claude-opus-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("codex", "gpt-6-astra"),
        }]
    );
    let copilot_primary_off = copilot_primary_body.replace(
        "review = { tier = \"frontier\" }",
        "review = { tier = \"frontier\", cross_family = false }",
    );
    let cfg_off = scratch_config("cross-copilot-primary-opus5-off.toml", &copilot_primary_off);
    let (plan_off, chains_off) = implement_plan(&cfg_off);
    let mut warnings = Vec::new();
    let resolved_off = plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings)
        .expect("resolves with cross_family = false");
    assert_eq!(resolved_off.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "cross_family = false",
            "t1 (via claude-code/claude-opus-5)",
            "can run on the same underlying model as reviewer copilot/claude-opus-5",
        ],
    );
    assert!(
        !warning.contains("can run on copilot/claude-opus-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    // 4. Second-opinion family independence preserved.
    let second_opinion_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [routing.effort]\nreview = \"high\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\nmodel = \"claude-opus-5-5\"\n\n\
        [[routing.overrides]]\npaths = [\"src/auth/**\"]\n\
        second_opinion = \"different-vendor\"\n";
    let cfg = scratch_config("cross-agy-second-opinion.toml", second_opinion_body);
    let (plan, chains) = implement_plan(&cfg);

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, shipped, &mut warnings)
        .expect("resolves second opinion on shipped build");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("antigravity", "claude-opus-5-5"))
    );
    assert_eq!(
        resolved.second_opinion,
        [Some(binding("codex", "gpt-6-astra"))]
    );
    let passes = resolved.passes_for(0, &binding("claude-code", "claude-opus-5-5"));
    assert_eq!(
        passes,
        [
            ReviewPass {
                lens: Lens::Acceptance,
                binding: binding("antigravity", "claude-opus-5-5"),
            },
            ReviewPass {
                lens: Lens::SecondOpinion,
                binding: binding("codex", "gpt-6-astra"),
            },
        ]
    );
    let [first, second] = passes.as_slice() else {
        panic!("expected two passes: {passes:?}");
    };
    assert_ne!(first.binding, second.binding);
    assert_ne!(second.binding.agent, "claude-code");

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, antigravity_only, &mut warnings)
        .expect("resolves second opinion on antigravity_only");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.second_opinion,
        [Some(binding("antigravity", "gemini-4-neon"))]
    );
    let passes = resolved.passes_for(0, &binding("antigravity", "claude-opus-5-5"));
    assert_eq!(
        passes,
        [
            ReviewPass {
                lens: Lens::Acceptance,
                binding: binding("antigravity", "claude-opus-5-5"),
            },
            ReviewPass {
                lens: Lens::SecondOpinion,
                binding: binding("antigravity", "gemini-4-neon"),
            },
        ]
    );
    let [first, second] = passes.as_slice() else {
        panic!("expected two passes: {passes:?}");
    };
    assert_ne!(first.binding, second.binding);
    assert_ne!(second.binding.agent, "claude-code");

    let refused = refused_result(
        plan_for(&plan, &chains, &cfg, claude_only, &mut Vec::new()),
        "claude-code/* must never satisfy a different-vendor second opinion for antigravity/claude-opus-5-5",
    );
    assert_names(&refused, &["t1", "anthropic"]);
}

#[test]
fn mixed_cross_adapter_and_exact_tasks_report_each_tasks_matching_binding() {
    let shipped = crate::validate::builtin_adapter;
    let base_body = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        design = { chain = [\"frontier\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"claude-opus-5-5\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5-5\"\n";

    let mixed_plan = |cfg: &Config| {
        let mut t1 = task();
        t1.id = TaskId::from("t1");
        t1.kind = TaskKind::Implement;
        let mut t2 = task();
        t2.id = TaskId::from("t2");
        t2.kind = TaskKind::Design;
        let plan = Plan {
            source: crate::ir::PlanSource {
                adapter: "markdown".to_owned(),
                hash: "test".to_owned(),
            },
            tasks: vec![t1, t2],
            artifacts: Vec::new(),
        };
        let chains: Vec<ResolvedChain> = plan
            .tasks
            .iter()
            .map(|t| crate::route::resolve(t, cfg))
            .collect();
        let [c1, c2] = chains.as_slice() else {
            panic!("expected two task chains: {chains:?}");
        };
        let [r1] = c1.rungs.as_slice() else {
            panic!("expected one rung for t1: {:?}", c1.rungs);
        };
        let [r2] = c2.rungs.as_slice() else {
            panic!("expected one rung for t2: {:?}", c2.rungs);
        };
        assert_eq!(
            (r1.binding.agent.as_str(), r1.binding.model.as_str()),
            ("antigravity", "claude-opus-5-5")
        );
        assert_eq!(
            (r2.binding.agent.as_str(), r2.binding.model.as_str()),
            ("claude-code", "claude-opus-5-5")
        );
        (plan, chains)
    };

    let cfg = scratch_config("mixed-self-review-claude-only.toml", base_body);
    let (plan, chains) = mixed_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, claude_only, &mut warnings)
        .expect("resolves on claude_only");
    assert_eq!(resolved.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning on claude_only: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "t1 (via antigravity/claude-opus-5-5), t2 (via claude-code/claude-opus-5-5)",
            "can run on the same underlying model as reviewer claude-code/claude-opus-5-5",
            "weak check",
        ],
    );
    assert!(
        !warning.contains("can run on claude-code/claude-opus-5-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );

    let off_body = base_body.replace(
        "review = { tier = \"frontier\" }",
        "review = { tier = \"frontier\", cross_family = false }",
    );
    assert_ne!(off_body, base_body);
    let cfg_off = scratch_config("mixed-self-review-cross-off.toml", &off_body);
    let (plan_off, chains_off) = mixed_plan(&cfg_off);
    let mut warnings = Vec::new();
    let resolved_off = plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings)
        .expect("resolves with cross_family = false");
    assert_eq!(resolved_off.alternative, None);
    let [warning] = warnings.as_slice() else {
        panic!("expected one self-review warning with cross_family = false: {warnings:?}");
    };
    assert_names(
        warning,
        &[
            "cross_family = false",
            "t1 (via antigravity/claude-opus-5-5), t2 (via claude-code/claude-opus-5-5)",
            "can run on the same underlying model as reviewer claude-code/claude-opus-5-5",
        ],
    );
    assert!(
        !warning.contains("can run on claude-code/claude-opus-5-5"),
        "must not claim t1 runs on the reviewer binding: {warning}"
    );
}

#[test]
fn cross_adapter_distinct_models_in_same_family_keep_the_primary_reviewer() {
    let shipped = crate::validate::builtin_adapter;

    // Sonnet 5.5 on Antigravity vs Opus 5.5 on Claude Code: same family, distinct models.
    let sonnet_vs_opus_off = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\", cross_family = false }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"claude-sonnet-5-5\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5-5\"\n";
    let cfg_off = scratch_config("cross-distinct-sonnet-opus-off.toml", sonnet_vs_opus_off);
    let (plan_off, chains_off) = implement_plan(&cfg_off);
    let [chain] = chains_off.as_slice() else {
        panic!("expected one chain: {chains_off:?}");
    };
    let [rung] = chain.rungs.as_slice() else {
        panic!("expected one mid rung: {:?}", chain.rungs);
    };
    assert_eq!(
        (rung.binding.agent.as_str(), rung.binding.model.as_str()),
        ("antigravity", "claude-sonnet-5-5")
    );

    let mut warnings = Vec::new();
    let resolved_off =
        plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings).expect("resolves");
    assert!(
        warnings.is_empty(),
        "distinct models in the same family must not emit a self-review warning: {warnings:?}"
    );
    assert_eq!(
        resolved_off.passes_for(0, &binding("antigravity", "claude-sonnet-5-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("claude-code", "claude-opus-5-5"),
        }]
    );

    let sonnet_vs_opus_on = sonnet_vs_opus_off.replace(
        "review = { tier = \"frontier\", cross_family = false }",
        "review = { tier = \"frontier\" }",
    );
    let cfg_on = scratch_config("cross-distinct-sonnet-opus-on.toml", &sonnet_vs_opus_on);
    let (plan_on, chains_on) = implement_plan(&cfg_on);
    let mut warnings = Vec::new();
    let resolved_on =
        plan_for(&plan_on, &chains_on, &cfg_on, shipped, &mut warnings).expect("resolves");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved_on.alternative,
        Some(binding("codex", "gpt-6-astra"))
    );
    assert_eq!(
        resolved_on.passes_for(0, &binding("antigravity", "claude-sonnet-5-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("claude-code", "claude-opus-5-5"),
        }],
        "even with an alternative available, distinct models keep the primary reviewer"
    );

    // Opus 5.5 on Antigravity vs Opus 5 on Claude Code: distinct versions.
    let opus55_vs_opus5_off = "[routing]\n\
        implement = { chain = [\"mid\"] }\n\
        review = { tier = \"frontier\", cross_family = false }\n\n\
        [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"claude-opus-5-5\"\n";
    let cfg_off = scratch_config("cross-distinct-opus55-opus5-off.toml", opus55_vs_opus5_off);
    let (plan_off, chains_off) = implement_plan(&cfg_off);
    let mut warnings = Vec::new();
    let resolved_off =
        plan_for(&plan_off, &chains_off, &cfg_off, shipped, &mut warnings).expect("resolves");
    assert!(
        warnings.is_empty(),
        "distinct versions must not emit a self-review warning: {warnings:?}"
    );
    assert_eq!(
        resolved_off.primary,
        Some(binding("claude-code", "claude-opus-5"))
    );

    let opus55_vs_opus5_on = opus55_vs_opus5_off.replace(
        "review = { tier = \"frontier\", cross_family = false }",
        "review = { tier = \"frontier\" }",
    );
    let cfg_on = scratch_config("cross-distinct-opus55-opus5-on.toml", &opus55_vs_opus5_on);
    let (plan_on, chains_on) = implement_plan(&cfg_on);
    let mut warnings = Vec::new();
    let resolved_on =
        plan_for(&plan_on, &chains_on, &cfg_on, shipped, &mut warnings).expect("resolves");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved_on.alternative,
        Some(binding("codex", "gpt-6-astra"))
    );
    assert_eq!(
        resolved_on.passes_for(0, &binding("antigravity", "claude-opus-5-5")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("claude-code", "claude-opus-5"),
        }],
        "distinct versions keep the primary reviewer even when an alternative exists"
    );

    // antigravity_only with gemini-4-neon primary crosses cleanly to antigravity/claude-opus-5-5.
    let neon_primary_body = "[routing]\n\
        implement = { chain = [\"frontier\"] }\n\
        review = { tier = \"frontier\" }\n\n\
        [routing.effort]\nreview = \"high\"\n\n\
        [[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\nmodel = \"gemini-4-neon\"\n";
    let cfg = scratch_config("cross-agy-only-neon.toml", neon_primary_body);
    let (plan, chains) = implement_plan(&cfg);
    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, antigravity_only, &mut warnings)
        .expect("resolves on antigravity_only");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.primary,
        Some(binding("antigravity", "gemini-4-neon"))
    );
    assert_eq!(
        resolved.alternative,
        Some(binding("antigravity", "claude-opus-5-5"))
    );
    assert_eq!(
        resolved.passes_for(0, &binding("antigravity", "gemini-4-neon")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("antigravity", "claude-opus-5-5"),
        }]
    );
    assert_eq!(
        resolved.passes_for(0, &binding("antigravity", "gemini-4-carbon")),
        [ReviewPass {
            lens: Lens::Acceptance,
            binding: binding("antigravity", "gemini-4-neon"),
        }]
    );
}
