#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use crate::ir::Tier;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawRepoConfig {
    pub(in crate::config) routing: Option<RawRouting>,
    pub(in crate::config) pins: Option<Vec<RawPin>>,

    pub(in crate::config) gates: Option<toml::Value>,
    pub(in crate::config) engine: Option<toml::Value>,
    pub(in crate::config) interaction: Option<toml::Value>,
    pub(in crate::config) budgets: Option<toml::Value>,
    pub(in crate::config) runner: Option<toml::Value>,
    pub(in crate::config) capacity: Option<toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(in crate::config) struct RawRunner {
    pub(in crate::config) kind: Option<String>,

    pub(in crate::config) image: Option<String>,

    pub(in crate::config) credential_volumes: Option<BTreeMap<String, String>>,

    pub(in crate::config) mounts: Option<Vec<RawRunnerMount>>,

    #[serde(flatten)]
    pub(in crate::config) unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawRunnerMount {
    pub(in crate::config) source: PathBuf,
    pub(in crate::config) target: String,
    pub(in crate::config) read_only: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(in crate::config) struct RawGate {
    pub(in crate::config) name: Option<String>,

    pub(in crate::config) cmd: Option<String>,
    pub(in crate::config) timeout_secs: Option<u64>,

    #[serde(flatten)]
    pub(in crate::config) unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(in crate::config) struct RawEngine {
    pub(in crate::config) shell: Option<String>,
    pub(in crate::config) on_task_failure: Option<String>,

    pub(in crate::config) max_parallel: Option<u32>,

    pub(in crate::config) max_merge_repairs: Option<u32>,

    pub(in crate::config) max_per_agent: Option<u32>,
    pub(in crate::config) max_per_pool: Option<u32>,

    #[serde(flatten)]
    pub(in crate::config) unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawInteraction {
    pub(in crate::config) mode: Option<String>,
    pub(in crate::config) notify: Option<Vec<String>>,

    pub(in crate::config) wait_on_block_secs: Option<u64>,

    pub(in crate::config) ask_before: Option<toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(in crate::config) struct RawRouting {
    pub(in crate::config) strategy: Option<RawStrategy>,
    pub(in crate::config) overrides: Option<Vec<RawOverride>>,

    pub(in crate::config) effort: Option<toml::Value>,

    #[serde(flatten)]
    pub(in crate::config) kinds: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawRoleEffort {
    pub(in crate::config) implementation: Option<String>,
    pub(in crate::config) review: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawStrategy {
    pub(in crate::config) mode: Option<String>,
    pub(in crate::config) spend_down_after: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawOverride {
    pub(in crate::config) paths: Vec<String>,

    pub(in crate::config) start_at: Option<Tier>,
    pub(in crate::config) second_opinion: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawPin {
    pub(in crate::config) tier: Tier,
    pub(in crate::config) agent: String,
    pub(in crate::config) model: String,

    pub(in crate::config) effort: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::config) struct RawKindRouting {
    pub(in crate::config) chain: Option<Vec<Tier>>,
    pub(in crate::config) tier: Option<Tier>,
    pub(in crate::config) attempts_per: Option<u32>,

    pub(in crate::config) timeout_secs: Option<u64>,

    pub(in crate::config) enabled: Option<bool>,

    pub(in crate::config) cross_family: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(in crate::config) struct RawPools {
    pub(in crate::config) pools: Option<BTreeMap<String, toml::Spanned<toml::Value>>>,
}

#[derive(Debug, Default, Deserialize)]
pub(in crate::config) struct RawPool {
    pub(in crate::config) kind: Option<String>,
    pub(in crate::config) agent: Option<String>,
    pub(in crate::config) window: Option<String>,
    pub(in crate::config) weekly: Option<bool>,
    pub(in crate::config) sources: Option<Vec<String>>,
    pub(in crate::config) safety_margin: Option<f64>,
    pub(in crate::config) reserve: Option<f64>,
    pub(in crate::config) monthly_allowance: Option<toml::Value>,
    pub(in crate::config) endpoint: Option<String>,

    pub(in crate::config) profile: Option<String>,

    pub(in crate::config) usage_provider: Option<String>,
    pub(in crate::config) usage_token_env: Option<String>,
    pub(in crate::config) usage_account: Option<String>,

    #[serde(flatten)]
    pub(in crate::config) unknown: BTreeMap<String, toml::Value>,
}
