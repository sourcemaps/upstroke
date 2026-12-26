#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use crate::agent;
use crate::config::{self, Config};
use crate::error::UpstrokeError;
use crate::ir::Plan;
use crate::route::{self, ResolvedChain};

use super::{ValidateOptions, builtin_adapter, graph};

pub(super) fn validate_and_resolve(
    plan: &Plan,
    config: &Config,
    opts: &ValidateOptions,
    warnings: &mut Vec<String>,
) -> Result<Vec<ResolvedChain>, UpstrokeError> {
    graph::check_graph(plan, warnings)?;
    let default_config_path = opts.config_root.join("upstroke.toml");
    let config_path = opts.config_path.as_deref().unwrap_or(&default_config_path);
    check_pin_adapters(&config.pins, builtin_adapter, config_path)?;
    let chains: Vec<ResolvedChain> = plan
        .tasks
        .iter()
        .map(|t| route::resolve(t, config))
        .collect();
    let fresh = matches!(
        opts.engine_limits,
        config::EngineLimits::Fresh | config::EngineLimits::Topology
    );
    if fresh {
        check_worker_efforts(plan, &chains, config)?;
    }
    if opts.engine_limits == config::EngineLimits::Topology {
        check_worker_artifacts(plan, &chains)?;
    }
    Ok(chains)
}

fn adapter_list() -> String {
    agent::ADAPTERS
        .iter()
        .map(|a| a.id())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn check_pin_adapters(
    pins: &[config::Pin],
    has_adapter: impl Fn(&str) -> bool,
    config_path: &Path,
) -> Result<(), UpstrokeError> {
    for pin in pins {
        if !has_adapter(&pin.agent) {
            return Err(UpstrokeError::Config {
                path: config_path.to_path_buf(),
                message: format!(
                    "pin for tier `{}` names agent `{}`, which has no adapter in this build \
                     (available: {})",
                    pin.tier,
                    pin.agent,
                    adapter_list()
                ),
            });
        }
    }
    Ok(())
}

pub(super) fn check_worker_efforts(
    plan: &Plan,
    chains: &[ResolvedChain],
    config: &Config,
) -> Result<(), UpstrokeError> {
    for (task, chain) in plan.tasks.iter().zip(chains) {
        for rung in &chain.rungs {
            if rung.binding.agent != agent::antigravity::ADAPTER_ID {
                continue;
            }
            let model = &rung.binding.model;
            let effort = config.implementation_effort(rung.tier);
            agent::antigravity::validate_effort(model, Some(effort)).map_err(|refusal| {
                UpstrokeError::Refused {
                    message: format!(
                        "task `{}` cannot run at tier `{}`: {refusal}",
                        task.id, rung.tier
                    ),
                }
            })?;
        }
    }
    Ok(())
}

/// The engine has an output artifact written under the run's `.upstroke` folder, which is outside
/// a schema-4 run's checkouts, where the settings of an Antigravity worker deny every write of its
/// file tools: each attempt would be paid for and fail.
fn check_worker_artifacts(plan: &Plan, chains: &[ResolvedChain]) -> Result<(), UpstrokeError> {
    for (task, chain) in plan.tasks.iter().zip(chains) {
        let Some(artifact) = task.artifacts_out.first() else {
            continue;
        };
        for rung in &chain.rungs {
            if rung.binding.agent == agent::antigravity::ADAPTER_ID {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "task `{}` cannot run at tier `{}`: it must write the output artifact \
                         `{artifact}` outside the checkout, where an Antigravity worker's file \
                         tools cannot write. Pin another agent for that tier (`[[pins]]`), or \
                         take the artifact out of the plan: remove `out=` and, for a design \
                         task, set another `kind`, because the first design task of a plan that \
                         declares no artifact gets `conventions-brief`.",
                        task.id, rung.tier
                    ),
                });
            }
        }
    }
    Ok(())
}
