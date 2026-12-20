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
use crate::route::ResolvedChain;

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
