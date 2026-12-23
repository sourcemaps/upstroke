#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const NEON_REVIEWER: &str =
    "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\nmodel = \"gemini-4-neon\"\n";

const CARBON_REVIEWER: &str = "[routing]\nreview = { tier = \"mid\" }\n\n\
     [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"gemini-4-carbon\"\n";

const MID_CHAIN_MAX_REVIEW: &str =
    "[routing]\nimplement = { chain = [\"mid\"] }\n\n[routing.effort]\nreview = \"max\"\n";

fn planned_reviews(
    name: &str,
    body: &str,
    has_adapter: impl Fn(&str) -> bool,
) -> Result<ReviewPlan, UpstrokeError> {
    let cfg = scratch_config(name, body);
    let (mut plan, _) = auth_plan(&cfg);
    let mut undemanding = task();
    undemanding.id = TaskId::from("t0");
    plan.tasks.insert(0, undemanding);
    let chains: Vec<ResolvedChain> = plan
        .tasks
        .iter()
        .map(|t| crate::route::resolve(t, &cfg))
        .collect();
    plan_for(&plan, &chains, &cfg, has_adapter, &mut Vec::new())
}

fn refused_review(name: &str, body: &str, has_adapter: impl Fn(&str) -> bool) -> String {
    match planned_reviews(name, body, has_adapter) {
        Err(UpstrokeError::Refused { message }) => message,
        other => panic!("the review effort must be refused: {other:?}\n{body}"),
    }
}

#[test]
fn a_pinned_antigravity_reviewer_is_refused_at_an_effort_its_model_lacks() {
    let shipped = crate::validate::builtin_adapter;
    for tail in [
        "effort = \"xhigh\"\n\n[routing.effort]\nreview = \"max\"\n",
        "\n[routing.effort]\nreview = \"max\"\n",
        "effort = \"max\"\n",
    ] {
        let body = format!("{NEON_REVIEWER}{tail}");
        assert_names(
            &refused_review("agyneonmax.toml", &body, shipped),
            &[
                "`primary` review role",
                "`gemini-4-neon`",
                "effort `max`",
                "supported levels: low, medium, high, xhigh.",
            ],
        );
    }

    let body = format!("{CARBON_REVIEWER}\n[routing.effort]\nreview = \"xhigh\"\n");
    assert_names(
        &refused_review("agycarbonxhigh.toml", &body, shipped),
        &[
            "`primary` review role",
            "`gemini-4-carbon`",
            "effort `xhigh`",
            "supported levels: low, medium, high.",
        ],
    );
}

#[test]
fn a_cross_family_antigravity_reviewer_is_refused_at_an_effort_its_model_lacks() {
    let body = "[routing.effort]\nreview = \"max\"\n";
    assert_names(
        &refused_review("agycrossmax.toml", body, claude_and_antigravity),
        &[
            "`cross-family` review role",
            "`gemini-4-neon`",
            "effort `max`",
            "supported levels: low, medium, high, xhigh.",
        ],
    );
}

#[test]
fn an_alternative_no_task_can_reach_is_not_held_to_the_review_effort() {
    let cfg = scratch_config("agyunreachedmax.toml", MID_CHAIN_MAX_REVIEW);
    let plan = Plan {
        source: crate::ir::PlanSource {
            adapter: "markdown".to_owned(),
            hash: "test".to_owned(),
        },
        tasks: vec![task()],
        artifacts: Vec::new(),
    };
    let chains = [crate::route::resolve(&plan.tasks[0], &cfg)];
    let workers: Vec<&str> = chains[0]
        .rungs
        .iter()
        .map(|rung| rung.binding.model.as_str())
        .collect();
    assert_eq!(workers, ["claude-sonnet-5"]);

    let mut warnings = Vec::new();
    let resolved = plan_for(&plan, &chains, &cfg, claude_and_antigravity, &mut warnings)
        .expect("an unreachable reviewer's effort blocks nothing");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(
        resolved.alternative,
        Some(binding("antigravity", "gemini-4-neon")),
        "the alternative is still chosen, whatever its effort"
    );
    let passes = resolved.passes_for(0, &binding("claude-code", "claude-sonnet-5"));
    assert_eq!(passes.len(), 1);
    assert_eq!(passes[0].binding, binding("claude-code", "claude-opus-5"));
}

#[test]
fn a_second_opinion_leaves_the_alternative_unreached_and_its_effort_unchecked() {
    assert_names(
        &refused_review(
            "agyreachedmax.toml",
            MID_CHAIN_MAX_REVIEW,
            claude_and_antigravity,
        ),
        &["`cross-family` review role", "`gemini-4-neon`"],
    );

    let seconded = format!(
        "{MID_CHAIN_MAX_REVIEW}\n[[routing.overrides]]\npaths = [\"src/auth/**\"]\n\
         second_opinion = \"different-vendor\"\n"
    );
    assert_names(
        &refused_review("agysecondedmax.toml", &seconded, claude_and_antigravity),
        &[
            "`second-opinion` review role for task `t1`",
            "`gemini-4-neon`",
        ],
    );

    // `plan_for` picks the alternative and the second opinion by the same rule, so they differ
    // here only because Codex becomes available after the first pick.
    let codex_installed = std::cell::Cell::new(false);
    let has_adapter = |agent: &str| {
        if agent == "antigravity" {
            codex_installed.set(true);
        }
        claude_and_antigravity(agent) || (agent == "codex" && codex_installed.get())
    };
    let planned = planned_reviews("agysecondedcodex.toml", &seconded, has_adapter)
        .expect("no task can reach the alternative");
    assert_eq!(
        planned.alternative,
        Some(binding("antigravity", "gemini-4-neon"))
    );
    assert_eq!(
        planned.second_opinion,
        [None, Some(binding("codex", "gpt-6-astra"))]
    );
}

#[test]
fn an_antigravity_second_opinion_is_refused_naming_the_task_that_demands_it() {
    let body = "[routing]\nreview = { cross_family = false }\n\n\
         [routing.effort]\nreview = \"max\"\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n";
    assert_names(
        &refused_review("agysecondmax.toml", body, claude_and_antigravity),
        &[
            "`second-opinion` review role for task `t1`",
            "`gemini-4-neon`",
            "effort `max`",
            "supported levels: low, medium, high, xhigh.",
        ],
    );
}

#[test]
fn supported_review_efforts_plan_antigravity_in_every_review_role() {
    let shipped = crate::validate::builtin_adapter;
    let neon = binding("antigravity", "gemini-4-neon");
    for tail in [
        "effort = \"xhigh\"\n",
        "\n[routing.effort]\nreview = \"xhigh\"\n",
        "effort = \"max\"\n\n[routing.effort]\nreview = \"xhigh\"\n",
    ] {
        let body = format!("{NEON_REVIEWER}{tail}");
        let planned = planned_reviews("agyneonxhigh.toml", &body, shipped)
            .unwrap_or_else(|error| panic!("{error}\n{body}"));
        assert_eq!(planned.primary, Some(neon.clone()), "{body}");
    }

    let body = format!("{CARBON_REVIEWER}\n[routing.effort]\nreview = \"high\"\n");
    let planned = planned_reviews("agycarbonhigh.toml", &body, shipped)
        .expect("gemini-4-carbon supports `high`");
    assert_eq!(
        planned.primary,
        Some(binding("antigravity", "gemini-4-carbon"))
    );

    let body = "[routing.effort]\nreview = \"xhigh\"\n\n\
         [[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
         \"different-vendor\"\n";
    let planned = planned_reviews("agypartnerxhigh.toml", body, claude_and_antigravity)
        .expect("gemini-4-neon supports `xhigh`");
    assert_eq!(planned.alternative, Some(neon.clone()));
    assert_eq!(planned.second_opinion, [None, Some(neon)]);
}

#[test]
fn review_disabled_leaves_an_unsupported_antigravity_effort_unchecked() {
    let body = format!(
        "[routing]\nreview = {{ enabled = false }}\n\n\
         [routing.effort]\nreview = \"max\"\n\n{NEON_REVIEWER}"
    );
    let planned = planned_reviews("agyoff.toml", &body, crate::validate::builtin_adapter)
        .expect("no reviewer runs, so no review effort applies");
    assert_eq!(planned.primary, None);
}

#[test]
fn the_primary_binding_is_the_tiers_pin_or_its_example() {
    let primary_of = |name: &str, body: &str| primary_binding(&scratch_config(name, body));
    let example = |tier| {
        let entry = catalog::example_binding(tier);
        binding(entry.agent, entry.model)
    };
    assert_ne!(example(Tier::Mid), example(Tier::Frontier));

    assert_eq!(
        primary_of("primarybindingpin.toml", NEON_REVIEWER),
        binding("antigravity", "gemini-4-neon"),
        "a pin for the frontier tier, which review uses unless one is named"
    );
    assert_eq!(
        primary_of("primarybindingexample.toml", MID_CHAIN_MAX_REVIEW),
        example(Tier::Frontier),
        "no pin for the frontier tier"
    );

    let mid_review = "[routing]\nreview = { tier = \"mid\" }\n\n";
    assert_eq!(
        primary_of("primarybindingmidpin.toml", CARBON_REVIEWER),
        binding("antigravity", "gemini-4-carbon"),
        "a pin for the configured mid tier"
    );
    assert_eq!(
        primary_of("primarybindingmidexample.toml", mid_review),
        example(Tier::Mid),
        "no pin at all for the configured mid tier"
    );
    let frontier_pin_only = format!("{mid_review}{NEON_REVIEWER}");
    assert_eq!(
        primary_of("primarybindingmidonly.toml", frontier_pin_only.as_str()),
        example(Tier::Mid),
        "a frontier pin does not answer for the configured mid tier"
    );
}

#[test]
fn the_primary_binding_and_its_effort_check_answer_with_review_disabled() {
    let body = format!(
        "[routing]\nreview = {{ enabled = false }}\n\n\
         [routing.effort]\nreview = \"max\"\n\n{NEON_REVIEWER}"
    );
    let cfg = scratch_config("primarybindingoff.toml", &body);
    assert!(!cfg.review_enabled, "{body}");
    let primary = primary_binding(&cfg);
    assert_eq!(primary, binding("antigravity", "gemini-4-neon"));

    let effort = cfg.review_effort();
    assert_eq!(effort, Effort::Max);
    let refused = refused_result(check_primary_effort(&primary, effort), "effort `max`");
    assert!(
        refused.starts_with("the `primary` review role cannot run: "),
        "{refused}"
    );
    assert_names(
        &refused,
        &[
            "`primary` review role",
            "`gemini-4-neon`",
            "effort `max`",
            "supported levels: low, medium, high, xhigh.",
        ],
    );

    let accepted = check_primary_effort(&primary, Effort::XHigh);
    assert!(accepted.is_ok(), "{accepted:?}");
}
