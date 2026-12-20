#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use super::{AgentReport, has_codex_pool, operator_keys, pool_for_agent};
use crate::agent::AdapterSource;
use crate::error::UpstrokeError;

pub(super) fn agent_reports<'a>(
    adapters: &dyn AdapterSource,
    ids: impl IntoIterator<Item = &'a str>,
    path: &Path,
    existing_text: Option<&str>,
) -> Result<(Vec<AgentReport>, Vec<String>), UpstrokeError> {
    let mut carried = existing_text.map(operator_keys).unwrap_or_default();

    let mut warnings = Vec::new();
    let mut agents: Vec<AgentReport> = Vec::new();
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
        let discovered = adapter
            .probe(&runner)
            .and_then(|caps| adapter.discover(&runner, &caps));
        match discovered {
            Ok(discovery) => {
                let missing = crate::catalog::missing_from(id, &discovery.models);
                if !missing.is_empty() {
                    warnings.push(format!(
                        "{id} does not advertise catalogued model(s): {}. Cross-family review \
                         binds to catalogued names, so one this CLI rejects fails at runtime — \
                         upgrade upstroke or pin a model it lists.",
                        missing.join(", ")
                    ));
                }
                let mut pool = pool_for_agent(id, &discovery);
                if let Some(kept) = carried.remove(&pool.name) {
                    for problem in kept.apply(&mut pool) {
                        warnings.push(format!("pool `{}`: {problem}", pool.name));
                    }
                }
                agents.push(AgentReport {
                    agent: id.to_owned(),
                    outcome: Ok(discovery),
                    pool: Some(pool),
                });
            }
            Err(error) => {
                if matches!(error, UpstrokeError::CodexRosterUpgrade { .. })
                    && existing_text.is_some_and(has_codex_pool)
                {
                    return Err(UpstrokeError::Refused {
                        message: format!(
                            "cannot rediscover the saved Codex pool: {error}. {} was left \
                             unchanged, including its operator settings; --force does not \
                             override this roster upgrade refusal",
                            path.display()
                        ),
                    });
                }
                agents.push(AgentReport {
                    agent: id.to_owned(),
                    outcome: Err(error.to_string()),
                    pool: None,
                });
            }
        }
    }
    Ok((agents, warnings))
}
