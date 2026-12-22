#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::render;
use crate::agent::Discovery;
use crate::capacity::{Pool, PoolKind, Source};

pub(super) fn has_codex_pool(text: &str) -> bool {
    let Ok(document) = toml::from_str::<toml::Table>(text) else {
        return false;
    };
    document
        .get("pools")
        .and_then(toml::Value::as_table)
        .is_some_and(|pools| {
            pools.iter().any(|(name, pool)| {
                pool.is_table()
                    && (name == "codex"
                        || pool.get("agent").and_then(toml::Value::as_str) == Some("codex"))
            })
        })
}

pub(super) fn settings_match(existing: &str, proposed: &str) -> bool {
    match (
        toml::from_str::<toml::Table>(existing),
        toml::from_str::<toml::Table>(proposed),
    ) {
        (Ok(existing), Ok(proposed)) => existing == proposed,
        (Err(_), _) | (_, Err(_)) => false,
    }
}

pub(super) fn stable_content(text: &str) -> Vec<&str> {
    text.lines()
        .enumerate()
        .filter(|(index, line)| *index != 0 || !line.starts_with(render::WRITTEN_BY))
        .map(|(_, line)| line)
        .collect()
}

pub(super) fn pool_for_agent(agent: &str, discovery: &Discovery) -> Pool {
    let kind = discovery.shape.unwrap_or(match agent {
        "copilot" => PoolKind::Credits,
        _ => PoolKind::SubscriptionWindow,
    });

    Pool::discovered(
        default_pool_name(agent),
        kind,
        agent,
        vec![Source::Signals, Source::SelfMetered],
    )
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct OperatorKeys {
    pub(super) agent: Option<String>,
    pub(super) profile: Option<String>,
    pub(super) monthly_allowance: Option<toml::Value>,
    pub(super) endpoint: Option<String>,
    pub(super) usage_provider: Option<String>,
    pub(super) usage_token_env: Option<String>,
    pub(super) usage_account: Option<String>,
    pub(super) mistyped: Vec<&'static str>,
}

impl OperatorKeys {
    fn read(pool: &toml::Table) -> Self {
        // The strings and raw allowance must outlive the parsed document until `apply`.
        let mut mistyped = Vec::new();
        let mut string = |key: &'static str| match pool.get(key) {
            Some(toml::Value::String(text)) => Some(text.clone()),
            Some(_) => {
                mistyped.push(key);
                None
            }
            None => None,
        };
        Self {
            agent: pool
                .get("agent")
                .and_then(toml::Value::as_str)
                .map(str::to_owned),
            profile: string("profile"),
            monthly_allowance: pool.get("monthly_allowance").cloned(),
            endpoint: string("endpoint"),
            usage_provider: string("usage_provider"),
            usage_token_env: string("usage_token_env"),
            usage_account: string("usage_account"),
            mistyped,
        }
    }

    pub(super) fn apply(self, pool: &mut Pool) -> Vec<String> {
        if let Some(agent) = self
            .agent
            .filter(|agent| !agent.is_empty() && *agent != pool.agent)
        {
            return vec![format!(
                "its operator settings belong to agent `{}` and were not carried",
                agent.escape_debug()
            )];
        }
        let mut problems: Vec<String> = self
            .mistyped
            .iter()
            .map(|key| format!("`{key}` must be a string; it was not carried"))
            .collect();
        match self.profile {
            Some(profile) if pool.agent == crate::agent::claude::ADAPTER_ID => {
                pool.profile = Some(profile);
            }
            Some(_) => problems.push(
                "profile is supported for Claude Code pools only; it was not carried".to_owned(),
            ),
            None => {}
        }
        if let Some(endpoint) = self.endpoint {
            pool.endpoint = Some(endpoint);
        }
        if let Some(value) = self.monthly_allowance {
            match allowance_of(&value) {
                Ok(allowance) => pool.monthly_allowance = allowance,
                Err(error) => problems.push(format!("{error}; using auto")),
            }
        }
        match crate::capacity::UsageSource::from_keys(
            self.usage_provider.as_deref(),
            self.usage_token_env.as_deref(),
            self.usage_account.as_deref(),
        ) {
            Ok(usage) => pool.usage = usage,
            Err(defect) => problems.push(format!(
                "{defect}; its `usage_provider`, `usage_token_env` and `usage_account` were not \
                 carried"
            )),
        }
        problems
    }

    fn any(&self) -> bool {
        self.profile.is_some()
            || self.monthly_allowance.is_some()
            || self.endpoint.is_some()
            || self.usage_provider.is_some()
            || self.usage_token_env.is_some()
            || self.usage_account.is_some()
            || !self.mistyped.is_empty()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("monthly_allowance must be a positive finite number or the string \"auto\"")]
struct InvalidAllowance;

fn allowance_of(value: &toml::Value) -> Result<crate::capacity::Allowance, InvalidAllowance> {
    match value {
        toml::Value::String(text) if text.trim().eq_ignore_ascii_case("auto") => {
            Ok(crate::capacity::Allowance::Auto)
        }
        toml::Value::Integer(units) if *units > 0 => {
            // A positive i64 stays positive and finite as f64, even when rounded.
            Ok(crate::capacity::Allowance::Units(*units as f64))
        }
        toml::Value::Float(units) if units.is_finite() && *units > 0.0 => {
            Ok(crate::capacity::Allowance::Units(*units))
        }
        _ => Err(InvalidAllowance),
    }
}

pub(super) fn operator_keys(text: &str) -> std::collections::BTreeMap<String, OperatorKeys> {
    let Ok(document) = toml::from_str::<toml::Table>(text) else {
        return std::collections::BTreeMap::new();
    };
    let Some(pools) = document.get("pools").and_then(toml::Value::as_table) else {
        return std::collections::BTreeMap::new();
    };
    // Only tables define pools. The map keeps their names after the document is dropped.
    pools
        .iter()
        .filter_map(|(name, pool)| Some((name.clone(), OperatorKeys::read(pool.as_table()?))))
        .filter(|(_, keys)| keys.any())
        .collect()
}

pub(super) fn default_pool_name(agent: &str) -> &str {
    agent
}
