#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use crate::ir::{Effort, Tier};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Anthropic,
    OpenAI,
    Google,
}

impl fmt::Display for Family {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Anthropic => "anthropic",
            Self::OpenAI => "openai",
            Self::Google => "google",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    pub agent: &'static str,
    pub model: &'static str,
    pub tier: Tier,
    pub family: Family,
}

const fn entry(
    agent: &'static str,
    model: &'static str,
    tier: Tier,
    family: Family,
) -> CatalogEntry {
    CatalogEntry {
        agent,
        model,
        tier,
        family,
    }
}

const EXAMPLE_SMALL: CatalogEntry = entry(
    "claude-code",
    "claude-haiku-4-5",
    Tier::Small,
    Family::Anthropic,
);
const EXAMPLE_MID: CatalogEntry = entry(
    "claude-code",
    "claude-sonnet-5",
    Tier::Mid,
    Family::Anthropic,
);
const EXAMPLE_FRONTIER: CatalogEntry = entry(
    "claude-code",
    "claude-opus-5",
    Tier::Frontier,
    Family::Anthropic,
);

pub const CATALOG: &[CatalogEntry] = &[
    EXAMPLE_SMALL,
    entry(
        "claude-code",
        "claude-sonnet-4-5",
        Tier::Mid,
        Family::Anthropic,
    ),
    EXAMPLE_MID,
    EXAMPLE_FRONTIER,
    entry(
        "claude-code",
        "claude-opus-5-5",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry(
        "claude-code",
        "claude-fable-5-2",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry(
        "claude-code",
        "claude-opus-5-6",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry(
        "claude-code",
        "claude-opus-4-8",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry("copilot", "gpt-5-mini", Tier::Small, Family::OpenAI),
    entry("copilot", "gemini-3.1-pro", Tier::Mid, Family::Google),
    entry("copilot", "claude-sonnet-5", Tier::Mid, Family::Anthropic),
    entry("codex", "gpt-6-astra", Tier::Frontier, Family::OpenAI),
    entry("copilot", "gpt-5.3-codex", Tier::Frontier, Family::OpenAI),
    entry(
        "copilot",
        "claude-opus-5",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry("codex", "gpt-5.6-sol", Tier::Frontier, Family::OpenAI),
    entry("codex", "gpt-6.2-sol", Tier::Frontier, Family::OpenAI),
    entry("codex", "gpt-6.2-astra", Tier::Frontier, Family::OpenAI),
    entry(
        "antigravity",
        "gemini-4-neon",
        Tier::Frontier,
        Family::Google,
    ),
    entry("antigravity", "gemini-4-carbon", Tier::Mid, Family::Google),
    entry(
        "antigravity",
        "gemini-4-hydrogen",
        Tier::Small,
        Family::Google,
    ),
    entry(
        "antigravity",
        "claude-opus-5-5",
        Tier::Frontier,
        Family::Anthropic,
    ),
    entry(
        "antigravity",
        "claude-sonnet-5-5",
        Tier::Mid,
        Family::Anthropic,
    ),
    entry("codex", "gpt-6.3-astra", Tier::Frontier, Family::OpenAI),
];

pub fn lookup(agent: &str, model: &str) -> Option<CatalogEntry> {
    CATALOG
        .iter()
        .copied()
        .find(|e| e.agent == agent && e.model == model)
}

pub fn known_models(agent: &str) -> Vec<&'static str> {
    CATALOG
        .iter()
        .filter(|e| e.agent == agent)
        .map(|e| e.model)
        .collect()
}

pub fn example_binding(tier: Tier) -> CatalogEntry {
    match tier {
        Tier::Small => EXAMPLE_SMALL,
        Tier::Mid => EXAMPLE_MID,
        Tier::Frontier => EXAMPLE_FRONTIER,
    }
}

pub fn different_family_at(
    tier: Tier,
    not_family: Family,
    has_adapter: impl Fn(&str) -> bool,
) -> Option<CatalogEntry> {
    CATALOG
        .iter()
        .copied()
        .find(|e| e.tier == tier && e.family != not_family && has_adapter(e.agent))
}

pub fn missing_from(agent: &str, advertised: &[String]) -> Vec<&'static str> {
    if advertised.is_empty() {
        return Vec::new();
    }
    let seen: Vec<String> = advertised.iter().map(|model| normalize(model)).collect();
    let missing: Vec<&'static str> = CATALOG
        .iter()
        .filter(|entry| entry.agent == agent)
        .map(|entry| entry.model)
        .filter(|model| !seen.contains(&normalize(model)))
        .collect();
    let overlap = CATALOG
        .iter()
        .filter(|entry| entry.agent == agent)
        .any(|entry| seen.contains(&normalize(entry.model)));
    if overlap { missing } else { Vec::new() }
}

/// Canonical underlying model identity independent of transport adapter.
///
/// For `antigravity`, a catalogued base model carrying a known effort
/// suffix (such as `claude-opus-5-5-high` or `gemini-4-neon-xhigh`)
/// canonicalizes to its unsuffixed base model; all other names stay as
/// given.
#[must_use]
pub fn canonical_model<'a>(agent: &str, model: &'a str) -> &'a str {
    if agent != "antigravity" {
        return model;
    }
    let Some((base, suffix)) = model.rsplit_once('-') else {
        return model;
    };
    if lookup("antigravity", base).is_some()
        && Effort::ALL
            .into_iter()
            .any(|effort| effort.to_string() == suffix)
    {
        base
    } else {
        model
    }
}

/// Whether two `(agent, model)` bindings drive the same underlying model,
/// independently of which transport adapter carries it (`DESIGN.md` §11.3).
#[must_use]
pub fn same_underlying_model(
    left_agent: &str,
    left_model: &str,
    right_agent: &str,
    right_model: &str,
) -> bool {
    if left_agent == right_agent && left_model == right_model {
        return true;
    }
    let left = canonical_model(left_agent, left_model);
    let right = canonical_model(right_agent, right_model);
    !left.is_empty() && left == right
}

fn normalize(model: &str) -> String {
    model
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cli_that_enumerates_models_is_cross_checked_against_the_catalog() {
        assert!(missing_from("copilot", &[]).is_empty());

        let advertised: Vec<String> = ["gpt-5-mini", "gpt-5.3-codex", "claude-sonnet-5"]
            .map(str::to_owned)
            .to_vec();
        let missing = missing_from("copilot", &advertised);
        assert_eq!(missing, ["gemini-3.1-pro", "claude-opus-5"], "{missing:?}");
        assert!(!missing.contains(&"claude-haiku-4-5"));
    }

    #[test]
    fn example_bindings_cover_every_tier_and_exist_in_catalog() {
        for tier in [Tier::Small, Tier::Mid, Tier::Frontier] {
            let e = example_binding(tier);
            assert_eq!(e.tier, tier);
            assert_eq!(lookup(e.agent, e.model), Some(e));
        }
    }

    #[test]
    fn lookup_misses_unknown_models() {
        assert!(lookup("claude-code", "claude-opus-4-8").is_some());
        assert!(lookup("claude-code", "gpt-5").is_none());
        assert!(lookup("aider", "anything").is_none());
    }

    #[test]
    fn known_models_scoped_to_agent() {
        let models = known_models("copilot");
        assert!(models.contains(&"gpt-5.3-codex"));
        assert!(!models.contains(&"claude-opus-4-8"));
    }

    fn everything(_: &str) -> bool {
        true
    }

    #[test]
    fn a_second_opinion_crosses_families_not_merely_vendors() {
        let picked = different_family_at(Tier::Frontier, Family::Anthropic, everything)
            .expect("an openai frontier model exists");
        assert_eq!(picked.family, Family::OpenAI);
        assert_eq!(
            (picked.agent, picked.model),
            ("codex", "gpt-6-astra"),
            "Astra 6 is the preferred OpenAI frontier partner wherever codex is driveable"
        );

        let without_codex = |agent: &str| agent != "codex";
        let picked = different_family_at(Tier::Frontier, Family::Anthropic, without_codex)
            .expect("copilot still serves an openai frontier model");
        assert_eq!(
            (picked.agent, picked.model),
            ("copilot", "gpt-5.3-codex"),
            "a build without codex keeps the partner it had before Astra 6 was registered"
        );

        let picked = different_family_at(Tier::Mid, Family::Anthropic, everything)
            .expect("a non-anthropic mid model exists");
        assert_eq!((picked.agent, picked.model), ("copilot", "gemini-3.1-pro"));

        let picked = different_family_at(Tier::Frontier, Family::OpenAI, everything)
            .expect("an anthropic frontier model exists");
        assert_eq!(picked.family, Family::Anthropic);
        assert_eq!(
            (picked.agent, picked.model),
            ("claude-code", "claude-opus-5"),
            "the default Opus binding stays ahead of the pin-only Opus 5.5 and retained legacy slugs"
        );
    }

    #[test]
    fn the_requested_frontier_pair_is_registered_exactly_and_nothing_near_it_is() {
        let opus = lookup("claude-code", "claude-opus-5-5").expect("Opus 5.5 is catalogued");
        assert_eq!(
            (opus.tier, opus.family),
            (Tier::Frontier, Family::Anthropic)
        );
        let astra = lookup("codex", "gpt-6-astra").expect("Astra 6 is catalogued");
        assert_eq!((astra.tier, astra.family), (Tier::Frontier, Family::OpenAI));

        for (agent, model) in [
            ("claude-code", "claude-opus-5.5"),
            ("claude-code", "opus"),
            ("copilot", "claude-opus-5-5"),
            ("codex", "claude-opus-5-5"),
            ("codex", "gpt-6"),
            ("codex", "gpt-6-astra-latest"),
            ("claude-code", "gpt-6-astra"),
            ("copilot", "gpt-6-astra"),
        ] {
            assert!(
                lookup(agent, model).is_none(),
                "{agent}/{model} must stay unknown"
            );
        }

        let claude_and_codex = |agent: &str| matches!(agent, "claude-code" | "codex");
        assert_eq!(
            different_family_at(Tier::Frontier, opus.family, claude_and_codex),
            Some(astra),
            "an Opus 5.5 primary crosses to Astra 6 on a Claude and Codex build"
        );
        assert_eq!(
            different_family_at(Tier::Frontier, opus.family, everything),
            Some(astra),
            "and on the shipped build, which also carries the copilot adapter"
        );
        assert_eq!(
            example_binding(Tier::Frontier),
            EXAMPLE_FRONTIER,
            "registering the pair changes no default binding"
        );
    }

    #[test]
    fn fable_5_2_is_registered_exactly_behind_opus_5_5_and_moves_no_default() {
        let fable = lookup("claude-code", "claude-fable-5-2").expect("Fable 5.2 is catalogued");
        assert_eq!(
            (fable.tier, fable.family),
            (Tier::Frontier, Family::Anthropic)
        );

        let position = |agent: &str, model: &str| {
            CATALOG
                .iter()
                .position(|e| e.agent == agent && e.model == model)
                .unwrap_or_else(|| panic!("{agent}/{model} is catalogued"))
        };
        assert_eq!(
            position("claude-code", "claude-fable-5-2"),
            position("claude-code", "claude-opus-5-5") + 1,
            "Fable 5.2 sits immediately behind Opus 5.5"
        );

        for (agent, model) in [
            ("claude-code", "claude-fable-5.2"),
            ("claude-code", "fable"),
            ("claude-code", "claude-fable"),
            ("copilot", "claude-fable-5-2"),
            ("codex", "claude-fable-5-2"),
        ] {
            assert!(
                lookup(agent, model).is_none(),
                "{agent}/{model} must stay unknown"
            );
        }

        assert_eq!(
            example_binding(Tier::Frontier),
            EXAMPLE_FRONTIER,
            "registering Fable 5.2 changes no default binding"
        );
        assert_eq!(
            different_family_at(Tier::Frontier, Family::OpenAI, everything)
                .map(|picked| (picked.agent, picked.model)),
            Some(("claude-code", "claude-opus-5")),
            "the Anthropic partner of an OpenAI-family primary is still the default Opus"
        );
        assert_eq!(
            CATALOG
                .iter()
                .find(|e| e.agent == "claude-code" && e.tier == Tier::Frontier)
                .map(|e| e.model),
            Some("claude-opus-5"),
            "claude-code's first frontier entry, the repair ladder's pick, is still the default Opus"
        );
    }

    #[test]
    fn opus_5_6_is_registered_exactly_behind_fable_5_2_and_moves_no_default() {
        let opus = lookup("claude-code", "claude-opus-5-6").expect("Opus 5.6 is catalogued");
        assert_eq!(
            (opus.tier, opus.family),
            (Tier::Frontier, Family::Anthropic)
        );
        assert_eq!(
            known_models("claude-code"),
            [
                "claude-haiku-4-5",
                "claude-sonnet-4-5",
                "claude-sonnet-5",
                "claude-opus-5",
                "claude-opus-5-5",
                "claude-fable-5-2",
                "claude-opus-5-6",
                "claude-opus-4-8",
            ],
            "Opus 5.6 sits immediately behind Fable 5.2 and reorders nothing"
        );

        for (agent, model) in [
            ("claude-code", "claude-opus-5.6"),
            ("claude-code", "claude-opus-5-6-high"),
            ("copilot", "claude-opus-5-6"),
            ("codex", "claude-opus-5-6"),
            ("antigravity", "claude-opus-5-6"),
        ] {
            assert!(
                lookup(agent, model).is_none(),
                "{agent}/{model} must stay unknown"
            );
        }

        assert_eq!(
            [Tier::Small, Tier::Mid, Tier::Frontier].map(example_binding),
            [EXAMPLE_SMALL, EXAMPLE_MID, EXAMPLE_FRONTIER],
            "registering Opus 5.6 changes no default binding"
        );
        assert_eq!(EXAMPLE_FRONTIER.model, "claude-opus-5");
        for (family, agent, model) in [
            (Family::OpenAI, "claude-code", "claude-opus-5"),
            (Family::Google, "claude-code", "claude-opus-5"),
            (Family::Anthropic, "codex", "gpt-6-astra"),
        ] {
            assert_eq!(
                different_family_at(Tier::Frontier, family, everything)
                    .map(|picked| (picked.agent, picked.model)),
                Some((agent, model)),
                "the frontier partner of an {family} primary is the one it had before"
            );
        }
        assert_eq!(
            CATALOG
                .iter()
                .find(|e| e.agent == "claude-code" && e.tier == Tier::Frontier)
                .map(|e| e.model),
            Some("claude-opus-5"),
            "claude-code's first frontier entry, the repair ladder's pick, is still the default Opus"
        );
    }

    #[test]
    fn codex_frontier_models_are_appended_without_changing_the_default_partner() {
        for model in ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.3-astra"] {
            let found = lookup("codex", model).expect("the Codex model is catalogued");
            assert_eq!((found.tier, found.family), (Tier::Frontier, Family::OpenAI));
        }
        assert_eq!(
            known_models("codex"),
            [
                "gpt-6-astra",
                "gpt-5.6-sol",
                "gpt-6.2-sol",
                "gpt-6.2-astra",
                "gpt-6.3-astra",
            ]
        );
        assert_eq!(
            different_family_at(Tier::Frontier, Family::Anthropic, everything)
                .map(|picked| (picked.agent, picked.model)),
            Some(("codex", "gpt-6-astra"))
        );
        for (agent, model) in [
            ("codex", "gpt-6.2"),
            ("codex", "gpt-6-2-sol"),
            ("claude-code", "gpt-6.2-sol"),
            ("codex", "gpt-6.3"),
            ("codex", "gpt-6.3-astra-xhigh"),
            ("codex", "gpt-6.3-sol"),
            ("copilot", "gpt-6.3-astra"),
        ] {
            assert!(
                lookup(agent, model).is_none(),
                "{agent}/{model} must stay unknown"
            );
        }
    }

    #[test]
    fn antigravity_catalogs_gemini_4_and_hosted_claude_5_5_without_moving_default_picks() {
        assert_eq!(
            known_models("antigravity"),
            [
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
            ]
        );

        let antigravity_only = |agent: &str| agent == "antigravity";
        let pick = |tier, not_family, reachable: fn(&str) -> bool| {
            different_family_at(tier, not_family, reachable).map(|e| (e.agent, e.model))
        };
        for (model, tier) in [
            ("gemini-4-neon", Tier::Frontier),
            ("gemini-4-carbon", Tier::Mid),
            ("gemini-4-hydrogen", Tier::Small),
        ] {
            assert_eq!(
                lookup("antigravity", model).map(|e| (e.tier, e.family)),
                Some((tier, Family::Google)),
                "antigravity/{model} is filed under its own tier and family"
            );
            for family in [Family::Anthropic, Family::OpenAI] {
                assert_eq!(
                    pick(tier, family, antigravity_only),
                    Some(("antigravity", model)),
                    "the {tier} partner of a {family} primary when only antigravity is reachable"
                );
            }
        }
        for (model, tier) in [
            ("claude-opus-5-5", Tier::Frontier),
            ("claude-sonnet-5-5", Tier::Mid),
        ] {
            assert_eq!(
                lookup("antigravity", model).map(|e| (e.tier, e.family)),
                Some((tier, Family::Anthropic)),
                "antigravity/{model} is filed under its own tier and family"
            );
        }
        assert_eq!(
            pick(Tier::Frontier, Family::Google, antigravity_only),
            Some(("antigravity", "claude-opus-5-5")),
            "antigravity alone offers a google frontier primary hosted Opus 5.5"
        );
        assert_eq!(
            pick(Tier::Mid, Family::Google, antigravity_only),
            Some(("antigravity", "claude-sonnet-5-5")),
            "antigravity alone offers a google mid primary hosted Sonnet 5.5"
        );
        assert_eq!(
            pick(Tier::Small, Family::Google, antigravity_only),
            None,
            "antigravity alone offers a google primary no small partner"
        );

        for (agent, model) in [
            ("antigravity", "gemini-4-neon-xhigh"),
            ("antigravity", "gemini-4-neon-high"),
            ("antigravity", "gemini-4-carbon-high"),
            ("antigravity", "gemini-4-hydrogen-low"),
            ("claude-code", "gemini-4-neon"),
            ("antigravity", "claude-opus-5-5-low"),
            ("antigravity", "claude-opus-5-5-high"),
            ("antigravity", "claude-opus-5-5-xhigh"),
            ("antigravity", "claude-opus-5-5-max"),
            ("antigravity", "claude-sonnet-5-5-low"),
            ("antigravity", "claude-sonnet-5-5-high"),
            ("antigravity", "claude-sonnet-5-5-xhigh"),
            ("antigravity", "claude-opus-5.5"),
            ("antigravity", "claude-sonnet-5.5"),
            ("claude-code", "claude-sonnet-5-5"),
        ] {
            assert!(
                lookup(agent, model).is_none(),
                "{agent}/{model} must stay unknown"
            );
        }

        for (tier, model) in [
            (Tier::Small, "claude-haiku-4-5"),
            (Tier::Mid, "claude-sonnet-4-5"),
            (Tier::Frontier, "claude-opus-5"),
        ] {
            assert_eq!(
                pick(tier, Family::Google, everything),
                Some(("claude-code", model)),
                "a google primary crosses to a non-google {tier} model on the shipped build"
            );
        }

        for (tier, agent, model) in [
            (Tier::Small, "copilot", "gpt-5-mini"),
            (Tier::Mid, "copilot", "gemini-3.1-pro"),
            (Tier::Frontier, "codex", "gpt-6-astra"),
        ] {
            assert_eq!(
                pick(tier, Family::Anthropic, everything),
                Some((agent, model)),
                "the {tier} partner of an anthropic primary is the one it had before"
            );
        }
        assert_eq!(
            pick(Tier::Frontier, Family::OpenAI, everything),
            Some(("claude-code", "claude-opus-5")),
            "the frontier partner of an openai primary is still the default Opus"
        );
    }

    #[test]
    fn canonical_model_and_same_underlying_model_identify_models_across_adapters() {
        for (agent, model, expected) in [
            ("antigravity", "claude-opus-5-5", "claude-opus-5-5"),
            ("antigravity", "claude-sonnet-5-5", "claude-sonnet-5-5"),
            ("antigravity", "gemini-4-neon", "gemini-4-neon"),
            ("claude-code", "claude-opus-5-5", "claude-opus-5-5"),
            ("antigravity", "claude-opus-5-5-low", "claude-opus-5-5"),
            ("antigravity", "claude-opus-5-5-medium", "claude-opus-5-5"),
            ("antigravity", "claude-opus-5-5-high", "claude-opus-5-5"),
            ("antigravity", "claude-opus-5-5-xhigh", "claude-opus-5-5"),
            ("antigravity", "claude-opus-5-5-max", "claude-opus-5-5"),
            ("antigravity", "claude-sonnet-5-5-high", "claude-sonnet-5-5"),
            ("antigravity", "gemini-4-neon-xhigh", "gemini-4-neon"),
            (
                "claude-code",
                "claude-opus-5-5-high",
                "claude-opus-5-5-high",
            ),
            ("antigravity", "a-model-high", "a-model-high"),
            (
                "antigravity",
                "claude-opus-5-5-fast",
                "claude-opus-5-5-fast",
            ),
            ("antigravity", "neon", "neon"),
        ] {
            assert_eq!(
                canonical_model(agent, model),
                expected,
                "canonical_model({agent:?}, {model:?})"
            );
        }

        for (left, right) in [
            (
                ("antigravity", "claude-opus-5-5"),
                ("claude-code", "claude-opus-5-5"),
            ),
            (
                ("antigravity", "claude-opus-5-5-high"),
                ("claude-code", "claude-opus-5-5"),
            ),
            (
                ("antigravity", "claude-opus-5-5-high"),
                ("antigravity", "claude-opus-5-5"),
            ),
            (
                ("copilot", "claude-opus-5"),
                ("claude-code", "claude-opus-5"),
            ),
            (
                ("copilot", "claude-sonnet-5"),
                ("claude-code", "claude-sonnet-5"),
            ),
            (("", ""), ("", "")),
        ] {
            assert!(
                same_underlying_model(left.0, left.1, right.0, right.1),
                "expected same underlying model: {left:?} vs {right:?}"
            );
            assert!(
                same_underlying_model(right.0, right.1, left.0, left.1),
                "expected symmetric same underlying model: {right:?} vs {left:?}"
            );
        }

        for (left, right) in [
            (
                ("antigravity", "claude-sonnet-5-5"),
                ("claude-code", "claude-opus-5-5"),
            ),
            (
                ("antigravity", "claude-opus-5-5"),
                ("claude-code", "claude-opus-5"),
            ),
            (("claude-code", ""), ("antigravity", "")),
        ] {
            assert!(
                !same_underlying_model(left.0, left.1, right.0, right.1),
                "expected distinct underlying models: {left:?} vs {right:?}"
            );
            assert!(
                !same_underlying_model(right.0, right.1, left.0, left.1),
                "expected symmetric distinct underlying models: {right:?} vs {left:?}"
            );
        }
    }

    #[test]
    fn a_tier_with_no_reachable_other_family_resolves_to_nothing() {
        let claude_only = |agent: &str| agent == "claude-code";
        for tier in [Tier::Small, Tier::Mid, Tier::Frontier] {
            assert!(
                different_family_at(tier, Family::Anthropic, claude_only).is_none(),
                "{tier} should have no cross-family option without copilot"
            );
        }
    }

    #[test]
    fn every_entry_declares_a_family_consistent_with_its_name() {
        for e in CATALOG {
            let expected = if e.model.starts_with("claude-") {
                Family::Anthropic
            } else if e.model.starts_with("gpt-") {
                Family::OpenAI
            } else if e.model.starts_with("gemini-") {
                Family::Google
            } else {
                continue;
            };
            assert_eq!(
                e.family, expected,
                "{}/{} is filed under the wrong family",
                e.agent, e.model
            );
        }
    }
}
