#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{AgentReport, operator_keys, pool_for_agent};
use crate::agent::{AdapterSource, Caps, check_binding, codex};
use crate::ir::Effort;
use crate::{catalog, util};

/// What the agents answered.
pub(super) struct Discovered {
    pub(super) agents: Vec<AgentReport>,
    pub(super) warnings: Vec<String>,
    /// The first reason why the model list that Codex reported is short. `None` when it is full,
    /// when the probe failed, and when Codex was not asked.
    pub(super) short_codex_list: Option<String>,
}

pub(super) fn agent_reports<'a>(
    adapters: &dyn AdapterSource,
    ids: impl IntoIterator<Item = &'a str>,
    existing_text: Option<&str>,
) -> Discovered {
    let mut carried = existing_text.map(operator_keys).unwrap_or_default();

    let mut warnings = Vec::new();
    let mut agents: Vec<AgentReport> = Vec::new();
    let mut short_codex_list = None;
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let Some(adapter) = adapters.get(id) else {
            continue;
        };

        let runner = crate::runner::host::HostRunner::new();
        let probed = adapter.probe(&runner);
        // Judged by the probe alone: the list is as short when a later question to the CLI fails.
        let shortfall = match &probed {
            Ok(caps) if id == codex::ADAPTER_ID => codex_shortfall(caps),
            _ => None,
        };
        let discovered = probed.and_then(|caps| adapter.discover(&runner, &caps));

        let missing = discovered.as_ref().map_or_else(
            |_| Vec::new(),
            |discovery| catalog::missing_from(id, &discovery.models),
        );
        if !missing.is_empty() {
            let consequence = if id == codex::ADAPTER_ID {
                codex::UNLISTED_MODELS_ARE_REFUSED
            } else {
                "Cross-family review binds to catalogued names, so one this CLI rejects fails at \
                 runtime — upgrade upstroke or pin a model it lists."
            };
            warnings.push(format!(
                "{id} does not advertise catalogued model(s): {}. {consequence}",
                missing.join(", ")
            ));
        }
        if let Some(Shortfall { model, reason }) = shortfall {
            if !model.is_some_and(|model| missing.contains(&model)) {
                warnings.push(format!(
                    "the model list of {id} is short: {reason}. While it is, connect does not \
                     replace a pools file in which a saved Codex pool would change."
                ));
            }
            short_codex_list = Some(reason);
        }

        agents.push(match discovered {
            Ok(discovery) => {
                let mut pool = pool_for_agent(id, &discovery);
                if let Some(kept) = carried.remove(&pool.name) {
                    for problem in kept.apply(&mut pool) {
                        warnings.push(format!("pool `{}`: {problem}", pool.name));
                    }
                }
                AgentReport {
                    agent: id.to_owned(),
                    outcome: Ok(discovery),
                    pool: Some(pool),
                }
            }
            Err(error) => AgentReport {
                agent: id.to_owned(),
                outcome: Err(error.to_string()),
                pool: None,
            },
        });
    }
    Discovered {
        agents,
        warnings,
        short_codex_list,
    }
}

/// Why the model list that Codex reported is short.
struct Shortfall {
    /// The catalogued model the reason is about, or `None` when there is no list at all.
    model: Option<&'static str>,
    reason: String,
}

/// The first reason why `caps` does not show every catalogued Codex model as usable now at every
/// level, or `None` when it does.
fn codex_shortfall(caps: &Caps) -> Option<Shortfall> {
    let now = util::unix_seconds_now();
    catalog::known_models(codex::ADAPTER_ID)
        .into_iter()
        .flat_map(|model| Effort::ALL.map(|effort| (model, effort)))
        .find_map(|(model, effort)| {
            let reason = check_binding(codex::ADAPTER_ID, Some(caps), model, effort, now).err()?;
            Some(Shortfall {
                model: caps.models.is_some().then_some(model),
                reason,
            })
        })
}
