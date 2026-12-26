#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use globset::{Glob, GlobSetBuilder};

use super::load::{Keys, Warnings};
use super::parse::{
    parse_budgets, parse_capacity, parse_engine, parse_gates, parse_interaction, parse_role_effort,
    read_runner, refuse_legacy_container_selection,
};
use super::raw::{RawKindRouting, RawRepoConfig, RawRoleEffort};
use super::read::{bounded_name, toml_error_message};
use super::types::{
    CompiledOverride, Config, DEFAULT_ATTEMPTS_PER, DEFAULT_REVIEW_PASS_TIMEOUT, EngineLimits,
    KindChain, Pin, RunnerSelection, SecondOpinion, Strategy, StrategyMode,
};
use super::{default_chain, note_interpretation};
use crate::catalog;
use crate::error::UpstrokeError;
use crate::ir::{Effort, TaskKind, Tier};

pub(in crate::config) fn interpret(
    raw: RawRepoConfig,
    repo_path: PathBuf,
    limits: EngineLimits,
    warnings: &mut Warnings<'_>,
) -> Result<Config, UpstrokeError> {
    note_interpretation();
    let mut chains: BTreeMap<TaskKind, KindChain> = TaskKind::ALL
        .iter()
        .map(|k| {
            (
                *k,
                KindChain {
                    chain: default_chain(*k),
                    attempts_per: DEFAULT_ATTEMPTS_PER,
                    from_config: false,
                },
            )
        })
        .collect();
    let mut overrides = Vec::new();
    let mut review_tier: Option<Tier> = None;
    let mut review_enabled = true;
    let mut review_cross_family = true;
    let mut review_pass_timeout = DEFAULT_REVIEW_PASS_TIMEOUT;
    let mut implementation_effort_override = None;
    let mut review_effort_override = None;
    let mut strategy = Strategy {
        mode: StrategyMode::Conserve,
        spend_down_after: None,
        from_config: false,
    };

    if let Some(routing) = raw.routing {
        if let Some(value) = routing.effort {
            let policy: RawRoleEffort = match value.try_into() {
                Ok(policy) => policy,
                Err(e) => {
                    let e = toml_error_message(&e, None);
                    return Err(UpstrokeError::Config {
                        path: repo_path,
                        message: format!(
                            "[routing.effort]: {e} (expected optional `implementation` and `review` effort strings)"
                        ),
                    });
                }
            };
            implementation_effort_override = parse_role_effort(
                policy.implementation.as_deref(),
                "implementation",
                &repo_path,
            )?;
            review_effort_override =
                parse_role_effort(policy.review.as_deref(), "review", &repo_path)?;
        }
        for (key, value) in routing.kinds {
            let Some(kind) = TaskKind::parse(&key) else {
                if key == "review" {
                    let rr: RawKindRouting = match value.try_into() {
                        Ok(rr) => rr,
                        Err(e) => {
                            let e = toml_error_message(&e, None);
                            return Err(UpstrokeError::Config {
                                path: repo_path,
                                message: format!(
                                    "routing entry `review`: {e} (expected `tier`, `timeout_secs`, \
                             `cross_family = false` to drop the opportunistic other-family \
                             alternative reviewer (explicit second opinions are unaffected), or \
                             `enabled = false` to run without review)"
                                ),
                            });
                        }
                    };
                    if rr.attempts_per.is_some() {
                        return Err(UpstrokeError::Config {
                            path: repo_path,
                            message:
                                "[routing] `review`: attempts_per applies only to task-kind roles"
                                    .to_owned(),
                        });
                    }
                    review_enabled = rr.enabled.unwrap_or(true);
                    review_cross_family = rr.cross_family.unwrap_or(true);
                    review_tier = rr
                        .tier
                        .or_else(|| rr.chain.and_then(|c| c.first().copied()));
                    if rr.timeout_secs == Some(0) {
                        return Err(UpstrokeError::Config {
                            path: repo_path,
                            message: "[routing] `review`: timeout_secs must be at least 1; omit it for the default of 5400 seconds".to_owned(),
                        });
                    }
                    review_pass_timeout = rr
                        .timeout_secs
                        .map(Duration::from_secs)
                        .unwrap_or(DEFAULT_REVIEW_PASS_TIMEOUT);
                    continue;
                }
                let unknown = |name: &str| {
                    format!(
                        "unknown routing kind `{}` in {} (ignored)",
                        name,
                        repo_path.display()
                    )
                };
                let shown = bounded_name(&key);
                warnings.warn(
                    unknown(&shown),
                    format_args!("unknown routing kind `{shown}` in "),
                    Keys::Kind(key),
                );
                continue;
            };
            let kr: RawKindRouting = match value.try_into() {
                Ok(kr) => kr,
                Err(e) => {
                    let e = toml_error_message(&e, None);
                    return Err(UpstrokeError::Config {
                        path: repo_path,
                        message: format!("routing entry `{key}`: {e}"),
                    });
                }
            };
            if kr.attempts_per == Some(0) {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "[routing] `{key}`: attempts_per must be at least 1 — omit it for the \
                         default of {DEFAULT_ATTEMPTS_PER}"
                    ),
                });
            }
            if kr.timeout_secs.is_some() {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "[routing] `{key}`: timeout_secs applies only to the `review` role"
                    ),
                });
            }
            if kr.enabled.is_some() {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "[routing] `{key}`: enabled applies only to the `review` role"
                    ),
                });
            }
            if kr.cross_family.is_some() {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "[routing] `{key}`: cross_family applies only to the `review` role"
                    ),
                });
            }
            let chain = match (kr.chain, kr.tier) {
                (Some(chain), _) if !chain.is_empty() => chain,
                (_, Some(tier)) => vec![tier],
                _ => default_chain(kind),
            };
            chains.insert(
                kind,
                KindChain {
                    chain,
                    attempts_per: kr.attempts_per.unwrap_or(DEFAULT_ATTEMPTS_PER),
                    from_config: true,
                },
            );
        }
        for (index, ov) in routing
            .overrides
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let n = index + 1;

            let second_opinion = match ov.second_opinion.as_deref() {
                None => None,
                Some(raw) => match SecondOpinion::parse(raw) {
                    Some(parsed) => Some(parsed),
                    None => {
                        return Err(UpstrokeError::Config {
                            path: repo_path,
                            message: format!(
                                "[[routing.overrides]] entry {n}: `second_opinion = \"{raw}\"` is not \
                         recognized (accepted: {})",
                                SecondOpinion::ACCEPTED.join(", ")
                            ),
                        });
                    }
                },
            };

            if ov.start_at.is_none() && second_opinion.is_none() {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "[[routing.overrides]] entry {n} has neither `start_at` nor \
                         `second_opinion`, so it would have no effect — give it a tier floor, a \
                         second opinion, or remove it"
                    ),
                });
            }
            let mut builder = GlobSetBuilder::new();
            for pattern in &ov.paths {
                let glob = match Glob::new(pattern) {
                    Ok(glob) => glob,
                    Err(e) => {
                        return Err(UpstrokeError::Config {
                            path: repo_path,
                            message: format!(
                                "invalid glob `{pattern}` in [[routing.overrides]]: {e}"
                            ),
                        });
                    }
                };
                builder.add(glob);
            }
            let globs = match builder.build() {
                Ok(globs) => globs,
                Err(e) => {
                    return Err(UpstrokeError::Config {
                        path: repo_path,
                        message: format!("building glob set for [[routing.overrides]]: {e}"),
                    });
                }
            };
            overrides.push(CompiledOverride {
                raw_paths: ov.paths,
                start_at: ov.start_at,
                second_opinion,
                globs,
            });
        }
        if let Some(s) = routing.strategy {
            let mode = s
                .mode
                .as_deref()
                .map_or(StrategyMode::Conserve, StrategyMode::parse);
            if !mode.is_known() {
                warnings.warn(
                    format!(
                        "unknown routing strategy mode `{mode}` in {} (echoed, never acted on in \
                         validate)",
                        repo_path.display()
                    ),
                    format_args!("unknown routing strategy mode `{mode}` in "),
                    Keys::None,
                );
            }
            strategy = Strategy {
                mode,
                spend_down_after: s.spend_down_after,
                from_config: true,
            };
        }
    }

    let mut pins: Vec<Pin> = Vec::new();
    for pin in raw.pins.unwrap_or_default() {
        if catalog::lookup(&pin.agent, &pin.model).is_none() {
            let known = catalog::known_models(&pin.agent);
            let known = if known.is_empty() {
                format!("none (unknown agent `{}`)", pin.agent)
            } else {
                known.join(", ")
            };
            return Err(UpstrokeError::UnknownPinnedModel {
                agent: pin.agent,
                model: pin.model,
                known,
            });
        }
        if pins.iter().any(|p: &Pin| p.tier == pin.tier) {
            warnings.warn(
                format!(
                    "duplicate pin for tier `{}` in {} (first pin wins)",
                    pin.tier,
                    repo_path.display()
                ),
                format_args!("duplicate pin for tier `{}` in ", pin.tier),
                Keys::None,
            );
            continue;
        }

        let effort = match pin.effort.as_deref().map(Effort::parse) {
            Some(None) => {
                return Err(UpstrokeError::Config {
                    path: repo_path,
                    message: format!(
                        "pin for tier `{}` sets effort `{}`, which is not one of: {}",
                        pin.tier,
                        pin.effort.unwrap_or_default(),
                        Effort::KNOWN
                    ),
                });
            }
            Some(effort) => effort,
            None => None,
        };
        pins.push(Pin {
            tier: pin.tier,
            agent: pin.agent,
            model: pin.model,
            effort,
        });
    }

    let gates = parse_gates(raw.gates, &repo_path, limits, warnings)?;
    let runner = parse_runner(raw.runner, &repo_path, limits)?;
    let engine = parse_engine(raw.engine, &repo_path, limits, warnings)?;
    let interaction = parse_interaction(raw.interaction, &repo_path)?;
    let budgets = parse_budgets(raw.budgets, &repo_path)?;
    let capacity_scope = parse_capacity(raw.capacity, &repo_path)?;

    Ok(Config {
        chains,
        overrides,
        pins,
        strategy,
        pools: Vec::new(),
        budgets,
        ask_before: interaction.ask_before,
        gates,
        shell: engine.shell,
        review_tier,
        review_enabled,
        review_cross_family,
        review_pass_timeout,
        implementation_effort_override,
        review_effort_override,
        on_task_failure: engine.on_task_failure,
        max_parallel: engine.max_parallel,
        max_merge_repairs: engine.max_merge_repairs,
        max_per_agent: engine.max_per_agent,
        max_per_pool: engine.max_per_pool,
        explicit_max_per_agent: engine.explicit_max_per_agent,
        explicit_max_per_pool: engine.explicit_max_per_pool,
        interaction_mode: interaction.mode,
        notify: interaction.notify,
        wait_on_block: interaction.wait_on_block,
        runner,
        capacity_scope,
        machine_dir: None,
        machine_settings: None,
    })
}

fn parse_runner(
    raw: Option<toml::Value>,
    repo_path: &Path,
    limits: EngineLimits,
) -> Result<RunnerSelection, UpstrokeError> {
    let selection = read_runner(raw, repo_path)?;
    refuse_legacy_container_selection(&selection, repo_path, limits)?;
    Ok(selection)
}
