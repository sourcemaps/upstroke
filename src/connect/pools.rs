#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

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

/// Whether `proposed` holds every Codex table of `existing` under the same name and with the same
/// bytes, as [`table_bytes`] takes them.
///
/// Where one cannot tell, the answer is `false`: when `existing` is not valid TOML, when its
/// `pools` or an entry there is not a table, and when a Codex table has no bytes of its own.
pub(super) fn codex_tables_kept(existing: &str, proposed: &str) -> bool {
    let Ok(document) = toml::from_str::<toml::Table>(existing) else {
        return false;
    };
    let pools = match document.get("pools") {
        None => return true,
        Some(toml::Value::Table(pools)) if pools.values().all(toml::Value::is_table) => pools,
        Some(_) => return false,
    };
    if !has_codex_pool(existing) {
        return true;
    }
    let (saved, renewed) = (pool_tables(existing), pool_tables(proposed));
    pools
        .iter()
        .filter(|(name, pool)| {
            *name == "codex" || pool.get("agent").and_then(toml::Value::as_str) == Some("codex")
        })
        .all(|(name, _)| {
            saved
                .get(name)
                .is_some_and(|bytes| renewed.get(name) == Some(bytes))
        })
}

#[derive(Deserialize)]
struct SpannedPools {
    #[serde(default)]
    pools: BTreeMap<String, SpannedPool>,
}

/// A pool with its place in the text, or `None` for one without a place of its own: a pool that is
/// written in dotted keys, or that only a table inside it names.
struct SpannedPool(Option<toml::Spanned<toml::Value>>);

impl<'de> Deserialize<'de> for SpannedPool {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // One pool without a place must not hide the places of the others.
        Ok(Self(toml::Spanned::deserialize(deserializer).ok()))
    }
}

/// The bytes of each pool of `text` that has bytes of its own, by the pool's name.
fn pool_tables(text: &str) -> BTreeMap<String, &str> {
    let Ok(document) = toml::from_str::<SpannedPools>(text) else {
        return BTreeMap::new();
    };
    document
        .pools
        .into_iter()
        .filter_map(|(name, SpannedPool(pool))| {
            let bytes = table_bytes(text, &name, pool?)?;
            Some((name, bytes))
        })
        .collect()
}

/// The bytes of the pool `name` in `text`: from the beginning of the line with its header to the
/// end of the line with its last value, and on through the comment lines that follow directly.
///
/// `None` when these bytes do not parse by themselves to exactly this pool with exactly its
/// settings, as for an inline table or for a pool with a table of its own further down.
fn table_bytes<'text>(
    text: &'text str,
    name: &str,
    pool: toml::Spanned<toml::Value>,
) -> Option<&'text str> {
    let span = pool.span();
    let start = text
        .get(..span.start)?
        .rfind('\n')
        .map_or(0, |newline| newline + 1);
    let mut lines = text.get(span.end..)?.split_inclusive('\n');
    let last_value_line = lines.next().map_or(0, str::len);
    let comment_lines: usize = lines
        .take_while(|line| line.trim_start().starts_with('#'))
        .map(str::len)
        .sum();
    let bytes = text.get(start..span.end + last_value_line + comment_lines)?;

    let pools = toml::Table::from_iter([(name.to_owned(), pool.into_inner())]);
    let alone = toml::Table::from_iter([("pools".to_owned(), toml::Value::Table(pools))]);
    (toml::from_str::<toml::Table>(bytes).ok()? == alone).then_some(bytes)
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
