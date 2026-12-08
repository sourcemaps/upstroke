//! Extended notes: `docs/internals/config.md`

// LEGACY-EFFECT: this module is in the **frozen legacy section** of
// `effects/allowlist.toml`, which carries its justification and the condition

#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::Deserialize;

use crate::capacity::{self, Allowance, Pool, PoolKind, Source};
use crate::catalog;
use crate::error::UpstrokeError;
use crate::gates::ShellKind;
use crate::interaction::InteractionMode;
use crate::ir::{Effort, ResolvedEffortPolicy, TaskKind, Tier};
use crate::topology::events::RunnerKind;
use crate::util;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepoConfig {
    routing: Option<RawRouting>,
    pins: Option<Vec<RawPin>>,

    gates: Option<toml::Value>,
    engine: Option<toml::Value>,
    interaction: Option<toml::Value>,
    budgets: Option<toml::Value>,
    runner: Option<toml::Value>,
    capacity: Option<toml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawRunner {
    kind: Option<String>,

    image: Option<String>,

    credential_volumes: Option<BTreeMap<String, String>>,

    mounts: Option<Vec<RawRunnerMount>>,

    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRunnerMount {
    source: PathBuf,
    target: String,
    read_only: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RawGate {
    name: Option<String>,

    cmd: Option<String>,
    timeout_secs: Option<u64>,

    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawEngine {
    shell: Option<String>,
    on_task_failure: Option<String>,

    max_parallel: Option<u32>,

    max_merge_repairs: Option<u32>,

    max_per_agent: Option<u32>,
    max_per_pool: Option<u32>,

    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInteraction {
    mode: Option<String>,
    notify: Option<Vec<String>>,

    wait_on_block_secs: Option<u64>,

    ask_before: Option<toml::Value>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskBefore {
    pub frontier_escalation_over_usd: Option<f64>,
}

impl AskBefore {
    const ACCEPTED: [&'static str; 1] = ["frontier_escalation_over_usd"];
}

#[derive(Debug, Deserialize)]
struct RawRouting {
    strategy: Option<RawStrategy>,
    overrides: Option<Vec<RawOverride>>,

    effort: Option<toml::Value>,

    #[serde(flatten)]
    kinds: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoleEffort {
    implementation: Option<String>,
    review: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStrategy {
    mode: Option<String>,
    spend_down_after: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOverride {
    paths: Vec<String>,

    start_at: Option<Tier>,
    second_opinion: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPin {
    tier: Tier,
    agent: String,
    model: String,

    effort: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKindRouting {
    chain: Option<Vec<Tier>>,
    tier: Option<Tier>,
    attempts_per: Option<u32>,

    timeout_secs: Option<u64>,

    enabled: Option<bool>,

    cross_family: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct RawPools {
    pools: Option<BTreeMap<String, toml::Spanned<toml::Value>>>,
}

#[derive(Debug, Default, Deserialize)]
struct RawPool {
    kind: Option<String>,
    agent: Option<String>,
    window: Option<String>,
    weekly: Option<bool>,
    sources: Option<Vec<String>>,
    safety_margin: Option<f64>,
    reserve: Option<f64>,
    monthly_allowance: Option<toml::Value>,
    endpoint: Option<String>,

    profile: Option<String>,

    usage_provider: Option<String>,
    usage_token_env: Option<String>,
    usage_account: Option<String>,

    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    pub run_usd: Option<f64>,
    pub task_usd: Option<f64>,
}

impl Budgets {
    pub fn any(self) -> bool {
        self.run_usd.is_some() || self.task_usd.is_some()
    }
}

pub fn check_budget(name: &str, limit: f64) -> Result<(), String> {
    if !limit.is_finite() || limit <= 0.0 {
        return Err(format!(
            "`{name} = {limit}` is not a spendable ceiling — omit it for unlimited, or give it a \
             positive number of dollars"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct KindChain {
    pub chain: Vec<Tier>,
    pub attempts_per: u32,
    pub from_config: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondOpinion {
    DifferentVendor,
}

impl SecondOpinion {
    const ACCEPTED: [&'static str; 1] = ["different-vendor"];

    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "different-vendor" => Some(Self::DifferentVendor),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct CompiledOverride {
    pub raw_paths: Vec<String>,

    pub start_at: Option<Tier>,
    pub second_opinion: Option<SecondOpinion>,
    pub globs: GlobSet,
}

#[derive(Debug, Clone)]
pub struct Strategy {
    pub mode: String,
    pub spend_down_after: Option<f64>,
    pub from_config: bool,
}

#[derive(Debug, Clone)]
pub struct Pin {
    pub tier: Tier,
    pub agent: String,
    pub model: String,
    pub effort: Option<Effort>,
}

#[derive(Debug, Clone)]
pub struct GateConfig {
    pub name: String,
    pub cmd: String,
    pub timeout: Duration,
}

pub const DEFAULT_GATE_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnTaskFailure {
    Halt,
    Continue,
}

impl OnTaskFailure {
    fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "halt" => Some(Self::Halt),
            "continue" => Some(Self::Continue),
            _ => None,
        }
    }
}

pub const DEFAULT_MAX_PARALLEL: u32 = 1;

pub const DEFAULT_MAX_MERGE_REPAIRS: u32 = 2;

pub const LAST_SEQUENTIAL_SCHEMA: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineLimits {
    Fresh,

    Topology,

    TopologyResume,

    SequentialResume,

    SequentialResumeWithRecordedGates,
}

impl EngineLimits {
    #[must_use]
    pub fn for_resume(effective_schema: u32, gates_recorded: bool) -> Self {
        if effective_schema > LAST_SEQUENTIAL_SCHEMA {
            Self::TopologyResume
        } else if gates_recorded {
            Self::SequentialResumeWithRecordedGates
        } else {
            Self::SequentialResume
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerMount {
    pub source: PathBuf,

    pub target: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerSelection {
    pub kind: RunnerKind,

    pub image: Option<String>,

    pub credential_volumes: BTreeMap<String, String>,

    pub mounts: Vec<RunnerMount>,

    pub from_config: bool,
}

impl RunnerSelection {
    #[must_use]
    pub fn host_default() -> Self {
        Self {
            kind: RunnerKind::Host,
            image: None,
            credential_volumes: BTreeMap::new(),
            mounts: Vec::new(),
            from_config: false,
        }
    }
}

#[derive(Debug)]
pub struct Config {
    pub chains: BTreeMap<TaskKind, KindChain>,
    pub overrides: Vec<CompiledOverride>,
    pub pins: Vec<Pin>,
    pub strategy: Strategy,

    pub pools: Vec<Pool>,

    pub budgets: Budgets,

    pub ask_before: AskBefore,

    pub gates: Option<Vec<GateConfig>>,
    pub shell: ShellKind,

    pub review_tier: Option<Tier>,

    pub review_enabled: bool,

    pub review_cross_family: bool,

    pub review_pass_timeout: Duration,

    implementation_effort_override: Option<Effort>,
    review_effort_override: Option<Effort>,

    pub on_task_failure: OnTaskFailure,

    pub max_parallel: u32,

    pub max_merge_repairs: u32,

    pub max_per_agent: u32,

    pub max_per_pool: u32,

    pub explicit_max_per_agent: Option<u32>,

    pub explicit_max_per_pool: Option<u32>,

    pub interaction_mode: InteractionMode,

    pub notify: Vec<String>,

    pub wait_on_block: Duration,

    pub runner: RunnerSelection,

    pub capacity_scope: capacity::Scope,

    pub machine_dir: Option<PathBuf>,

    pub machine_settings: Option<PathBuf>,
}

struct EngineSettings {
    shell: ShellKind,
    on_task_failure: OnTaskFailure,
    max_parallel: u32,
    max_merge_repairs: u32,
    max_per_agent: u32,
    max_per_pool: u32,
    explicit_max_per_agent: Option<u32>,
    explicit_max_per_pool: Option<u32>,
}

struct InteractionSettings {
    mode: InteractionMode,
    notify: Vec<String>,
    wait_on_block: Duration,
    ask_before: AskBefore,
}

pub const DEFAULT_WAIT_ON_BLOCK: Duration = Duration::from_secs(30 * 60);

impl Config {
    pub fn chain_for(&self, kind: TaskKind) -> KindChain {
        self.chains
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| KindChain {
                chain: default_chain(kind),
                attempts_per: DEFAULT_ATTEMPTS_PER,
                from_config: false,
            })
    }

    pub fn effort_for(&self, tier: Tier) -> Effort {
        self.pins
            .iter()
            .find(|pin| pin.tier == tier)
            .and_then(|pin| pin.effort)
            .unwrap_or_else(|| Effort::for_tier(tier))
    }

    pub fn implementation_effort(&self, tier: Tier) -> Effort {
        self.implementation_effort_override
            .unwrap_or_else(|| self.effort_for(tier))
    }

    pub fn review_effort(&self) -> Effort {
        self.review_effort_override
            .unwrap_or_else(|| self.effort_for(self.review_tier.unwrap_or(Tier::Frontier)))
    }

    pub fn resolved_effort_policy(&self) -> ResolvedEffortPolicy {
        ResolvedEffortPolicy {
            small: self.implementation_effort(Tier::Small),
            mid: self.implementation_effort(Tier::Mid),
            frontier: self.implementation_effort(Tier::Frontier),
            review: self.review_effort(),
        }
    }
}

pub const DEFAULT_ATTEMPTS_PER: u32 = 2;

pub const DEFAULT_REVIEW_PASS_TIMEOUT: Duration = Duration::from_secs(90 * 60);

pub fn default_chain(kind: TaskKind) -> Vec<Tier> {
    match kind {
        TaskKind::Design => vec![Tier::Frontier],
        TaskKind::Implement | TaskKind::Refactor => vec![Tier::Mid, Tier::Frontier],
        TaskKind::Fix | TaskKind::Test => vec![Tier::Small, Tier::Mid, Tier::Frontier],
        TaskKind::Docs | TaskKind::Chore => vec![Tier::Small, Tier::Mid],
    }
}

pub fn load(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_limits(
        repo_config,
        discover_in,
        pools_file,
        EngineLimits::Topology,
        warnings,
    )
}

pub fn load_for_report(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    let captured = CapturedConfig::capture(repo_config, discover_in, pools_file);
    let has_adapter = |agent: &str| crate::agent::by_id(agent).is_some();
    let mut full_warnings = Vec::new();
    let refusal = match load_captured_with(
        &captured,
        &has_adapter,
        EngineLimits::Topology,
        &mut full_warnings,
    ) {
        Ok(config) => {
            warnings.append(&mut full_warnings);
            return Ok(config);
        }
        Err(refusal) => refusal,
    };
    let repo_path = captured.repo.path();
    let machine_path = captured
        .machine
        .as_ref()
        .filter(|machine| matches!(machine.content, Ok(Some(_))))
        .map(FileSnapshot::path);
    let files = match machine_path {
        Some(machine_path) => format!(
            "the settings in {} and the machine-level settings in {}",
            repo_path.display(),
            machine_path.display()
        ),
        None => format!("the settings in {}", repo_path.display()),
    };
    let mut narrowed_warnings = Vec::new();
    match load_captured_with(
        &captured.narrowed_to_report(),
        &has_adapter,
        EngineLimits::Topology,
        &mut narrowed_warnings,
    ) {
        Ok(config) => {
            warnings.push(format!(
                "{refusal} — `upstroke capacity` reads only `[routing.strategy]` and \
                 `[capacity]` from {files} (with the pools file), so it reports from those; \
                 a run created now would refuse the file"
            ));
            warnings.append(&mut narrowed_warnings);
            Ok(config)
        }
        Err(_) => Err(refusal),
    }
}

pub fn load_limits(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_with(
        repo_config,
        discover_in,
        pools_file,
        &|agent| crate::agent::by_id(agent).is_some(),
        limits,
        warnings,
    )
}

pub fn load_with(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    has_adapter: &dyn Fn(&str) -> bool,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_captured_with(
        &CapturedConfig::capture(repo_config, discover_in, pools_file),
        has_adapter,
        limits,
        warnings,
    )
}

pub fn load_captured(
    captured: &CapturedConfig,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_captured_with(
        captured,
        &|agent| crate::agent::by_id(agent).is_some(),
        limits,
        warnings,
    )
}

pub fn load_captured_with(
    captured: &CapturedConfig,
    has_adapter: &dyn Fn(&str) -> bool,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    let (raw, repo_path) = read_repo_config(&captured.repo)?;
    let machine = match &captured.machine {
        Some(snapshot) => read_machine_settings(snapshot)?,
        None => None,
    };
    let mut config = match machine {
        None => interpret(raw, repo_path, limits, &mut Warnings::Alone(warnings))?,
        Some(machine) => {
            let mut machine_warnings = Vec::new();
            interpret(
                machine.raw,
                machine.path.clone(),
                limits,
                &mut Warnings::Layered(&mut machine_warnings),
            )?;
            let repo_table = settings_table(&captured.repo)?;
            let supplied = layers::supplied(&machine.table, &repo_table);
            let merged = layers::merge(machine.table, repo_table);
            let layered = |error: UpstrokeError| layers::beneath(error, &machine.path);
            let raw: RawRepoConfig = merged
                .try_into()
                .map_err(|error: toml::de::Error| UpstrokeError::Config {
                    path: repo_path.clone(),
                    message: toml_error_message(&error, None),
                })
                .map_err(layered)?;
            let mut merged_alone = Vec::new();
            let mut merged_warnings = Vec::new();
            let mut merged_sink = if machine_warnings.is_empty() {
                Warnings::Alone(&mut merged_alone)
            } else {
                Warnings::Layered(&mut merged_warnings)
            };
            let mut config =
                interpret(raw, repo_path.clone(), limits, &mut merged_sink).map_err(layered)?;
            if !supplied.is_empty() {
                warnings.push(format!(
                    "machine-level settings from {} apply beneath {}: {}",
                    machine.path.display(),
                    repo_path.display(),
                    supplied.join(", ")
                ));
                config.machine_settings = Some(machine.path.clone());
            }
            if !machine_warnings.is_empty() && !merged_warnings.is_empty() {
                note_comparison();
                note_whole_keys(&machine_warnings, &merged_warnings);
                let machine_file = machine.path.display().to_string();
                let repo_file = repo_path.display().to_string();
                merged_warnings.retain(|merged| {
                    !machine_warnings
                        .iter()
                        .any(|shown| restates(shown, &machine_file, merged, &repo_file))
                });
            }
            warnings.extend(machine_warnings.into_iter().map(|warning| warning.text));
            warnings.extend(merged_alone);
            warnings.extend(merged_warnings.into_iter().map(|warning| warning.text));
            config
        }
    };
    config.pools = read_pools(captured.pools.as_ref(), has_adapter, warnings)?;
    config.machine_dir = captured.machine_dir();
    Ok(config)
}

enum Warnings<'a> {
    Alone(&'a mut Vec<String>),
    Layered(&'a mut Vec<Shown>),
}

struct Shown {
    text: String,
    file_at: Option<usize>,
    keys: Keys,
}

enum Keys {
    None,
    Kind(String),
    Gate(BTreeMap<String, toml::Value>),
}

impl Warnings<'_> {
    fn warn(&mut self, text: String, before_file: fmt::Arguments<'_>, keys: Keys) {
        match self {
            Warnings::Alone(warnings) => warnings.push(text),
            Warnings::Layered(warnings) => {
                let mut before = parse::Measured(0);
                let file_at = fmt::write(&mut before, before_file).ok().map(|()| before.0);
                warnings.push(Shown {
                    text,
                    file_at,
                    keys,
                });
            }
        }
    }
}

impl Keys {
    fn names(&self) -> impl Iterator<Item = &str> {
        let (kind, gate) = match self {
            Keys::None => (None, None),
            Keys::Kind(key) => (Some(key.as_str()), None),
            Keys::Gate(keys) => (None, Some(keys.keys())),
        };
        kind.into_iter()
            .chain(gate.into_iter().flatten().map(String::as_str))
    }
}

#[inline]
fn restates(machine: &Shown, machine_file: &str, merged: &Shown, repo_file: &str) -> bool {
    let (Some(at), Some(merged_at)) = (machine.file_at, merged.file_at) else {
        return false;
    };
    let after = at.saturating_add(machine_file.len());
    let merged_after = merged_at.saturating_add(repo_file.len());
    machine.keys.names().next() == merged.keys.names().next()
        && machine.text.get(..at) == merged.text.get(..merged_at)
        && machine.text.get(after..) == merged.text.get(merged_after..)
        && machine.keys.names().eq(merged.keys.names())
        && machine.text.get(at..after) == Some(machine_file)
        && merged.text.get(merged_at..merged_after) == Some(repo_file)
}

#[cfg(not(test))]
#[inline]
fn note_interpretation() {}

#[cfg(not(test))]
#[inline]
fn note_whole_keys(_machine: &[Shown], _merged: &[Shown]) {}

#[cfg(not(test))]
#[inline]
fn note_comparison() {}

fn interpret(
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
        mode: "conserve".to_owned(),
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
            let mode = s.mode.unwrap_or_else(|| "conserve".to_owned());
            if !matches!(mode.as_str(), "conserve" | "value-max" | "deadline") {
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

const RUNNER_KEYS: &str = "`kind`, `image`, `credential_volumes`, `mounts`";

fn parse_runner(
    raw: Option<toml::Value>,
    repo_path: &Path,
    limits: EngineLimits,
) -> Result<RunnerSelection, UpstrokeError> {
    let selection = read_runner(raw, repo_path)?;
    refuse_legacy_container_selection(&selection, repo_path, limits)?;
    Ok(selection)
}

mod parse;
use self::parse::{
    parse_budgets, parse_capacity, parse_engine, parse_gates, parse_interaction, parse_role_effort,
    read_runner, refuse_legacy_container_selection,
};

mod layers;

fn repo_config_location(repo_config: Option<&Path>, discover_in: &Path) -> (PathBuf, bool) {
    match repo_config {
        Some(p) => (p.to_path_buf(), true),
        None => (discover_in.join("upstroke.toml"), false),
    }
}

fn pools_location(pools_file: Option<&Path>) -> Option<(PathBuf, bool)> {
    match pools_file {
        Some(p) => Some((p.to_path_buf(), true)),
        None => discovered_pools_path().map(|p| (p, false)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    path: PathBuf,

    required: bool,

    content: Result<Option<Vec<u8>>, (io::ErrorKind, String)>,
}

impl FileSnapshot {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> Result<Option<String>, UpstrokeError> {
        let io_error = |source| UpstrokeError::Io {
            path: self.path.clone(),
            source,
        };
        match &self.content {
            Ok(None) => Ok(None),
            Ok(Some(bytes)) => String::from_utf8(bytes.clone()).map(Some).map_err(|_| {
                io_error(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                ))
            }),
            Err((kind, message)) => Err(io_error(io::Error::new(*kind, message.clone()))),
        }
    }
}

#[must_use]
pub fn snapshot_file(path: &Path, required: bool) -> FileSnapshot {
    let content = match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err((error.kind(), error.to_string())),
    };
    FileSnapshot {
        path: path.to_path_buf(),
        required,
        content,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedConfig {
    repo: FileSnapshot,

    machine: Option<FileSnapshot>,

    pools: Option<FileSnapshot>,
}

impl CapturedConfig {
    #[must_use]
    pub fn capture(
        repo_config: Option<&Path>,
        discover_in: &Path,
        pools_file: Option<&Path>,
    ) -> Self {
        let (repo_path, repo_required) = repo_config_location(repo_config, discover_in);
        let pools = pools_location(pools_file);
        let machine = pools
            .as_ref()
            .and_then(|(pools_path, _)| pools_path.parent())
            .map(|machine_dir| machine_dir.join(MACHINE_SETTINGS))
            .filter(|machine_path| !layers::same_file(machine_path, &repo_path))
            .map(|machine_path| snapshot_file(&machine_path, false));
        Self {
            repo: snapshot_file(&repo_path, repo_required),
            machine,
            pools: pools.map(|(path, required)| snapshot_file(&path, required)),
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &FileSnapshot> {
        std::iter::once(&self.repo)
            .chain(self.machine.as_ref())
            .chain(self.pools.as_ref())
    }

    fn machine_dir(&self) -> Option<PathBuf> {
        self.pools
            .as_ref()
            .and_then(|pools| pools.path().parent())
            .map(Path::to_path_buf)
    }

    fn narrowed_to_report(self) -> Self {
        Self {
            repo: narrowed_to_report(self.repo),
            machine: self.machine.map(narrowed_to_report),
            pools: self.pools,
        }
    }
}

fn narrowed_to_report(snapshot: FileSnapshot) -> FileSnapshot {
    let Ok(Some(bytes)) = &snapshot.content else {
        return snapshot;
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return snapshot;
    };
    let Ok(mut table) = text.parse::<toml::Table>() else {
        return snapshot;
    };
    let mut narrowed = toml::Table::new();
    if let Some(capacity) = table.remove("capacity") {
        narrowed.insert("capacity".to_owned(), capacity);
    }
    match table.remove("routing") {
        Some(toml::Value::Table(mut routing)) => {
            if let Some(strategy) = routing.remove("strategy") {
                let mut kept = toml::Table::new();
                kept.insert("strategy".to_owned(), strategy);
                narrowed.insert("routing".to_owned(), toml::Value::Table(kept));
            }
        }
        Some(malformed) => {
            narrowed.insert("routing".to_owned(), malformed);
        }
        None => {}
    }
    match toml::to_string(&narrowed) {
        Ok(serialised) => FileSnapshot {
            path: snapshot.path,
            required: snapshot.required,
            content: Ok(Some(serialised.into_bytes())),
        },
        Err(_) => snapshot,
    }
}

pub const MACHINE_SETTINGS: &str = "upstroke.toml";

mod read;
use self::read::{
    bounded_name, read_machine_settings, read_pools, read_repo_config, settings_table,
    toml_error_message,
};

fn discovered_pools_path() -> Option<PathBuf> {
    Some(util::user_upstroke_dir()?.join("pools.toml"))
}

#[cfg(test)]
mod interpretations {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
        static WHOLE_TEXTS: Cell<usize> = const { Cell::new(0) };
        static COMPARISONS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn note() {
        COUNT.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn note_whole_key() {
        WHOLE_TEXTS.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn note_comparison() {
        COMPARISONS.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn counted(load: impl FnOnce()) -> usize {
        COUNT.with(|count| count.set(0));
        load();
        COUNT.with(Cell::get)
    }

    pub(super) fn comparison_work(load: impl FnOnce()) -> (usize, usize) {
        WHOLE_TEXTS.with(|count| count.set(0));
        COMPARISONS.with(|count| count.set(0));
        load();
        (WHOLE_TEXTS.with(Cell::get), COMPARISONS.with(Cell::get))
    }
}

#[cfg(test)]
#[inline]
fn note_interpretation() {
    interpretations::note();
}

#[cfg(test)]
#[inline]
fn note_whole_keys(machine: &[Shown], merged: &[Shown]) {
    machine
        .iter()
        .chain(merged)
        .flat_map(|warning| warning.keys.names())
        .for_each(|_| interpretations::note_whole_key());
}

#[cfg(test)]
#[inline]
fn note_comparison() {
    interpretations::note_comparison();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::OnceLock;

    /// The scratch trees these tests share, guarded for the life of the
    /// process.
    ///
    /// Each of the three roots below was
    /// `temp_dir()/upstroke-<what>-<pid>`, created and never removed
    /// (`PR7-SCRATCH-FIXTURE-LEAK`). They are process-wide because every
    /// test here reads them, so nothing narrower can own them; a `static`'s
    /// `Drop` is one of the two this suite genuinely never runs, and one
    /// tree per process is what that costs.
    fn tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    /// A guarded tree and a path inside it, held together so the tree
    /// outlives every reader.
    struct Shared {
        _tree: crate::rundir::scratch_tree::ScratchTree,
        path: PathBuf,
    }

    fn scratch(name: &str, content: &str) -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        let dir = &SHARED
            .get_or_init(|| {
                let tree = tree("config-tests");
                let path = tree.path().to_path_buf();
                Shared { _tree: tree, path }
            })
            .path;
        let path = dir.join(name);
        fs::write(&path, content).expect("write scratch file");
        path
    }

    fn missing() -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let tree = tree("config-nopools");
                let path = tree.path().join("pools.toml");
                fs::write(
                    &path,
                    "# no pools
",
                )
                .expect("empty pools file");
                Shared { _tree: tree, path }
            })
            .path
            .clone()
    }

    fn hermetic() -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let tree = tree("config-hermetic");
                let path = tree.path().to_path_buf();
                Shared { _tree: tree, path }
            })
            .path
            .clone()
    }

    #[test]
    fn missing_files_fall_back_to_derived_defaults() {
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("load defaults");
        assert!(warnings.is_empty());
        assert_eq!(
            cfg.chain_for(TaskKind::Fix).chain,
            vec![Tier::Small, Tier::Mid, Tier::Frontier]
        );
        assert_eq!(cfg.chain_for(TaskKind::Design).chain, vec![Tier::Frontier]);
        assert_eq!(cfg.strategy.mode, "conserve");
        assert!(!cfg.strategy.from_config);
        assert!(cfg.overrides.is_empty());
        assert!(cfg.pins.is_empty());
        assert!(cfg.pools.is_empty());
        assert_eq!(cfg.review_pass_timeout, DEFAULT_REVIEW_PASS_TIMEOUT);
    }

    #[test]
    fn explicit_config_path_must_exist() {
        let mut warnings = Vec::new();
        let absent = env::temp_dir()
            .join("upstroke-definitely-missing")
            .join("upstroke.toml");
        let err = load(Some(&absent), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("missing --config errors");
        assert!(matches!(err, UpstrokeError::Config { .. }));
    }

    #[test]
    fn a_misspelled_top_level_section_is_refused_not_dropped() {
        for (body, typo) in [
            ("[budgts]\nrun_usd = 15.0\n", "budgts"),
            ("[interation]\nmode = \"never\"\n", "interation"),
            ("[runer]\nkind = \"container\"\n", "runer"),
        ] {
            let captured = CapturedConfig {
                repo: FileSnapshot {
                    path: PathBuf::from("upstroke.toml"),
                    required: true,
                    content: Ok(Some(body.as_bytes().to_vec())),
                },
                machine: None,
                pools: None,
            };
            let mut warnings = Vec::new();
            let err = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
                .expect_err("an unknown top-level section is a typo, not silence");
            assert!(matches!(err, UpstrokeError::Config { .. }), "{typo}: {err}");
            let message = err.to_string();
            assert!(
                message.contains(typo),
                "the refusal names the misspelled section: {message}"
            );
            assert!(
                message.contains("`runner`") && message.contains("`budgets`"),
                "the refusal lists the accepted sections: {message}"
            );
            assert!(
                warnings.is_empty(),
                "{typo}: this is a refusal, not a degraded warning"
            );
        }
    }

    #[test]
    fn a_misspelled_routing_strategy_key_is_refused_not_dropped() {
        let body = "[routing.strategy]\nmode = \"value-max\"\nspend_down_afer = 0.7\n";
        let captured = CapturedConfig {
            repo: FileSnapshot {
                path: PathBuf::from("upstroke.toml"),
                required: true,
                content: Ok(Some(body.as_bytes().to_vec())),
            },
            machine: None,
            pools: None,
        };
        let mut warnings = Vec::new();
        let err = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect_err("an unknown [routing.strategy] key is a typo, not silence");
        assert!(matches!(err, UpstrokeError::Config { .. }), "{err}");
        let message = err.to_string();
        assert!(
            message.contains("`spend_down_afer`"),
            "the refusal names the misspelled key: {message}"
        );
        assert!(
            message.contains("`mode`") && message.contains("`spend_down_after`"),
            "the refusal lists the accepted keys: {message}"
        );
        assert!(
            warnings.is_empty(),
            "this is a refusal, not a degraded warning: {warnings:?}"
        );
    }

    #[test]
    fn parses_chains_overrides_pins_and_strategy() {
        let path = scratch(
            "full.toml",
            r#"
[routing.strategy]
mode = "value-max"
spend_down_after = 0.7

[routing]
fix = { chain = ["small", "mid", "frontier"], attempts_per = 3 }
implement = { tier = "frontier" }
review = { tier = "frontier", timeout_secs = 7200 }

[[routing.overrides]]
paths = ["src/auth/**", "migrations/**"]
start_at = "frontier"
second_opinion = "different-vendor"

[[pins]]
tier = "frontier"
agent = "claude-code"
model = "claude-opus-4-8"
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect("load full config");
        assert_eq!(cfg.chain_for(TaskKind::Fix).attempts_per, 3);
        assert_eq!(
            cfg.chain_for(TaskKind::Implement).chain,
            vec![Tier::Frontier]
        );
        assert!(
            cfg.chain_for(TaskKind::Docs).chain.len() == 2
                && !cfg.chain_for(TaskKind::Docs).from_config
        );
        assert_eq!(cfg.overrides.len(), 1);
        assert!(cfg.overrides[0].globs.is_match("src/auth/login.rs"));
        assert!(!cfg.overrides[0].globs.is_match("src/api/list.rs"));
        assert_eq!(cfg.overrides[0].start_at, Some(Tier::Frontier));
        assert_eq!(
            cfg.overrides[0].second_opinion,
            Some(SecondOpinion::DifferentVendor)
        );
        assert_eq!(cfg.pins.len(), 1);
        assert_eq!(cfg.strategy.mode, "value-max");
        assert_eq!(cfg.strategy.spend_down_after, Some(0.7));

        assert_eq!(cfg.review_tier, Some(Tier::Frontier));
        assert_eq!(cfg.review_pass_timeout, Duration::from_secs(7200));
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn an_override_may_ask_for_a_second_opinion_without_raising_the_floor() {
        let path = scratch(
            "soonly.toml",
            "[[routing.overrides]]\npaths = [\"docs/**\"]\nsecond_opinion = \
             \"different-vendor\"\n",
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.overrides[0].start_at, None);
        assert_eq!(
            cfg.overrides[0].second_opinion,
            Some(SecondOpinion::DifferentVendor)
        );

        assert_eq!(
            cfg.chain_for(TaskKind::Fix).chain,
            vec![Tier::Small, Tier::Mid, Tier::Frontier]
        );
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn a_misspelled_second_opinion_is_a_hard_error() {
        let path = scratch(
            "badso.toml",
            "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nstart_at = \"frontier\"\n\
             second_opinion = \"different-model\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("unknown second_opinion must error");
        let msg = err.to_string();
        assert!(msg.contains("different-model"), "names the typo: {msg}");
        assert!(
            msg.contains("different-vendor"),
            "lists what is accepted: {msg}"
        );
    }

    #[test]
    fn misspelled_second_opinion_key_is_a_hard_error_even_with_start_at() {
        let path = scratch(
            "bad-so-key.toml",
            "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nstart_at = \"frontier\"\n\
             second_opinon = \"different-vendor\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unknown override key must not silently remove a reviewer");
        let msg = err.to_string();
        assert!(
            msg.contains("second_opinon"),
            "names the misspelled key: {msg}"
        );
        assert!(
            msg.contains("second_opinion"),
            "lists the accepted spelling: {msg}"
        );
    }

    #[test]
    fn an_override_that_does_nothing_is_a_hard_error() {
        let path = scratch(
            "emptyov.toml",
            "[[routing.overrides]]\npaths = [\"src/**\"]\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an inert override must error");
        assert!(err.to_string().contains("no effect"), "got: {err}");
    }

    #[test]
    fn zero_attempts_per_is_rejected() {
        let path = scratch(
            "zeroattempts.toml",
            "[routing]\nfix = { chain = [\"small\"], attempts_per = 0 }\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("zero attempts must error");
        assert!(err.to_string().contains("at least 1"), "got: {err}");
    }

    #[test]
    fn review_timeout_must_be_positive_and_is_review_only() {
        let zero = scratch(
            "zeroreviewtimeout.toml",
            "[routing]\nreview = { tier = \"frontier\", timeout_secs = 0 }\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&zero), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("zero review timeout must error");
        assert!(err.to_string().contains("timeout_secs must be at least 1"));

        let misplaced = scratch(
            "workerreviewtimeout.toml",
            "[routing]\nfix = { chain = [\"small\"], timeout_secs = 5400 }\n",
        );
        let err = load(
            Some(&misplaced),
            &hermetic(),
            Some(&missing()),
            &mut warnings,
        )
        .expect_err("review timeout on a task kind must error");
        assert!(
            err.to_string()
                .contains("applies only to the `review` role")
        );

        let misspelled = scratch(
            "misspelledreviewtimeout.toml",
            "[routing]\nreview = { tier = \"frontier\", timeout_sec = 60 }\n",
        );
        let err = load(
            Some(&misspelled),
            &hermetic(),
            Some(&missing()),
            &mut warnings,
        )
        .expect_err("an unknown review-routing key must not fall back to 5400 seconds");
        let message = err.to_string();
        assert!(message.contains("timeout_sec"), "names the typo: {message}");
        assert!(
            message.contains("timeout_secs"),
            "names the accepted key: {message}"
        );
    }

    #[test]
    fn routing_role_fields_are_rejected_in_the_wrong_entry() {
        let review = scratch(
            "reviewattempts.toml",
            "[routing]\nreview = { tier = \"frontier\", attempts_per = 2 }\n",
        );
        let mut warnings = Vec::new();
        let error = load(Some(&review), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("review must not silently ignore task retry policy");
        assert!(
            error
                .to_string()
                .contains("applies only to task-kind roles"),
            "{error}"
        );

        let task = scratch(
            "taskenabled.toml",
            "[routing]\nfix = { chain = [\"small\"], enabled = false }\n",
        );
        let error = load(Some(&task), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("task routing must not silently ignore review-only enablement");
        assert!(
            error
                .to_string()
                .contains("applies only to the `review` role"),
            "{error}"
        );
    }

    #[test]
    fn review_cross_family_defaults_on_parses_off_and_is_review_only() {
        let mut warnings = Vec::new();
        let off = scratch(
            "crossfamilyoff.toml",
            "[routing]\nreview = { cross_family = false }\n",
        );
        let cfg = load(Some(&off), &hermetic(), Some(&missing()), &mut warnings)
            .expect("cross_family = false is accepted on review");
        assert!(!cfg.review_cross_family);
        assert!(cfg.review_enabled, "it narrows review, not disables it");

        for (name, body) in [
            (
                "crossfamilyunset.toml",
                "[routing]\nreview = { tier = \"frontier\" }\n",
            ),
            ("crossfamilynorouting.toml", "# nothing configured\n"),
        ] {
            let path = scratch(name, body);
            let cfg =
                load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("loads");
            assert!(
                cfg.review_cross_family,
                "{name}: unset keeps today's rebind"
            );
        }

        let task = scratch(
            "taskcrossfamily.toml",
            "[routing]\nfix = { chain = [\"frontier\"], cross_family = false }\n",
        );
        let error = load(Some(&task), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("task routing must not silently ignore a review-only switch");
        let message = error.to_string();
        assert!(
            message.contains("cross_family applies only to the `review` role"),
            "{message}"
        );
        assert!(message.contains("`fix`"), "names the entry: {message}");

        let misspelled = scratch(
            "misspelledcrossfamily.toml",
            "[routing]\nreview = { cross_familly = false }\n",
        );
        let error = load(
            Some(&misspelled),
            &hermetic(),
            Some(&missing()),
            &mut warnings,
        )
        .expect_err("an unknown review-routing key must not fall back to the rebind");
        let message = error.to_string();
        assert!(
            message.contains("cross_family = false"),
            "the hint names the accepted switch: {message}"
        );
    }

    #[test]
    fn pin_with_unknown_model_is_a_hard_error() {
        let path = scratch(
            "badpin.toml",
            "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-nonexistent\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("unknown model");
        let msg = err.to_string();
        assert!(msg.contains("claude-nonexistent"));
        assert!(
            msg.contains("claude-opus-4-8"),
            "should list known models: {msg}"
        );
    }

    #[test]
    fn the_requested_frontier_pins_load_exactly_with_their_catalogued_family() {
        for (agent, model, family) in [
            ("claude-code", "claude-opus-5-5", catalog::Family::Anthropic),
            ("codex", "gpt-6-astra", catalog::Family::OpenAI),
        ] {
            let path = scratch(
                &format!("requestedpin-{agent}.toml"),
                &format!(
                    "[[pins]]\ntier = \"frontier\"\nagent = \"{agent}\"\nmodel = \"{model}\"\n\
                     effort = \"max\"\n"
                ),
            );
            let mut warnings = Vec::new();
            let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .unwrap_or_else(|error| panic!("{agent}/{model} must load: {error}"));
            assert_eq!(cfg.pins.len(), 1, "{agent}/{model}");
            let pin = &cfg.pins[0];
            assert_eq!(
                (pin.tier, pin.agent.as_str(), pin.model.as_str(), pin.effort),
                (Tier::Frontier, agent, model, Some(Effort::Max)),
                "the pin keeps the exact pair it was given"
            );
            assert_eq!(
                catalog::lookup(&pin.agent, &pin.model).map(|entry| (entry.tier, entry.family)),
                Some((Tier::Frontier, family))
            );
            assert_eq!(cfg.implementation_effort(Tier::Frontier), Effort::Max);
            assert_eq!(cfg.review_effort(), Effort::Max);
            assert!(warnings.is_empty(), "{agent}/{model}: {warnings:?}");
        }
    }

    #[test]
    fn a_fable_5_2_frontier_pin_loads_and_binds_the_frontier_tier_alone() {
        let path = scratch(
            "fable52pin.toml",
            "[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-fable-5-2\"\n",
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .unwrap_or_else(|error| panic!("claude-code/claude-fable-5-2 must load: {error}"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.pins.len(), 1);
        let pin = &cfg.pins[0];
        assert_eq!(
            (pin.tier, pin.agent.as_str(), pin.model.as_str(), pin.effort),
            (Tier::Frontier, "claude-code", "claude-fable-5-2", None),
            "the pin keeps the exact pair it was given"
        );
        assert_eq!(
            catalog::lookup(&pin.agent, &pin.model).map(|entry| (entry.tier, entry.family)),
            Some((Tier::Frontier, catalog::Family::Anthropic))
        );

        let task = crate::ir::Task {
            id: crate::ir::TaskId::from("t"),
            kind: TaskKind::Fix,
            title: String::new(),
            body: String::new(),
            depends_on: Vec::new(),
            acceptance: Vec::new(),
            path_hints: Vec::new(),
            suggested_tier: None,
            min_tier: None,
            artifacts_in: Vec::new(),
            artifacts_out: Vec::new(),
        };
        let bound: Vec<(Tier, String, String, bool)> = crate::route::resolve(&task, &cfg)
            .rungs
            .into_iter()
            .map(|rung| {
                (
                    rung.tier,
                    rung.binding.agent,
                    rung.binding.model,
                    rung.binding.pinned,
                )
            })
            .collect();
        let unpinned = |tier| {
            let example = catalog::example_binding(tier);
            (
                tier,
                example.agent.to_owned(),
                example.model.to_owned(),
                false,
            )
        };
        assert_eq!(
            bound,
            [
                unpinned(Tier::Small),
                unpinned(Tier::Mid),
                (
                    Tier::Frontier,
                    "claude-code".to_owned(),
                    "claude-fable-5-2".to_owned(),
                    true
                ),
            ],
            "the frontier rung binds to the pin and the tiers below keep their defaults"
        );
    }

    #[test]
    fn every_catalogued_model_still_loads_as_an_explicit_pin() {
        for (index, entry) in catalog::CATALOG.iter().enumerate() {
            let path = scratch(
                &format!("catalogpin-{index}.toml"),
                &format!(
                    "[[pins]]\ntier = \"{}\"\nagent = \"{}\"\nmodel = \"{}\"\n",
                    entry.tier, entry.agent, entry.model
                ),
            );
            let mut warnings = Vec::new();
            let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .unwrap_or_else(|error| {
                    panic!("{}/{} must load: {error}", entry.agent, entry.model)
                });
            assert_eq!(cfg.pins.len(), 1);
            let pin = &cfg.pins[0];
            assert_eq!(
                (pin.tier, pin.agent.as_str(), pin.model.as_str()),
                (entry.tier, entry.agent, entry.model)
            );
            assert!(warnings.is_empty(), "{}: {warnings:?}", entry.model);
        }
    }

    #[test]
    fn a_near_miss_of_the_requested_pair_is_still_an_unknown_pin() {
        for (agent, model, spelling) in [
            ("claude-code", "claude-opus-5.5", "claude-opus-5-5"),
            ("claude-code", "gpt-6-astra", "claude-opus-5-5"),
            ("codex", "gpt-6", "gpt-6-astra"),
            ("codex", "claude-opus-5-5", "gpt-6-astra"),
        ] {
            let path = scratch(
                &format!("nearmiss-{agent}-{model}.toml"),
                &format!(
                    "[[pins]]\ntier = \"frontier\"\nagent = \"{agent}\"\nmodel = \"{model}\"\n"
                ),
            );
            let mut warnings = Vec::new();
            let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .expect_err("a near miss must not load");
            match error {
                UpstrokeError::UnknownPinnedModel {
                    agent: refused_agent,
                    model: refused_model,
                    known,
                } => {
                    assert_eq!(
                        (refused_agent.as_str(), refused_model.as_str()),
                        (agent, model)
                    );
                    assert!(
                        known.split(", ").any(|offered| offered == spelling),
                        "the refusal offers the exact `{spelling}`: {known}"
                    );
                }
                other => panic!("{agent}/{model} refused for the wrong reason: {other}"),
            }
        }
    }

    #[test]
    fn misspelled_pin_effort_key_is_a_hard_error() {
        let path = scratch(
            "misspelledpineffort.toml",
            "[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \
             \"claude-opus-5\"\neffrot = \"max\"\n",
        );
        let mut warnings = Vec::new();
        let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("a misspelled pin effort must not fall back to the tier default");
        let message = error.to_string();
        assert!(message.contains("effrot"), "names the typo: {message}");
        assert!(
            message.contains("effort"),
            "names the accepted key: {message}"
        );
    }

    #[test]
    fn effort_defaults_by_tier_and_a_pin_overrides_it() {
        let path = scratch(
            "effortpin.toml",
            "[[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\nmodel = \"claude-opus-5\"\n\
             effort = \"max\"\n",
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.effort_for(Tier::Small), Effort::Low);
        assert_eq!(cfg.effort_for(Tier::Mid), Effort::Medium);

        assert_eq!(cfg.effort_for(Tier::Frontier), Effort::Max);
        assert_eq!(cfg.implementation_effort(Tier::Frontier), Effort::Max);

        assert_eq!(cfg.review_effort(), Effort::Max);
    }

    #[test]
    fn role_effort_policy_overrides_pin_and_tier_defaults_independently() {
        let path = scratch(
            "roleeffort.toml",
            r#"
[routing]
review = { tier = "small" }

[routing.effort]
implementation = "xhigh"
review = "max"

[[pins]]
tier = "small"
agent = "claude-code"
model = "claude-haiku-4-5"
effort = "low"
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");

        assert_eq!(
            cfg.effort_for(Tier::Small),
            Effort::Low,
            "pin default remains intact"
        );
        for tier in [Tier::Small, Tier::Mid, Tier::Frontier] {
            assert_eq!(
                cfg.implementation_effort(tier),
                Effort::XHigh,
                "the implementation role policy is global across tiers"
            );
        }
        assert_eq!(
            cfg.review_effort(),
            Effort::Max,
            "review policy outranks its small tier and low pin"
        );
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn the_repository_self_host_policy_is_frontier_only_with_fixed_role_effort() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let path = root.join("upstroke.toml");
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &root, Some(&missing()), &mut warnings)
            .expect("the checked-in self-host config loads");

        for kind in TaskKind::ALL {
            let chain = cfg.chain_for(kind);
            assert_eq!(
                chain.chain,
                [Tier::Frontier],
                "{kind} must not fall back to a cheaper implementation model"
            );
            assert!(
                chain.from_config,
                "{kind} must be explicit repository policy"
            );
        }
        assert_eq!(cfg.review_tier, Some(Tier::Frontier));
        assert!(cfg.review_enabled);
        assert_eq!(
            cfg.review_pass_timeout,
            Duration::from_secs(5400),
            "self-hosted max reviews get a full independent 90-minute pass"
        );
        let effort = cfg.resolved_effort_policy();
        assert_eq!(
            [effort.small, effort.mid, effort.frontier],
            [Effort::XHigh; 3]
        );
        assert_eq!(effort.review, Effort::Max);

        let pin = cfg
            .pins
            .iter()
            .find(|pin| pin.tier == Tier::Frontier)
            .expect("frontier identity is pinned for reproducible self-hosting");
        assert_eq!(
            (pin.agent.as_str(), pin.model.as_str()),
            ("codex", "gpt-6.2-astra")
        );
        assert_eq!(
            catalog::lookup(&pin.agent, &pin.model).map(|entry| entry.tier),
            Some(Tier::Frontier)
        );
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn role_effort_typos_are_config_errors_before_an_attempt_starts() {
        let path = scratch(
            "badroleeffort.toml",
            "[routing.effort]\nimplementation = \"ultra\"\nreview = \"max\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unsupported role effort must error");
        let msg = err.to_string();
        assert!(msg.contains("implementation"), "names the role: {msg}");
        assert!(msg.contains("ultra"), "names what was written: {msg}");
        assert!(msg.contains(Effort::KNOWN), "lists valid values: {msg}");

        let path = scratch(
            "badrolekey.toml",
            "[routing.effort]\nimplementer = \"xhigh\"\n",
        );
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unknown role key must error");
        let msg = err.to_string();
        assert!(msg.contains("implementer"), "names the typo: {msg}");
        assert!(
            msg.contains("implementation"),
            "names the accepted role: {msg}"
        );
    }

    #[test]
    fn a_misspelled_effort_is_a_config_error_not_a_burned_attempt() {
        let path = scratch(
            "badeffort.toml",
            "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n\
             effort = \"maximum\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unknown effort must error");
        let msg = err.to_string();
        assert!(msg.contains("maximum"), "names what was written: {msg}");
        assert!(msg.contains(Effort::KNOWN), "lists valid: {msg}");
    }

    #[test]
    fn duplicate_pin_tier_warns_and_first_wins() {
        let path = scratch(
            "duppin.toml",
            r#"
[[pins]]
tier = "frontier"
agent = "claude-code"
model = "claude-opus-5"

[[pins]]
tier = "frontier"
agent = "copilot"
model = "gpt-5.3-codex"
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.pins.len(), 1);
        assert_eq!(cfg.pins[0].model, "claude-opus-5");
        assert!(warnings.iter().any(|w| w.contains("duplicate pin")));
    }

    #[test]
    fn pools_file_names_are_collected() {
        let path = scratch(
            "pools.toml",
            r#"
[pools.claude-max]
kind = "subscription-window"
agent = "claude-code"

[pools.copilot]
kind = "credits"
agent = "copilot"
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load pools");
        assert_eq!(
            cfg.pools
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["claude-max", "copilot"]
        );
    }

    #[test]
    fn every_pool_key_parses_into_the_shape_the_estimator_reads() {
        let path = scratch(
            "fullpools.toml",
            r#"
[pools.claude-max]
kind = "subscription-window"
agent = "claude-code"
window = "5h"
weekly = true
sources = ["signals", "self", "local-logs"]
safety_margin = 0.25
reserve = 0.10
profile = "personal"

[pools.claude-max-work]
kind = "subscription-window"
agent = "claude-code"
profile = "work"

[pools.copilot]
kind = "credits"
agent = "copilot"
sources = ["signals", "self"]
monthly_allowance = 300
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load pools");
        assert!(warnings.is_empty(), "warnings: {warnings:?}");

        let max = &cfg.pools[0];
        assert_eq!(max.kind, PoolKind::SubscriptionWindow);
        assert_eq!(max.window, Some(Duration::from_secs(5 * 3600)));
        assert!(max.weekly);
        assert_eq!(
            max.sources,
            [Source::Signals, Source::SelfMetered, Source::LocalLogs]
        );
        assert_eq!(max.safety_margin, 0.25);
        assert_eq!(max.reserve, 0.10);
        assert_eq!(max.monthly_allowance, Allowance::Auto);
        assert!(max.usable);

        assert_eq!(max.profile.as_deref(), Some("personal"));
        assert_eq!(cfg.pools[1].profile.as_deref(), Some("work"));
        assert_eq!(
            capacity::pool_for("claude-code", &cfg.pools).map(|p| p.name.as_str()),
            Some("claude-max"),
            "first match in file order wins"
        );

        assert_eq!(cfg.pools[2].kind, PoolKind::Credits);
        assert_eq!(cfg.pools[2].monthly_allowance, Allowance::Units(300.0));
    }

    #[test]
    fn pool_mistakes_error_where_they_would_change_the_estimate_and_warn_where_they_degrade_it() {
        let mut warnings = Vec::new();
        let load_pools = |name: &str, body: &str, warnings: &mut Vec<String>| {
            let path = scratch(name, body);
            load(None, &hermetic(), Some(&path), warnings)
        };

        let err = load_pools(
            "badkind.toml",
            "[pools.p]\nkind = \"subscription\"\nagent = \"claude-code\"\n",
            &mut warnings,
        )
        .expect_err("unknown kind must error");
        assert!(
            err.to_string().contains("subscription-window"),
            "lists what is accepted: {err}"
        );

        let err = load_pools(
            "badsource.toml",
            "[pools.p]\nkind = \"credits\"\nagent = \"copilot\"\nsources = [\"signal\"]\n",
            &mut warnings,
        )
        .expect_err("unknown source must error");
        assert!(err.to_string().contains("signals"), "got: {err}");

        for bad in ["safety_margin = 1.5", "reserve = -0.2"] {
            let err = load_pools(
                "badfraction.toml",
                &format!("[pools.p]\nkind = \"credits\"\nagent = \"copilot\"\n{bad}\n"),
                &mut warnings,
            )
            .expect_err("an out-of-range fraction must error");
            assert!(err.to_string().contains("fraction"), "got: {err}");
        }

        let err = load_pools(
            "badwindow.toml",
            "[pools.p]\nkind = \"subscription-window\"\nagent = \"claude-code\"\nwindow = \
             \"five hours\"\n",
            &mut warnings,
        )
        .expect_err("an unparseable window must error");
        assert!(err.to_string().contains("duration"), "got: {err}");

        warnings.clear();
        let cfg = load_pools(
            "aider.toml",
            "[pools.local]\nkind = \"unmetered\"\nagent = \"aider\"\nendpoint = \
             \"http://homeserver:11434/v1\"\nbogus = 1\n",
            &mut warnings,
        )
        .expect("a pool for an agent this build cannot drive is still a pool");
        assert_eq!(cfg.pools.len(), 1);
        assert!(!cfg.pools[0].usable);
        assert_eq!(
            cfg.pools[0].endpoint.as_deref(),
            Some("http://homeserver:11434/v1")
        );
        assert!(
            warnings.iter().any(|w| w.contains("no adapter")),
            "warnings: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("bogus")),
            "an unknown key warns by name: {warnings:?}"
        );
    }

    #[test]
    fn wrong_section_shapes_get_actionable_errors() {
        let path = scratch("gatestable.toml", "[gates]\ncheck = \"cargo check\"\n");
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("table shape must error");
        let msg = err.to_string();
        assert!(msg.contains("[[gates]]"), "names the expected shape: {msg}");

        let path = scratch(
            "gatestype.toml",
            "[[gates]]\nname = \"t\"\ncmd = \"cargo test\"\ntimeout_secs = \"600\"\n",
        );
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("string timeout must error");
        assert!(err.to_string().contains("timeout_secs"), "got: {err}");

        let path = scratch("enginetype.toml", "[engine]\nshell = 5\n");
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("numeric shell must error");
        assert!(err.to_string().contains("[engine]"), "got: {err}");
    }

    #[test]
    fn zero_gate_timeout_is_rejected_at_load() {
        let path = scratch(
            "zerotimeout.toml",
            "[[gates]]\nname = \"test\"\ncmd = \"cargo test\"\ntimeout_secs = 0\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("zero timeout must error");
        assert!(err.to_string().contains("at least 1"), "got: {err}");
    }

    #[test]
    fn discovery_uses_the_given_root_not_cwd() {
        let root = scratch("discovery-root.toml", "unused = true\n")
            .parent()
            .expect("parent")
            .to_path_buf();
        let repo_root = root.join("discovery-repo");
        fs::create_dir_all(&repo_root).expect("repo root");
        fs::write(
            repo_root.join("upstroke.toml"),
            "[[gates]]\nname = \"only-here\"\ncmd = \"git --version\"\n",
        )
        .expect("write config");
        let mut warnings = Vec::new();
        let cfg = load(None, &repo_root, Some(&missing()), &mut warnings).expect("discover");
        let gates = cfg.gates.expect("gates found via repo root");
        assert_eq!(gates[0].name, "only-here");
    }

    #[test]
    fn gates_parse_with_default_timeout() {
        let path = scratch(
            "gates.toml",
            r#"
[engine]
shell = "powershell"

[[gates]]
name = "check"
cmd = "cargo check --all-targets"

[[gates]]
name = "test"
cmd = "cargo test"
timeout_secs = 1200
"#,
        );
        let mut warnings = Vec::new();
        let cfg =
            load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load gates");
        let gates = cfg.gates.expect("gates configured");
        assert_eq!(gates.len(), 2);
        assert_eq!(gates[0].timeout, DEFAULT_GATE_TIMEOUT);
        assert_eq!(gates[1].timeout, Duration::from_secs(1200));
        assert_eq!(cfg.shell, ShellKind::PowerShell);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn absent_gates_mean_derive_and_empty_means_none() {
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
        assert!(cfg.gates.is_none(), "absent section derives at run time");
        assert_eq!(cfg.shell, ShellKind::native());

        let path = scratch("nogates.toml", "gates = []\n");
        let cfg =
            load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("empty gates");
        assert_eq!(cfg.gates.expect("explicit").len(), 0);
    }

    #[test]
    fn interaction_and_failure_policy_default_without_config() {
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
        assert_eq!(cfg.interaction_mode, InteractionMode::OnBlock);
        assert_eq!(cfg.notify, ["cli"]);
        assert_eq!(cfg.on_task_failure, OnTaskFailure::Halt, "§17's default");
        assert_eq!(cfg.wait_on_block, DEFAULT_WAIT_ON_BLOCK);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn wait_on_block_is_configurable_and_zero_means_do_not_wait() {
        let path = scratch("wait.toml", "[interaction]\nwait_on_block_secs = 90\n");
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.wait_on_block, Duration::from_secs(90));

        let path = scratch("nowait.toml", "[interaction]\nwait_on_block_secs = 0\n");
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.wait_on_block, Duration::ZERO);
    }

    #[test]
    fn interaction_and_failure_policy_parse_from_config() {
        let path = scratch(
            "interaction.toml",
            r#"
[engine]
on_task_failure = "continue"

[interaction]
mode = "never"
notify = ["cli", "desktop"]
wait_on_block_secs = 120
ask_before = { frontier_escalation_over_usd = 5.0 }
"#,
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.interaction_mode, InteractionMode::Never);
        assert_eq!(cfg.notify, ["cli", "desktop"]);
        assert_eq!(cfg.wait_on_block, Duration::from_secs(120));
        assert_eq!(cfg.on_task_failure, OnTaskFailure::Continue);

        assert_eq!(cfg.ask_before.frontier_escalation_over_usd, Some(5.0));
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn a_misspelled_ask_before_key_is_a_hard_error() {
        let path = scratch(
            "badask.toml",
            "[interaction]\nask_before = { frontier_escalation_over_usdd = 5.0 }\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unknown ask_before key must error");
        let msg = err.to_string();
        assert!(msg.contains("ask_before"), "names the section: {msg}");
        assert!(
            msg.contains("frontier_escalation_over_usd"),
            "lists what is accepted: {msg}"
        );
    }

    #[test]
    fn budgets_parse_and_a_meaningless_ceiling_is_refused() {
        let path = scratch(
            "budgets.toml",
            "[budgets]\nrun_usd = 15.0\ntask_usd = 4.0\n",
        );
        let mut warnings = Vec::new();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.budgets.run_usd, Some(15.0));
        assert_eq!(cfg.budgets.task_usd, Some(4.0));
        assert!(cfg.budgets.any());

        for bad in ["run_usd = 0.0", "task_usd = -1.0"] {
            let path = scratch("badbudget.toml", &format!("[budgets]\n{bad}\n"));
            let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .expect_err("a non-positive ceiling must error");
            assert!(err.to_string().contains("ceiling"), "got: {err}");
        }

        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
        assert!(!cfg.budgets.any());
    }

    #[test]
    fn misspelled_mode_or_failure_policy_is_a_hard_error() {
        let path = scratch("badmode.toml", "[interaction]\nmode = \"always\"\n");
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("unknown mode must error");
        assert!(err.to_string().contains("on_block"), "got: {err}");

        let path = scratch("badfailure.toml", "[engine]\non_task_failure = \"stop\"\n");
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("unknown policy must error");
        assert!(err.to_string().contains("continue"), "got: {err}");
    }

    #[test]
    fn blank_gate_fields_and_unknown_shell_are_handled() {
        let path = scratch(
            "badgate.toml",
            "[[gates]]\nname = \"\"\ncmd = \"cargo test\"\n",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("blank name");
        assert!(err.to_string().contains("non-empty"));

        let path = scratch("badshell.toml", "[engine]\nshell = \"fish\"\n");
        let cfg =
            load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("tolerated");
        assert_eq!(cfg.shell, ShellKind::native());
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("unknown [engine] shell"))
        );
    }

    #[test]
    fn pools_keep_the_order_they_were_written_in() {
        let path = scratch(
            "orderpools.toml",
            "[pools.work]
kind = \"subscription-window\"
agent = \"claude-code\"

             [pools.personal]
kind = \"subscription-window\"
agent = \"claude-code\"
",
        );
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&path), &mut warnings).expect("load");
        assert_eq!(
            cfg.pools
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["work", "personal"],
            "file order, not alphabetical"
        );
        assert_eq!(
            capacity::pool_for("claude-code", &cfg.pools).map(|p| p.name.as_str()),
            Some("work"),
            "the first pool in the FILE is the preferred one"
        );
    }

    #[test]
    fn an_unbuilt_budget_key_is_refused_rather_than_ignored() {
        let path = scratch(
            "poolbudget.toml",
            "[budgets]
run_usd = 10.0
pool_fraction = 0.5
",
        );
        let mut warnings = Vec::new();
        let err = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
            .expect_err("an unknown budget key must not pass");
        assert!(err.to_string().contains("pool_fraction"), "got: {err}");
    }

    #[test]
    fn an_explicit_pools_path_that_does_not_exist_is_a_typo_not_an_empty_machine() {
        let absent = env::temp_dir()
            .join("upstroke-definitely-missing")
            .join("pools.toml");
        let mut warnings = Vec::new();
        let err = load(None, &hermetic(), Some(&absent), &mut warnings)
            .expect_err("an explicit pools path must exist");
        assert!(
            err.to_string().contains("pools file not found"),
            "got: {err}"
        );
    }

    #[test]
    fn engine_limits_default_when_nothing_configures_them() {
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
        assert_eq!(cfg.max_parallel, DEFAULT_MAX_PARALLEL);
        assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
        assert_eq!(cfg.max_per_agent, DEFAULT_MAX_PARALLEL);
        assert_eq!(cfg.max_per_pool, DEFAULT_MAX_PARALLEL);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");

        let path = scratch("engineshellonly.toml", "[engine]\nshell = \"bash\"\n");
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.max_parallel, DEFAULT_MAX_PARALLEL);
        assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
        assert_eq!(cfg.max_per_agent, DEFAULT_MAX_PARALLEL);
        assert_eq!(cfg.max_per_pool, DEFAULT_MAX_PARALLEL);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn max_parallel_above_one_is_refused_rather_than_read_past() {
        let mut warnings = Vec::new();
        for parallel in [2u32, 4, 64] {
            let path = scratch(
                "manyparallel.toml",
                &format!("[engine]\nmax_parallel = {parallel}\n"),
            );
            let error = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                EngineLimits::Fresh,
                &mut warnings,
            )
            .expect_err("a ceiling the sequential engine cannot honour must not load");
            let message = error.to_string();
            assert!(
                message.contains(&format!("max_parallel = {parallel}")),
                "names what was written: {message}"
            );
            assert!(
                message.contains("max_parallel = 1"),
                "names the one accepted value: {message}"
            );

            for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
                let mut accepted = Vec::new();
                let cfg = load_limits(
                    Some(&path),
                    &hermetic(),
                    Some(&missing()),
                    limits,
                    &mut accepted,
                )
                .expect("a schema-4 run honours the ceiling");
                assert_eq!(cfg.max_parallel, parallel, "{limits:?}");
                assert_eq!(
                    cfg.max_per_agent, parallel,
                    "{limits:?}: defaults to the width"
                );
                assert_eq!(
                    cfg.max_per_pool, parallel,
                    "{limits:?}: defaults to the width"
                );
                assert!(accepted.is_empty(), "{limits:?}: {accepted:?}");
            }
        }

        warnings.clear();
        let path = scratch("oneparallel.toml", "[engine]\nmax_parallel = 1\n");
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.max_parallel, 1);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn a_sequential_resume_warns_about_an_impossible_ceiling_rather_than_refusing_it() {
        let path = scratch("resumeparallel.toml", "[engine]\nmax_parallel = 3\n");
        let mut warnings = Vec::new();
        let cfg = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::SequentialResume,
            &mut warnings,
        )
        .expect("a legacy run must stay reachable");
        assert_eq!(
            cfg.max_parallel, DEFAULT_MAX_PARALLEL,
            "and the ceiling it continues on is its own, not the file's"
        );
        assert!(
            warnings.iter().any(|warning| {
                warning.contains("max_parallel = 3") && warning.contains("not acted on")
            }),
            "the value is named and disowned: {warnings:?}"
        );

        let mut fresh_warnings = Vec::new();
        load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::Fresh,
            &mut fresh_warnings,
        )
        .expect_err("a run being created now must still refuse it");

        for key in [
            "max_parallel",
            "max_merge_repairs",
            "max_per_agent",
            "max_per_pool",
        ] {
            let path = scratch("resumezero.toml", &format!("[engine]\n{key} = 0\n"));
            let error = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                EngineLimits::SequentialResume,
                &mut warnings,
            )
            .expect_err("a zero limit must error on a resume too");
            assert!(error.to_string().contains(key), "names the key: {error}");
        }
    }

    #[test]
    fn a_sequential_resume_announces_gate_shapes_a_fresh_run_refuses() {
        let path = scratch(
            "resumegates.toml",
            "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\ntimeout_sec = 900\n\
             [[gates]]\nname = \"Check\"\ncmd = \"cargo clippy\"\n",
        );
        for limits in [EngineLimits::Fresh, EngineLimits::SequentialResume] {
            let mut strict_warnings = Vec::new();
            let error = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                limits,
                &mut strict_warnings,
            )
            .expect_err("a run whose gates come from this file refuses it");
            assert!(
                error.to_string().contains("[[gates]] entry 1"),
                "{limits:?}: the first refusal is the unknown key, in entry order: {error}"
            );
            assert!(
                strict_warnings.is_empty(),
                "{limits:?}: {strict_warnings:?}"
            );
        }

        let mut warnings = Vec::new();
        let cfg = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut warnings,
        )
        .expect("a recorded run stays reachable through the same file");
        let gates = cfg.gates.expect("the section was present");
        assert_eq!(
            gates
                .iter()
                .map(|gate| gate.name.as_str())
                .collect::<Vec<_>>(),
            vec!["check", "Check"],
            "both entries are kept, so the record can be compared with them"
        );
        assert_eq!(
            gates.first().map(|gate| gate.timeout),
            Some(DEFAULT_GATE_TIMEOUT),
            "the misspelled timeout bought nothing"
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("`timeout_sec`") && w.contains("recorded")),
            "the unknown key is named and the recorded gates are named as what runs: {warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("entry 2 repeats the name `Check`") && w.contains("recorded")),
            "the repeated name is named the same way: {warnings:?}"
        );
    }

    #[test]
    fn the_engine_limit_reading_follows_the_schema_the_run_recorded() {
        for schema in 1..=LAST_SEQUENTIAL_SCHEMA {
            assert_eq!(
                EngineLimits::for_resume(schema, true),
                EngineLimits::SequentialResumeWithRecordedGates,
                "schema {schema} with a gate record compares today's section with it"
            );

            assert_eq!(
                EngineLimits::for_resume(schema, false),
                EngineLimits::SequentialResume,
                "schema {schema} without a gate record settles its gates from today's file"
            );
        }
        for gates_recorded in [true, false] {
            assert_eq!(
                EngineLimits::for_resume(LAST_SEQUENTIAL_SCHEMA + 1, gates_recorded),
                EngineLimits::TopologyResume,
                "a schema-4 run's resume reads today's file against its own record"
            );
        }
    }

    #[test]
    fn zero_and_non_integer_engine_limits_are_config_errors() {
        let mut warnings = Vec::new();
        for key in [
            "max_parallel",
            "max_merge_repairs",
            "max_per_agent",
            "max_per_pool",
        ] {
            let path = scratch("zerolimit.toml", &format!("[engine]\n{key} = 0\n"));
            let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .expect_err("a zero limit must error");
            let message = error.to_string();
            assert!(message.contains(key), "names the key: {message}");
            assert!(
                message.contains("at least 1"),
                "says what is acceptable: {message}"
            );
        }

        for body in [
            "max_parallel = \"1\"",
            "max_merge_repairs = 1.5",
            "max_per_agent = -1",
            "max_per_pool = true",
        ] {
            let path = scratch("shapelimit.toml", &format!("[engine]\n{body}\n"));
            let error = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings)
                .expect_err("a non-integer limit must error");
            assert!(
                error.to_string().contains("[engine]"),
                "names the section: {error}"
            );
        }
    }

    #[test]
    fn an_unknown_engine_key_is_refused_by_name_instead_of_vanishing() {
        let path = scratch(
            "unknownengine.toml",
            "[engine]\nmax_paralel = 4\non_task_failur = \"continue\"\n",
        );
        for limits in [
            EngineLimits::Fresh,
            EngineLimits::Topology,
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let error = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                limits,
                &mut warnings,
            )
            .expect_err("an unknown [engine] key must refuse the load");
            let message = error.to_string();
            assert!(message.contains("`max_paralel`"), "{limits:?}: {message}");
            assert!(
                message.contains("`on_task_failur`"),
                "{limits:?}: every unknown key is named: {message}"
            );
            assert!(
                message.contains("[engine]"),
                "{limits:?}: located: {message}"
            );
            assert!(
                message.contains("`on_task_failure`"),
                "{limits:?}: the accepted keys are listed: {message}"
            );
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }
    }

    #[test]
    fn topology_only_limits_are_kept_and_announced_as_inert() {
        let path = scratch(
            "topologylimits.toml",
            "[engine]\nmax_merge_repairs = 5\nmax_per_agent = 3\nmax_per_pool = 2\n",
        );
        let mut warnings = Vec::new();
        let cfg = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect("load");
        assert_eq!(cfg.max_merge_repairs, 5);
        assert_eq!(cfg.max_per_agent, 3);
        assert_eq!(cfg.max_per_pool, 2);
        for key in ["max_merge_repairs", "max_per_agent", "max_per_pool"] {
            assert!(
                warnings
                    .iter()
                    .any(|w| w.contains(key) && w.contains("not acted on")),
                "`{key}` must say it is not acted on: {warnings:?}"
            );
        }

        for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
            let mut acted_on = Vec::new();
            let cfg = load_limits(
                Some(&path),
                &hermetic(),
                Some(&missing()),
                limits,
                &mut acted_on,
            )
            .expect("load");
            assert_eq!(cfg.max_merge_repairs, 5, "{limits:?}");
            assert_eq!(cfg.max_per_agent, 3, "{limits:?}");
            assert_eq!(cfg.max_per_pool, 2, "{limits:?}");
            assert!(
                acted_on.is_empty(),
                "{limits:?}: a schema-4 run acts on all three: {acted_on:?}"
            );
        }

        warnings.clear();
        let path = scratch(
            "defaultlimits.toml",
            "[engine]\nmax_parallel = 1\nmax_merge_repairs = 2\nmax_per_agent = 1\n\
             max_per_pool = 1\n",
        );
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.max_merge_repairs, DEFAULT_MAX_MERGE_REPAIRS);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
    }

    #[test]
    fn the_new_engine_limits_sit_beside_the_keys_that_already_worked() {
        let path = scratch(
            "engineall.toml",
            "[engine]\nshell = \"powershell\"\non_task_failure = \"continue\"\n\
             max_parallel = 1\nmax_merge_repairs = 3\n",
        );
        let mut warnings = Vec::new();
        let cfg = load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect("load");
        assert_eq!(cfg.shell, ShellKind::PowerShell);
        assert_eq!(cfg.on_task_failure, OnTaskFailure::Continue);
        assert_eq!(cfg.max_merge_repairs, 3);
        assert_eq!(
            warnings.len(),
            1,
            "only the inert repair ceiling is announced: {warnings:?}"
        );
        assert!(warnings[0].contains("max_merge_repairs"), "{warnings:?}");

        warnings.clear();
        let cfg = load(Some(&path), &hermetic(), Some(&missing()), &mut warnings).expect("load");
        assert_eq!(cfg.max_merge_repairs, 3);
        assert!(
            warnings.is_empty(),
            "the default reading is a schema-4 run's, which acts on the ceiling: {warnings:?}"
        );
    }

    #[test]
    fn a_load_validates_the_captured_bytes_and_not_a_second_read_of_the_file() {
        let refusing = "[engine]\nmax_parallel = 3\n";
        let accepted = "[engine]\nmax_merge_repairs = 4\n";
        let path = scratch("abarefusing.toml", refusing);
        let captured = CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing()));

        fs::write(&path, accepted).expect("B, for the length of the validation");
        let mut warnings = Vec::new();
        let error = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect_err("the captured bytes are the ones that had to be validated");
        assert!(
            error.to_string().contains("max_parallel = 3"),
            "the transient file was validated in place of the captured one: {error}"
        );

        fs::write(&path, refusing).expect("A restored");
        assert_eq!(
            CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing())),
            captured,
            "the excursion is invisible to the confirmation, which is why the \
             validation is what had to see it"
        );

        let path = scratch("abaaccepted.toml", accepted);
        let captured = CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing()));
        fs::write(&path, refusing).expect("B, for the length of the validation");
        let cfg = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect("the captured config is loadable, whatever the file says now");
        assert_eq!(cfg.max_merge_repairs, 4, "and it is the captured one");
        fs::write(&path, accepted).expect("A restored");
        assert_eq!(
            CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing())),
            captured
        );
    }

    #[test]
    fn a_capture_covers_the_pools_file_as_well_as_the_repo_config() {
        let repo = scratch("capturedpools-config.toml", "[engine]\nshell = \"bash\"\n");
        let pools = scratch(
            "capturedpools-pools.toml",
            "[pools.one]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        );
        let captured = CapturedConfig::capture(Some(&repo), &hermetic(), Some(&pools));
        let machine = pools
            .parent()
            .expect("the pools file is in a directory")
            .join(MACHINE_SETTINGS);
        assert_eq!(
            captured.files().map(FileSnapshot::path).collect::<Vec<_>>(),
            vec![repo.as_path(), machine.as_path(), pools.as_path()],
            "the machine-level settings file beside the pools file is captured too, present or \
             not, so a run confirms it has not changed either"
        );

        fs::write(
            &pools,
            "[pools.two]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        )
        .expect("the transient pools file");
        let mut warnings = Vec::new();
        let cfg = load_captured(&captured, EngineLimits::Fresh, &mut warnings).expect("load");
        assert_eq!(
            cfg.pools
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["one"],
            "the pools that were captured are the pools that were parsed"
        );
    }

    #[test]
    fn a_blank_pool_name_is_refused() {
        let path = scratch(
            "blankname.toml",
            "[pools.\"\"]
kind = \"credits\"
agent = \"copilot\"
",
        );
        let mut warnings = Vec::new();
        let err = load(None, &hermetic(), Some(&path), &mut warnings)
            .expect_err("a blank pool name must error");
        assert!(err.to_string().contains("non-empty name"), "got: {err}");
    }

    #[test]
    fn an_absent_runner_section_is_the_unconfigured_host_runner() {
        let mut warnings = Vec::new();
        let cfg = load(None, &hermetic(), Some(&missing()), &mut warnings).expect("defaults");
        assert_eq!(cfg.runner.kind, RunnerKind::Host);
        assert_eq!(cfg.runner.image, None);
        assert!(cfg.runner.credential_volumes.is_empty());
        assert!(cfg.runner.mounts.is_empty());
        assert!(
            !cfg.runner.from_config,
            "an absent section reported itself as configured"
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn the_runner_section_parses_kind_image_volumes_and_mounts() {
        let raw: toml::Value = toml::from_str(
            r#"
kind = "container"
image = "upstroke/ci:3.2"
credential_volumes = { claude-code = "creds-cc", codex = "creds-cx" }
mounts = [
  { source = "/opt/toolchain", target = "/opt/toolchain" },
  { source = "/var/cache/models", target = "/models", read_only = false },
]
"#,
        )
        .expect("fixture parses as toml");
        let selection = read_runner(Some(raw), Path::new("upstroke.toml")).expect("parses");

        assert_eq!(selection.kind, RunnerKind::Container);
        assert_eq!(selection.image.as_deref(), Some("upstroke/ci:3.2"));
        assert_eq!(
            selection.credential_volumes,
            [
                ("claude-code".to_owned(), "creds-cc".to_owned()),
                ("codex".to_owned(), "creds-cx".to_owned()),
            ]
            .into_iter()
            .collect::<BTreeMap<_, _>>()
        );
        assert_eq!(
            selection.mounts,
            vec![
                RunnerMount {
                    source: PathBuf::from("/opt/toolchain"),
                    target: "/opt/toolchain".to_owned(),

                    read_only: true,
                },
                RunnerMount {
                    source: PathBuf::from("/var/cache/models"),
                    target: "/models".to_owned(),
                    read_only: false,
                },
            ]
        );
        assert!(selection.from_config);

        assert_eq!(
            selection
                .mounts
                .iter()
                .map(|mount| mount.read_only)
                .collect::<Vec<_>>(),
            vec![true, false]
        );
    }

    #[test]
    fn the_runner_section_refuses_every_shape_it_cannot_act_on() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "unknown key",
                "knid = \"container\"\n",
                "unknown key `knid` in [runner]",
            ),
            (
                "unknown kind",
                "kind = \"vm\"\n",
                "[runner] `kind = \"vm\"` is not recognized",
            ),
            (
                "host with an image",
                "kind = \"host\"\nimage = \"upstroke/ci:3.2\"\n",
                "[runner] `kind = \"host\"` with `image`",
            ),
            (
                "host with volumes and mounts",
                "credential_volumes = { claude-code = \"c\" }\nmounts = []\n",
                "with `credential_volumes`, `mounts`",
            ),
            (
                "container without an image",
                "kind = \"container\"\n",
                "[runner] `kind = \"container\"` without `image`",
            ),
            (
                "empty image",
                "kind = \"container\"\nimage = \"  \"\n",
                "[runner] `image` is empty",
            ),
            (
                "empty volume name",
                "kind = \"container\"\nimage = \"i\"\ncredential_volumes = { claude-code = \"\" }\n",
                "both the agent id and the volume name must be non-empty",
            ),
            (
                "empty mount target",
                "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"/a\", target = \"\" }]\n",
                "a mount has an empty `target`",
            ),
            (
                "empty mount source",
                "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"\", target = \"/b\" }]\n",
                "the mount at `/b` has an empty `source`",
            ),
            (
                "unknown mount key",
                "kind = \"container\"\nimage = \"i\"\nmounts = [{ source = \"/a\", target = \"/b\", ro = true }]\n",
                "[runner]:",
            ),
            ("not a table", "", "[runner]:"),
        ];

        let mut refused = 0;
        for (label, body, needle) in cases {
            let raw: toml::Value = if *label == "not a table" {
                toml::Value::String("container".to_owned())
            } else {
                toml::from_str(body).expect("fixture parses as toml")
            };
            let error = read_runner(Some(raw), Path::new("upstroke.toml"))
                .expect_err("this shape is refused");
            let UpstrokeError::Config { message, .. } = &error else {
                panic!("`{label}`: refused as {error:?}, not as a config error");
            };
            assert!(
                message.contains(needle),
                "`{label}`: the message does not name the problem: {message}"
            );
            refused += 1;
        }
        assert_eq!(refused, cases.len(), "every shape was driven");

        let ok: toml::Value =
            toml::from_str("kind = \"container\"\nimage = \"upstroke/ci:3.2\"\n").expect("toml");
        read_runner(Some(ok), Path::new("upstroke.toml")).expect("the base shape is accepted");
    }

    #[test]
    fn a_container_section_parses_into_the_selection_resolution_consumes() {
        use crate::runner::container::FakeRuntime;
        use crate::runner::container::resolve::{MountContext, resolve_container};
        use crate::runner::container::runtime::ContainerTrace;

        let raw: toml::Value = toml::from_str(
            r#"
kind = "container"
image = "upstroke/ci:3.2"
credential_volumes = { claude-code = "creds-cc" }
"#,
        )
        .expect("toml");
        let selection = read_runner(Some(raw), Path::new("upstroke.toml")).expect("parses");

        let runtime = FakeRuntime::new(ContainerTrace::off());
        runtime.add_image("sha256:abc", Some("sha256:def"));
        runtime.tag("upstroke/ci:3.2", "sha256:abc");
        runtime.add_volume("creds-cc");

        let policy =
            resolve_container(&runtime, &selection, &MountContext::unbound()).expect("resolves");
        let image = policy.image.as_ref().expect("image");
        assert_eq!(image.reference, "upstroke/ci:3.2", "from the TOML");
        assert_eq!(image.id, "sha256:abc", "from the runtime");
        assert_eq!(image.digest.as_deref(), Some("sha256:def"));
        assert_eq!(
            policy.credential_volumes.as_ref().expect("volumes")["claude-code"],
            "creds-cc",
            "from the TOML"
        );
        policy.completeness().expect("a complete record");

        let empty = FakeRuntime::new(ContainerTrace::off());
        resolve_container(&empty, &selection, &MountContext::unbound())
            .expect_err("a runtime holding nothing cannot resolve it");
    }

    #[test]
    fn the_legacy_refusal_is_about_the_kind_and_about_nothing_else() {
        for (limits, expected) in [
            (
                EngineLimits::Fresh,
                "is being created by the schema-1..3 engine",
            ),
            (
                EngineLimits::SequentialResume,
                "keeps the boundary it started with",
            ),
            (
                EngineLimits::SequentialResumeWithRecordedGates,
                "keeps the boundary it started with",
            ),
        ] {
            let container = RunnerSelection {
                kind: RunnerKind::Container,
                image: Some("upstroke/ci:3.2".to_owned()),
                credential_volumes: BTreeMap::new(),
                mounts: Vec::new(),
                from_config: true,
            };
            let host = RunnerSelection {
                kind: RunnerKind::Host,
                ..container.clone()
            };

            assert_eq!(
                RunnerSelection {
                    kind: container.kind,
                    ..host.clone()
                },
                container
            );

            let error =
                refuse_legacy_container_selection(&container, Path::new("upstroke.toml"), limits)
                    .expect_err("a container selection is refused");
            let UpstrokeError::Config { message, .. } = &error else {
                panic!("{limits:?}: refused as {error:?}");
            };
            assert!(
                message.contains("[runner] `kind = \"container\"` is refused"),
                "{limits:?}: {message}"
            );

            assert!(message.contains(expected), "{limits:?}: {message}");
            refuse_legacy_container_selection(&host, Path::new("upstroke.toml"), limits)
                .expect("a host selection is not refused");
        }
    }

    #[test]
    fn a_schema_4_reading_accepts_a_container_selection() {
        for limits in [EngineLimits::Topology, EngineLimits::TopologyResume] {
            let container = RunnerSelection {
                kind: RunnerKind::Container,
                image: Some("upstroke/ci:3.2".to_owned()),
                credential_volumes: BTreeMap::new(),
                mounts: Vec::new(),
                from_config: true,
            };
            refuse_legacy_container_selection(&container, Path::new("upstroke.toml"), limits)
                .expect("a schema-4 run selects the container boundary");
        }
    }

    #[test]
    fn a_schema_4_resume_compares_todays_gates_and_a_new_run_governs_by_them() {
        let path = scratch(
            "topologygates.toml",
            "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\ntimeout_sec = 900\n",
        );
        let mut warnings = Vec::new();
        load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::Topology,
            &mut warnings,
        )
        .expect_err("a run being created governs by today's gates and refuses the typo");

        let mut warnings = Vec::new();
        load_limits(
            Some(&path),
            &hermetic(),
            Some(&missing()),
            EngineLimits::TopologyResume,
            &mut warnings,
        )
        .expect("a schema-4 run records its gates, so today's file is compared, not obeyed");
        assert!(
            warnings.iter().any(|w| w.contains("`timeout_sec`")),
            "the unknown key is announced: {warnings:?}"
        );
    }

    struct Layers {
        _tree: crate::rundir::scratch_tree::ScratchTree,
        repo: PathBuf,
        machine_dir: PathBuf,
    }

    impl Layers {
        fn new(tag: &str, machine: Option<&str>, repo: Option<&str>) -> Self {
            let tree = tree(tag);
            let repo_dir = tree.path().join("repo");
            let machine_dir = tree.path().join("machine");
            for dir in [&repo_dir, &machine_dir] {
                fs::create_dir_all(dir).expect("a layer directory");
            }
            fs::write(machine_dir.join("pools.toml"), "# no pools\n").expect("the pools file");
            if let Some(text) = machine {
                fs::write(machine_dir.join(MACHINE_SETTINGS), text).expect("machine settings");
            }
            if let Some(text) = repo {
                fs::write(repo_dir.join("upstroke.toml"), text).expect("repo settings");
            }
            Self {
                _tree: tree,
                repo: repo_dir,
                machine_dir,
            }
        }

        fn machine_file(&self) -> PathBuf {
            self.machine_dir.join(MACHINE_SETTINGS)
        }

        fn repo_file(&self) -> PathBuf {
            self.repo.join("upstroke.toml")
        }

        fn load(&self, warnings: &mut Vec<String>) -> Result<Config, UpstrokeError> {
            load(
                None,
                &self.repo,
                Some(&self.machine_dir.join("pools.toml")),
                warnings,
            )
        }
    }

    #[test]
    fn machine_level_settings_apply_where_the_repository_is_silent_and_the_repository_wins() {
        let layers = Layers::new(
            "config-layers-merge",
            Some(
                "[engine]\nmax_parallel = 3\nmax_merge_repairs = 5\n\n[budgets]\nrun_usd = 20.0\n\n\
                 [routing.strategy]\nmode = \"value-max\"\n",
            ),
            Some("[engine]\nmax_merge_repairs = 4\n\n[budgets]\ntask_usd = 2.0\n"),
        );
        let mut warnings = Vec::new();
        let cfg = layers.load(&mut warnings).expect("both layers load");
        assert_eq!(
            cfg.max_parallel, 3,
            "the machine's, the repository is silent"
        );
        assert_eq!(cfg.max_merge_repairs, 4, "the repository's, both speak");
        assert_eq!(cfg.budgets.run_usd, Some(20.0));
        assert_eq!(cfg.budgets.task_usd, Some(2.0));
        assert_eq!(cfg.strategy.mode, "value-max");
        assert_eq!(cfg.machine_settings, Some(layers.machine_file()));
        assert_eq!(cfg.machine_dir, Some(layers.machine_dir.clone()));
        let said: Vec<&String> = warnings
            .iter()
            .filter(|warning| warning.starts_with("machine-level settings from "))
            .collect();
        assert_eq!(said.len(), 1, "{warnings:?}");
        let said = said[0];
        assert!(
            said.contains(&layers.machine_file().display().to_string())
                && said.contains(&layers.repo_file().display().to_string()),
            "the note names both files: {said}"
        );
        assert!(
            said.ends_with(": budgets.run_usd, engine.max_parallel, routing.strategy.mode"),
            "the note lists exactly what the machine file decided: {said}"
        );
    }

    #[test]
    fn a_repository_with_no_settings_file_takes_the_machine_level_ones_whole() {
        let layers = Layers::new(
            "config-layers-zero-config",
            Some("[engine]\nmax_parallel = 2\n\n[[gates]]\nname = \"test\"\ncmd = \"make test\"\n"),
            None,
        );
        let mut warnings = Vec::new();
        let cfg = layers
            .load(&mut warnings)
            .expect("the machine layer alone loads");
        assert_eq!(cfg.max_parallel, 2);
        assert_eq!(
            cfg.gates.as_deref().map(|gates| gates
                .iter()
                .map(|gate| gate.name.as_str())
                .collect::<Vec<_>>()),
            Some(vec!["test"])
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.ends_with(": engine.max_parallel, gates")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_repository_that_writes_gates_runs_its_own_and_none_of_the_machines() {
        let layers = Layers::new(
            "config-layers-gates",
            Some(
                "[[gates]]\nname = \"lint\"\ncmd = \"make lint\"\n\n[[gates]]\nname = \"test\"\n\
                 cmd = \"make test\"\n",
            ),
            Some("[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n"),
        );
        let mut warnings = Vec::new();
        let cfg = layers.load(&mut warnings).expect("both layers load");
        let names: Vec<&str> = cfg
            .gates
            .as_deref()
            .expect("gates are configured")
            .iter()
            .map(|gate| gate.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["check"],
            "an array is replaced whole, never appended to"
        );
        assert_eq!(
            cfg.machine_settings, None,
            "the machine file decided nothing here, so the run does not claim it did"
        );
        assert!(
            !warnings
                .iter()
                .any(|warning| warning.starts_with("machine-level settings from ")),
            "{warnings:?}"
        );
    }

    #[test]
    fn with_no_machine_level_file_nothing_is_layered_and_nothing_is_said() {
        let layers = Layers::new(
            "config-layers-absent",
            None,
            Some("[engine]\nmax_parallel = 2\n"),
        );
        let mut warnings = Vec::new();
        let cfg = layers
            .load(&mut warnings)
            .expect("the repository file loads");
        assert_eq!(cfg.max_parallel, 2);
        assert_eq!(cfg.machine_settings, None);
        assert_eq!(cfg.machine_dir, Some(layers.machine_dir.clone()));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_refused_machine_level_file_is_refused_under_its_own_name() {
        let layers = Layers::new(
            "config-layers-machine-typo",
            Some("[engin]\nmax_parallel = 3\n"),
            Some("[engine]\nmax_parallel = 2\n"),
        );
        let mut warnings = Vec::new();
        let error = layers
            .load(&mut warnings)
            .expect_err("a misspelled section is a typo in whichever file holds it");
        let UpstrokeError::Config { path, message } = &error else {
            panic!("a config error: {error}");
        };
        assert_eq!(path, &layers.machine_file());
        assert!(message.contains("engin"), "{message}");
        assert!(message.contains("machine-level settings file"), "{message}");
    }

    #[test]
    fn a_machine_level_file_must_be_a_valid_configuration_on_its_own() {
        let layers = Layers::new(
            "config-layers-machine-alone",
            Some("[runner]\nkind = \"container\"\n"),
            Some("[runner]\nimage = \"upstroke-dev:1\"\n"),
        );
        let mut warnings = Vec::new();
        let error = layers.load(&mut warnings).expect_err(
            "the machine file is what a repository with no settings of its own would run under",
        );
        let UpstrokeError::Config { path, message } = &error else {
            panic!("a config error: {error}");
        };
        assert_eq!(path, &layers.machine_file());
        assert!(message.contains("without `image`"), "{message}");
    }

    #[test]
    fn a_refusal_only_the_two_files_together_earn_names_both() {
        let layers = Layers::new(
            "config-layers-combination",
            Some("[runner]\nkind = \"container\"\nimage = \"upstroke-dev:1\"\n"),
            Some("[runner]\nkind = \"host\"\n"),
        );
        let mut warnings = Vec::new();
        let error = layers
            .load(&mut warnings)
            .expect_err("a host runner with the machine file's image is neither file's intent");
        let UpstrokeError::Config { path, message } = &error else {
            panic!("a config error: {error}");
        };
        assert_eq!(path, &layers.repo_file());
        assert!(
            message.contains("the host runner has no image"),
            "{message}"
        );
        assert!(
            message.contains(&layers.machine_file().display().to_string()),
            "the refusal says a second file is involved: {message}"
        );
    }

    #[test]
    fn a_warning_about_a_machine_level_key_names_the_machine_file_once() {
        let layers = Layers::new(
            "config-layers-warning",
            Some("[routing]\nfixx = { chain = [\"small\"] }\n"),
            Some("[routing]\nimplment = { chain = [\"mid\"] }\n"),
        );
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("unknown kinds only warn");
        let about = |kind: &str| -> Vec<&String> {
            warnings
                .iter()
                .filter(|warning| warning.contains(&format!("unknown routing kind `{kind}`")))
                .collect()
        };
        let machine = about("fixx");
        assert_eq!(machine.len(), 1, "{warnings:?}");
        assert!(
            machine[0].contains(&layers.machine_file().display().to_string()),
            "a key the machine file wrote is reported against the machine file: {warnings:?}"
        );
        let repo = about("implment");
        assert_eq!(repo.len(), 1, "{warnings:?}");
        assert!(
            repo[0].contains(&layers.repo_file().display().to_string()),
            "{warnings:?}"
        );
    }

    #[test]
    fn replaced_routing_records_no_comparison_text() {
        let mut machine = String::from("[routing]\n\"$__toml_private_datetime\" = '2000-01-01'\n");
        for i in 0..64 {
            machine.push_str(&format!("{}{i:04} = 1\n", "q".repeat(61)));
        }
        let layers = Layers::new(
            "review-replaced-routing",
            Some(&machine),
            Some("[routing]\n"),
        );
        let mut warnings = Vec::new();
        let work = comparison_work_of(&layers, EngineLimits::Topology, &mut warnings);
        assert_eq!(warnings.len(), 65);
        assert!(
            warnings
                .iter()
                .all(|w| w.contains(&layers.machine_file().display().to_string()))
        );
        assert_eq!(work, (0, 0));
    }

    #[test]
    fn a_refused_merge_needs_no_whole_key_texts() {
        let machine = "[engine]\nshell = 'not-a-shell'\n";
        let repo = format!(
            "[routing]\n{} = 1\n[capacity]\nscope = 'invalid'\n",
            "r".repeat(65)
        );
        let layers = Layers::new("review-refused-merge", Some(machine), Some(&repo));
        let mut warnings = Vec::new();
        let work = interpretations::comparison_work(|| {
            let error = layers
                .load(&mut warnings)
                .expect_err("the invalid scope refuses the merge");
            assert!(error.to_string().contains("scope"));
        });
        assert!(warnings.is_empty());
        assert_eq!(work, (0, 0));
    }

    fn interpretations_of(layers: &Layers, warnings: &mut Vec<String>) -> usize {
        interpretations::counted(|| {
            layers.load(warnings).expect("both layers load");
        })
    }

    #[test]
    fn a_layered_load_is_interpreted_twice_when_neither_file_warns() {
        let layers = Layers::new(
            "config-layers-quiet-count",
            Some("[engine]\nmax_parallel = 3\n"),
            Some("[budgets]\ntask_usd = 2.0\n"),
        );
        let mut warnings = Vec::new();
        let interpretations = interpretations_of(&layers, &mut warnings);
        assert!(
            warnings
                .iter()
                .all(|warning| warning.starts_with("machine-level settings from ")),
            "neither file warns: {warnings:?}"
        );
        assert_eq!(
            interpretations, 2,
            "the machine file alone, then the merge: nothing is interpreted a third time"
        );
    }

    #[test]
    fn a_layered_load_is_interpreted_twice_when_both_files_warn() {
        let layers = Layers::new(
            "config-layers-warned-count",
            Some("[routing]\nfixx = { chain = [\"small\"] }\n"),
            Some(
                "[routing]\nimplment = { chain = [\"mid\"] }\n\n\
                 [[routing.overrides]]\npaths = [\"*.rs\"]\nstart_at = \"mid\"\n",
            ),
        );
        let mut warnings = Vec::new();
        let interpretations = interpretations_of(&layers, &mut warnings);
        for kind in ["fixx", "implment"] {
            let about = format!("unknown routing kind `{kind}`");
            assert_eq!(
                warnings
                    .iter()
                    .filter(|warning| warning.contains(&about))
                    .count(),
                1,
                "each file warns once: {warnings:?}"
            );
        }
        assert_eq!(
            interpretations, 2,
            "the machine file alone, then the merge: each warning's whole-key text is recorded \
             there, so nothing is interpreted a third time"
        );
    }

    fn comparison_work_of(
        layers: &Layers,
        limits: EngineLimits,
        warnings: &mut Vec<String>,
    ) -> (usize, usize) {
        interpretations::comparison_work(|| {
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                warnings,
            )
            .expect("the settings load");
        })
    }

    #[test]
    fn a_warning_whose_words_after_its_file_differ_is_kept() {
        let layers = Layers::new(
            "s11-words-after-file",
            Some("[engine]\nmax_per_pool = 9\n"),
            Some("[engine]\nmax_parallel = 2\n"),
        );
        let mut warnings = Vec::new();
        comparison_work_of(&layers, EngineLimits::SequentialResume, &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("max_per_pool = 9") && w.ends_with("(default 2)")),
            "the merge's warning differs from the machine file's only after the file, so it is kept: {warnings:?}"
        );
    }

    #[test]
    fn a_file_loaded_alone_makes_no_whole_key_text() {
        let key = "q".repeat(65);
        let gate = "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n";
        let repo = format!("[routing]\n{key} = {{}}\n\n{gate}{key} = 1\n");
        let layers = Layers::new("config-alone-no-whole-text", None, Some(&repo));
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let work = comparison_work_of(&layers, limits, &mut warnings);
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.starts_with("unknown routing kind ")),
                "the routing kind is warned about: {warnings:?}"
            );
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.starts_with("[[gates]] entry ")),
                "the gate's key is warned about: {warnings:?}"
            );
            assert_eq!(
                work,
                (0, 0),
                "a file loaded alone is compared with nothing, so no whole-key text is made"
            );
        }
    }

    #[test]
    fn a_layered_load_compares_only_when_both_files_warn() {
        let pin =
            "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n";
        let long_kind = |key: &str| format!("[routing]\n{} = {{}}\n", key.repeat(65));

        let machine_only = Layers::new(
            "config-compare-machine-only",
            Some(&pin.repeat(2)),
            Some("pins = []\n"),
        );
        let mut warnings = Vec::new();
        let work = comparison_work_of(&machine_only, EngineLimits::Topology, &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("duplicate pin for tier ")),
            "the machine file warns: {warnings:?}"
        );
        assert_eq!(
            work,
            (0, 0),
            "the merge is quiet: it records no whole-key text and nothing is compared"
        );

        let repo_only = Layers::new(
            "config-compare-repo-only",
            Some("[engine]\nmax_parallel = 3\n"),
            Some(&long_kind("r")),
        );
        let mut warnings = Vec::new();
        let work = comparison_work_of(&repo_only, EngineLimits::Topology, &mut warnings);
        let repo_file = repo_only.repo_file().display().to_string();
        assert!(
            warnings.iter().any(|warning| {
                warning.starts_with("unknown routing kind ") && warning.contains(&repo_file)
            }),
            "the repository's file warns: {warnings:?}"
        );
        assert_eq!(
            work,
            (0, 0),
            "the machine file is quiet: the merge records no whole-key text, nothing is compared"
        );

        let both = Layers::new(
            "config-compare-both",
            Some(&long_kind("m")),
            Some(&long_kind("r")),
        );
        let mut warnings = Vec::new();
        let work = comparison_work_of(&both, EngineLimits::Topology, &mut warnings);
        assert_eq!(
            warnings
                .iter()
                .filter(|warning| warning.starts_with("unknown routing kind "))
                .count(),
            2,
            "each file keeps its warning: {warnings:?}"
        );
        assert_eq!(
            work,
            (3, 1),
            "the machine file's kind, then both kinds in the merge, are recorded and compared once"
        );
    }

    #[test]
    fn a_short_routing_kind_on_a_quiet_merge_makes_no_whole_key_text() {
        let key = "q".repeat(64);
        let machine =
            format!("[routing]\n\"$__toml_private_datetime\" = '2000-01-01'\n{key} = 1\n");
        let layers = Layers::new(
            "config-short-kind-quiet-merge",
            Some(&machine),
            Some("[routing]\n"),
        );
        let mut warnings = Vec::new();
        let work = comparison_work_of(&layers, EngineLimits::Topology, &mut warnings);
        let machine_file = layers.machine_file().display().to_string();
        assert!(
            warnings.iter().any(|warning| {
                warning.starts_with(&format!("unknown routing kind `{key}`"))
                    && warning.contains(&machine_file)
            }),
            "the machine file's kind of 64 characters is shown whole: {warnings:?}"
        );
        assert_eq!(
            work,
            (0, 0),
            "a kind shown whole needs no record, so a quiet merge leaves none unused"
        );
    }

    #[test]
    fn a_short_routing_kind_on_a_refused_merge_makes_no_whole_key_text() {
        let key = "q".repeat(64);
        let layers = Layers::new(
            "config-short-kind-refused-merge",
            Some(&format!("[routing]\n{key} = 1\n")),
            Some("[routing]\nimplment = 1\n\n[capacity]\nscope = 'invalid'\n"),
        );
        let mut warnings = Vec::new();
        let work = interpretations::comparison_work(|| {
            let refused = layers
                .load(&mut warnings)
                .expect_err("the repository's scope refuses the merge");
            assert!(refused.to_string().contains("scope"), "{refused}");
        });
        assert_eq!(
            work,
            (0, 0),
            "kinds shown whole need no record, so a refused merge leaves none unused"
        );
    }

    #[test]
    fn an_empty_gate_entry_on_a_quiet_merge_makes_no_whole_key_text() {
        let layers = Layers::new(
            "config-empty-gate-quiet-merge",
            Some("gates = [{}]\n"),
            Some("gates = []\n"),
        );
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let work = comparison_work_of(&layers, limits, &mut warnings);
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.starts_with("[[gates]] entry 1 is missing ")),
                "the machine file's entry is warned about: {warnings:?}"
            );
            assert_eq!(
                work,
                (0, 0),
                "a warning naming no key needs no record, so a quiet merge leaves none unused"
            );
        }
    }

    #[test]
    fn an_empty_gate_entry_on_a_refused_merge_makes_no_whole_key_text() {
        let layers = Layers::new(
            "config-empty-gate-refused-merge",
            Some("gates = [{}]\n"),
            Some("[capacity]\nscope = 'invalid'\n"),
        );
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let work = interpretations::comparison_work(|| {
                let refused = load_with(
                    None,
                    &layers.repo,
                    Some(&layers.machine_dir.join("pools.toml")),
                    &|_| true,
                    limits,
                    &mut warnings,
                )
                .expect_err("the repository's scope refuses the merge");
                assert!(refused.to_string().contains("scope"), "{refused}");
            });
            assert_eq!(
                work,
                (0, 0),
                "a warning naming no key needs no record, so a refused merge leaves none unused"
            );
        }
    }

    #[test]
    fn an_unknown_routing_kind_past_sixty_four_characters_is_redacted_in_its_warning() {
        let pasted = format!("github_pat_{}", "Z".repeat(54));
        let repo = format!("[routing]\n{pasted} = {{ chain = [\"small\"] }}\n");
        let layers = Layers::new("config-layers-long-routing-kind", None, Some(&repo));
        let mut warnings = Vec::new();
        assert!(
            layers.load(&mut warnings).is_ok(),
            "[routing]: an unknown routing kind must load with a warning"
        );
        let redacted = "unknown routing kind `<redacted: 65 characters>`";
        assert!(
            warnings.iter().any(|warning| warning.contains(redacted)),
            "[routing]: a kind past 64 characters must be redacted to its length"
        );
        assert!(
            !warnings.iter().any(|warning| warning.contains(&pasted)),
            "[routing]: a kind past 64 characters must not be repeated"
        );
    }

    #[test]
    fn distinct_long_keys_of_one_length_keep_a_warning_for_each_file() {
        let machine_key = "m".repeat(65);
        let repo_key = "r".repeat(65);
        let layers = Layers::new(
            "config-layers-equal-length-routing",
            Some(&format!("[routing]\n{machine_key} = {{}}\n")),
            Some(&format!("[routing]\n{repo_key} = {{}}\n")),
        );
        let mut warnings = Vec::new();
        assert!(
            layers.load(&mut warnings).is_ok(),
            "[routing]: an unknown routing kind in either file must load with a warning"
        );
        for file in [layers.machine_file(), layers.repo_file()] {
            let ending = format!(" in {} (ignored)", file.display());
            let about = warnings
                .iter()
                .filter(|warning| {
                    warning.starts_with("unknown routing kind ") && warning.ends_with(&ending)
                })
                .count();
            assert!(
                about == 1,
                "[routing]: each file keeps exactly one warning for its own kind"
            );
        }
        assert!(
            !warnings
                .iter()
                .any(|warning| warning.contains(&machine_key) || warning.contains(&repo_key)),
            "[routing]: a kind past 64 characters must not be repeated"
        );

        let gate = "[[gates]]\nname = \"check\"\ncmd = \"cargo check\"\n";
        let layers = Layers::new(
            "config-layers-equal-length-gates",
            Some(&format!("{gate}{machine_key} = 1\n")),
            Some(&format!("{gate}{repo_key} = 1\n")),
        );
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            let loaded = load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            );
            assert!(
                loaded.is_ok(),
                "[[gates]]: a resume that compares the gates must load with a warning"
            );
            for file in [layers.machine_file(), layers.repo_file()] {
                let shown = file.display().to_string();
                let about = warnings
                    .iter()
                    .filter(|warning| warning.contains("[[gates]]") && warning.contains(&shown))
                    .count();
                assert!(
                    about == 1,
                    "[[gates]]: each file keeps exactly one warning for its own entry"
                );
            }
            assert!(
                !warnings
                    .iter()
                    .any(|warning| warning.contains(&machine_key) || warning.contains(&repo_key)),
                "[[gates]]: a key past 64 characters must not be repeated"
            );
        }
    }

    #[test]
    fn a_long_machine_level_key_is_redacted_in_every_warning_and_warned_once() {
        let pasted = format!("github_pat_{}", "Z".repeat(54));
        let machine = format!("[routing]\n{pasted} = {{ chain = [\"small\"] }}\n");
        let layers = Layers::new("config-layers-long-machine-key", Some(&machine), Some(""));
        let mut warnings = Vec::new();
        assert!(
            layers.load(&mut warnings).is_ok(),
            "[routing]: an unknown routing kind in the machine file must load with a warning"
        );
        assert!(
            !warnings.iter().any(|warning| warning.contains(&pasted)),
            "[routing]: a kind past 64 characters must not be repeated"
        );
        assert!(
            warnings.iter().any(|warning| {
                warning.starts_with("machine-level settings from ")
                    && warning.contains("routing.<redacted: 71 characters>")
            }),
            "[routing]: the machine-level note must name the path by its length alone"
        );
        let about: Vec<&String> = warnings
            .iter()
            .filter(|warning| warning.starts_with("unknown routing kind "))
            .collect();
        assert!(
            about.len() == 1,
            "[routing]: a kind the machine file wrote must be warned about once"
        );
        assert!(
            about[0].contains(&layers.machine_file().display().to_string()),
            "[routing]: the warning must name the machine file"
        );
    }

    #[test]
    fn a_repository_gate_type_warning_survives_a_machine_date() {
        let layers = Layers::new(
            "pr478-date-and-string",
            Some("gates = 2026-01-02\n"),
            Some("gates = \"mistyped\"\n"),
        );
        let repo = layers.repo_file().display().to_string();
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("recorded gates allow malformed current settings");
            assert!(
                warnings
                    .iter()
                    .any(|w| w.contains("found a string") && w.contains(&repo)),
                "{limits:?}: {warnings:?}"
            );
        }
    }

    #[test]
    fn the_machine_level_note_names_a_long_dotted_path_by_its_length_alone() {
        let k40 = "k".repeat(40);
        let l40 = "l".repeat(40);
        let note = "machine-level settings from ";

        let layers = Layers::new(
            "dotted-note-routing",
            Some(&format!("[routing]\n{k40}.{l40} = 1\n")),
            Some(""),
        );
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            EngineLimits::Fresh,
            &mut warnings,
        )
        .expect("an unknown routing kind in the machine file loads with a warning");
        let machine = layers.machine_file().display().to_string();
        let repo = layers.repo_file().display().to_string();
        let expected =
            format!("{note}{machine} apply beneath {repo}: routing.<redacted: 81 characters>");
        let notes: Vec<&String> = warnings.iter().filter(|w| w.starts_with(note)).collect();
        assert!(
            notes == vec![&expected],
            "[routing]: the machine-level note must name the dotted path by its length alone"
        );
        let outside = |w: &String| w.replace(&machine, "").replace(&repo, "");
        assert!(
            !warnings.iter().any(|w| outside(w).contains(&l40)),
            "[routing]: no warning may repeat the dotted path outside the two files' paths"
        );

        let layers = Layers::new(
            "dotted-note-gates",
            Some(&format!("[gates]\n{k40}.{l40} = 1\n")),
            Some(""),
        );
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("recorded gates allow malformed current settings");
            let machine = layers.machine_file().display().to_string();
            let repo = layers.repo_file().display().to_string();
            let expected =
                format!("{note}{machine} apply beneath {repo}: gates.<redacted: 81 characters>");
            let notes: Vec<&String> = warnings.iter().filter(|w| w.starts_with(note)).collect();
            assert!(
                notes == vec![&expected],
                "{limits:?}: the machine-level note must name the dotted path by its length alone"
            );
            let outside = |w: &String| w.replace(&machine, "").replace(&repo, "");
            assert!(
                !warnings.iter().any(|w| {
                    let w = outside(w);
                    w.contains(&k40) || w.contains(&l40)
                }),
                "{limits:?}: no warning may repeat the dotted path outside the two files' paths"
            );
        }
    }

    #[test]
    fn a_machine_typo_is_warned_about_once_when_only_the_text_reading_loads() {
        let layers = Layers::new(
            "pr478-machine-typo",
            Some("[routing]\nfixx = {}\nstrategy = [\"conserve\", 0.1, \"extra\"]\n"),
            Some("[routing.strategy]\nmode = \"conserve\"\n"),
        );
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            EngineLimits::Topology,
            &mut warnings,
        )
        .expect("accepted configuration");
        let count = warnings
            .iter()
            .filter(|w| w.contains("unknown routing kind `fixx`"))
            .count();
        assert_eq!(count, 1, "{warnings:?}");
    }

    #[test]
    fn a_machine_key_holding_the_machine_files_path_is_warned_about_once() {
        let layers = Layers::new("s11-machine-path-key", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let mut routing = toml::Table::new();
        routing.insert(machine_file.clone(), toml::Value::Integer(1));
        let mut settings = toml::Table::new();
        settings.insert("routing".to_owned(), toml::Value::Table(routing));
        fs::write(layers.machine_file(), settings.to_string()).expect("machine settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        let kinds: Vec<&String> = warnings
            .iter()
            .filter(|w| w.starts_with("unknown routing kind "))
            .collect();
        assert_eq!(
            kinds.len(),
            1,
            "the machine file's kind is warned about once: {warnings:?}"
        );
        assert!(
            kinds
                .iter()
                .all(|w| w.ends_with(&format!(" in {machine_file} (ignored)"))),
            "and against the machine file: {warnings:?}"
        );
    }

    #[test]
    fn a_machine_value_holding_the_machine_files_path_is_warned_about_once() {
        let layers = Layers::new("s11-machine-path-value", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let shell = toml::Value::String(machine_file.clone()).to_string();
        fs::write(
            layers.machine_file(),
            format!("[engine]\nshell = {shell}\n"),
        )
        .expect("machine settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        let about = format!("unknown [engine] shell `{machine_file}` in {machine_file} ");
        assert_eq!(
            warnings
                .iter()
                .filter(|w| w.starts_with("unknown [engine] shell "))
                .count(),
            1,
            "the machine file's shell is warned about once: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.starts_with(&about)),
            "and against the machine file: {warnings:?}"
        );
    }

    #[test]
    fn a_repository_value_holding_its_own_path_keeps_its_warning() {
        let layers = Layers::new("s11-own-path-value", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let repo_file = layers.repo_file().display().to_string();
        let machine_shell = toml::Value::String(format!("x{machine_file}")).to_string();
        let repo_shell = toml::Value::String(format!("x{repo_file}")).to_string();
        fs::write(
            layers.machine_file(),
            format!("[engine]\nshell = {machine_shell}\n"),
        )
        .expect("machine settings");
        fs::write(
            layers.repo_file(),
            format!("[engine]\nshell = {repo_shell}\n"),
        )
        .expect("repo settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        for file in [&machine_file, &repo_file] {
            let about = format!("unknown [engine] shell `x{file}` in {file} ");
            assert_eq!(
                warnings.iter().filter(|w| w.starts_with(&about)).count(),
                1,
                "each file's own shell is warned about once: {warnings:?}"
            );
        }
    }

    #[test]
    fn every_warning_site_of_a_machine_level_file_is_given_once() {
        let pin =
            "[[pins]]\ntier = \"mid\"\nagent = \"claude-code\"\nmodel = \"claude-sonnet-5\"\n";
        let sites = [
            (
                "unknown routing kind ",
                "[routing]\nimplment = 1\n".to_owned(),
                EngineLimits::Topology,
            ),
            (
                "unknown routing strategy mode ",
                "[routing.strategy]\nmode = 'nope'\n".to_owned(),
                EngineLimits::Topology,
            ),
            (
                "duplicate pin for tier ",
                pin.repeat(2),
                EngineLimits::Topology,
            ),
            (
                "today's `gates` in ",
                "gates = 1\n".to_owned(),
                EngineLimits::TopologyResume,
            ),
            (
                "[[gates]] entry 1 (`check`) has unknown key ",
                "[[gates]]\nname = 'check'\ncmd = 'noop'\nextra = 1\n".to_owned(),
                EngineLimits::SequentialResumeWithRecordedGates,
            ),
            (
                "unknown [engine] shell ",
                "[engine]\nshell = 'nope'\n".to_owned(),
                EngineLimits::Topology,
            ),
            (
                "[engine] `max_parallel = 3` in ",
                "[engine]\nmax_parallel = 3\n".to_owned(),
                EngineLimits::SequentialResume,
            ),
            (
                "[engine] `max_merge_repairs = 5` in ",
                "[engine]\nmax_merge_repairs = 5\n".to_owned(),
                EngineLimits::Fresh,
            ),
        ];
        for (site, (opening, machine, limits)) in sites.into_iter().enumerate() {
            let layers = Layers::new(&format!("s11-site-{site}"), Some(&machine), Some(""));
            let machine_file = layers.machine_file().display().to_string();
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("both layers load");
            let given: Vec<&String> = warnings.iter().filter(|w| w.starts_with(opening)).collect();
            assert_eq!(given.len(), 1, "`{opening}` is given once: {warnings:?}");
            assert!(
                given.iter().all(|w| w.contains(&machine_file)),
                "`{opening}` is given against the machine file: {warnings:?}"
            );
        }
    }

    #[test]
    fn distinct_gate_key_lists_keep_the_repository_warning() {
        let middle = "b".repeat(57);
        let gate = |first: &str, second: &str| {
            format!("[[gates]]\nname = 'check'\ncmd = 'noop'\n'{first}' = 1\n'{second}' = 2\n")
        };
        let machine = gate("alpha", &format!("{middle}`, `zebra"));
        let repo = gate(&format!("alpha`, `{middle}"), "zebra");
        let layers = Layers::new("pr478-joined-keys", Some(&machine), Some(&repo));
        let mut warnings = Vec::new();
        load_with(
            None,
            &layers.repo,
            Some(&layers.machine_dir.join("pools.toml")),
            &|_| true,
            EngineLimits::TopologyResume,
            &mut warnings,
        )
        .expect("recorded gates allow unknown keys");
        let file = layers.repo_file().display().to_string();
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("unknown key") && w.contains(&file)),
            "{warnings:?}"
        );
    }

    #[test]
    fn distinct_gate_key_lists_keep_both_files_warnings() {
        for middle in ["b".to_owned(), "b".repeat(57)] {
            for cmd in ["cmd = 'noop'\n", ""] {
                let gate = |first: &str, second: &str| {
                    format!("[[gates]]\nname = 'check'\n{cmd}'{first}' = 1\n'{second}' = 2\n")
                };
                let machine = gate("alpha", &format!("{middle}`, `zebra"));
                let repo = gate(&format!("alpha`, `{middle}"), "zebra");
                let layers = Layers::new(
                    &format!("s11-joined-keys-{}-{}", middle.len(), cmd.len()),
                    Some(&machine),
                    Some(&repo),
                );
                for limits in [
                    EngineLimits::TopologyResume,
                    EngineLimits::SequentialResumeWithRecordedGates,
                ] {
                    let mut warnings = Vec::new();
                    load_with(
                        None,
                        &layers.repo,
                        Some(&layers.machine_dir.join("pools.toml")),
                        &|_| true,
                        limits,
                        &mut warnings,
                    )
                    .expect("recorded gates allow unknown keys");
                    for file in [layers.machine_file(), layers.repo_file()] {
                        let file = file.display().to_string();
                        assert_eq!(
                            warnings
                                .iter()
                                .filter(|w| w.contains("unknown key") && w.contains(&file))
                                .count(),
                            1,
                            "each file's gate entry is warned about once: {warnings:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn gate_key_lists_with_one_first_name_keep_both_files_warnings() {
        for cmd in ["cmd = 'noop'\n", ""] {
            let machine =
                format!("[[gates]]\nname = 'check'\n{cmd}'alpha' = 1\n'b`, `zebra' = 2\n");
            let repo =
                format!("[[gates]]\nname = 'check'\n{cmd}'alpha' = 1\n'b' = 2\n'zebra' = 3\n");
            let layers = Layers::new(
                &format!("s11-one-first-key-{}", cmd.len()),
                Some(&machine),
                Some(&repo),
            );
            for limits in [
                EngineLimits::TopologyResume,
                EngineLimits::SequentialResumeWithRecordedGates,
            ] {
                let mut warnings = Vec::new();
                load_with(
                    None,
                    &layers.repo,
                    Some(&layers.machine_dir.join("pools.toml")),
                    &|_| true,
                    limits,
                    &mut warnings,
                )
                .expect("recorded gates allow unknown keys");
                for file in [layers.machine_file(), layers.repo_file()] {
                    let file = file.display().to_string();
                    assert_eq!(
                        warnings
                            .iter()
                            .filter(|w| w.contains("unknown key") && w.contains(&file))
                            .count(),
                        1,
                        "each file's gate entry is warned about once: {warnings:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_gate_keys_value_is_not_compared() {
        let gate = |value: u8| format!("[[gates]]\nname = 'check'\ncmd = 'noop'\ntypo = {value}\n");
        let layers = Layers::new("s11-gate-key-value", Some(&gate(1)), Some(&gate(2)));
        let machine_file = layers.machine_file().display().to_string();
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("recorded gates allow unknown keys");
            let given: Vec<&String> = warnings
                .iter()
                .filter(|w| w.contains("unknown key"))
                .collect();
            assert_eq!(
                given.len(),
                1,
                "the entry's unknown key is warned about once: {warnings:?}"
            );
            assert!(
                given.iter().all(|w| w.contains(&machine_file)),
                "and against the machine file: {warnings:?}"
            );
        }
    }

    #[test]
    fn a_pools_file_in_the_repository_root_makes_one_layer_not_two() {
        let tree = tree("config-layers-same-file");
        let repo = tree.path().to_path_buf();
        fs::write(repo.join("upstroke.toml"), "[engine]\nmax_parallel = 2\n").expect("settings");
        fs::write(repo.join("pools.toml"), "# no pools\n").expect("pools");
        let captured = CapturedConfig::capture(None, &repo, Some(&repo.join("pools.toml")));
        assert_eq!(
            captured.machine, None,
            "the settings file beside this pools file is the repository's own"
        );
        let mut warnings = Vec::new();
        let cfg = load_captured(&captured, EngineLimits::Topology, &mut warnings).expect("load");
        assert_eq!(cfg.max_parallel, 2);
        assert_eq!(cfg.machine_settings, None);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn capacity_scope_defaults_to_the_machine_and_either_file_may_set_it() {
        let unset = Layers::new("config-scope-unset", None, None);
        let mut warnings = Vec::new();
        assert_eq!(
            unset.load(&mut warnings).expect("load").capacity_scope,
            capacity::Scope::Machine
        );

        let machine_only = Layers::new(
            "config-scope-machine",
            Some("[capacity]\nscope = \"repo\"\n"),
            None,
        );
        assert_eq!(
            machine_only
                .load(&mut warnings)
                .expect("load")
                .capacity_scope,
            capacity::Scope::Repo
        );

        let overridden = Layers::new(
            "config-scope-overridden",
            Some("[capacity]\nscope = \"repo\"\n"),
            Some("[capacity]\nscope = \"machine\"\n"),
        );
        assert_eq!(
            overridden.load(&mut warnings).expect("load").capacity_scope,
            capacity::Scope::Machine
        );
    }

    #[test]
    fn a_capacity_section_refuses_an_unknown_scope_and_an_unknown_key() {
        for (body, expected) in [
            (
                "[capacity]\nscope = \"global\"\n",
                "`scope = \"global\"` is not recognized",
            ),
            (
                "[capacity]\nscop = \"repo\"\n",
                "unknown key `scop` in [capacity]",
            ),
            ("capacity = \"repo\"\n", "[capacity]:"),
            ("[capacity]\nscope = 3\n", "[capacity]:"),
        ] {
            let captured = CapturedConfig {
                repo: FileSnapshot {
                    path: PathBuf::from("upstroke.toml"),
                    required: true,
                    content: Ok(Some(body.as_bytes().to_vec())),
                },
                machine: None,
                pools: None,
            };
            let mut warnings = Vec::new();
            let error = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
                .expect_err("a scope nobody can act on is refused, not defaulted");
            assert!(
                error.to_string().contains(expected),
                "{body:?} should say {expected:?}: {error}"
            );
        }
    }

    fn pool_from(body: &str, warnings: &mut Vec<String>) -> Result<Pool, UpstrokeError> {
        let tree = tree("config-usage-keys");
        let pools = tree.path().join("pools.toml");
        fs::write(&pools, body).expect("the pools file");
        load(None, tree.path(), Some(&pools), warnings).map(|mut cfg| {
            assert_eq!(cfg.pools.len(), 1, "one pool in the fixture");
            cfg.pools.remove(0)
        })
    }

    const API_POOL: &str = "[pools.api]\nkind = \"api-key\"\nagent = \"claude-code\"\n";

    #[test]
    fn a_pool_that_names_a_usage_provider_reads_it_and_its_sources_say_so() {
        let mut warnings = Vec::new();
        let pool = pool_from(
            &format!(
                "{API_POOL}sources = [\"signals\", \"self\"]\nusage_provider = \"anthropic-cost\"\n\
                 usage_token_env = \"ANTHROPIC_ADMIN_KEY\"\n"
            ),
            &mut warnings,
        )
        .expect("the usage keys parse");
        assert_eq!(
            pool.usage,
            Some(capacity::UsageSource {
                provider: capacity::UsageProvider::AnthropicCost,
                token_env: Some("ANTHROPIC_ADMIN_KEY".to_owned()),
                account: None,
            })
        );
        assert_eq!(
            pool.sources,
            vec![
                Source::Signals,
                Source::SelfMetered,
                Source::ProviderEndpoint
            ],
            "naming a provider is what turns the source on; it is not listed twice"
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        let listed = pool_from(
            &format!(
                "{API_POOL}sources = [\"provider-endpoint\", \"signals\"]\n\
                 usage_provider = \"openai-cost\"\nusage_token_env = \"_K1\"\n"
            ),
            &mut warnings,
        )
        .expect("an operator may list the source as well");
        assert_eq!(
            listed.sources,
            vec![Source::ProviderEndpoint, Source::Signals]
        );
        assert_eq!(
            listed.usage.map(|usage| usage.provider),
            Some(capacity::UsageProvider::OpenaiCost)
        );
    }

    #[test]
    fn a_pool_with_no_usage_provider_is_exactly_what_it_was() {
        let mut warnings = Vec::new();
        let pool = pool_from(API_POOL, &mut warnings).expect("a plain pool");
        assert_eq!(pool.usage, None);
        assert!(!pool.sources.contains(&Source::ProviderEndpoint));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn an_unknown_usage_provider_is_refused_naming_the_accepted_ones() {
        for written in ["claude-subscription", "OpenAI-Cost", " openai-cost", ""] {
            let mut warnings = Vec::new();
            let error = pool_from(
                &format!("{API_POOL}usage_provider = \"{written}\"\n"),
                &mut warnings,
            )
            .expect_err("an endpoint this build does not know is not silently never asked");
            let message = error.to_string();
            assert!(
                message.contains(&format!(
                    "`usage_provider = \"{written}\"` is not recognized"
                )),
                "{message}"
            );
            for accepted in capacity::UsageProvider::ACCEPTED {
                assert!(message.contains(accepted), "{accepted}: {message}");
            }
        }
    }

    #[test]
    fn a_credential_written_where_its_variables_name_belongs_is_refused_and_not_repeated() {
        for written in [
            "sk-ant-admin01-NOT-A-REAL-KEY",
            "Bearer abc",
            "1TOKEN",
            "",
            "A B",
            "TOKEN=abc",
        ] {
            let mut warnings = Vec::new();
            let error = pool_from(
                &format!(
                    "{API_POOL}usage_provider = \"anthropic-cost\"\nusage_token_env = \"{written}\"\n"
                ),
                &mut warnings,
            )
            .expect_err("only a variable's name belongs in the pools file");
            let message = error.to_string();
            assert!(
                message.contains("NAME of an environment variable"),
                "{message}"
            );
            assert!(
                written.is_empty() || !message.contains(written),
                "the refusal must not repeat what may be the credential: {message}"
            );
        }
    }

    #[test]
    fn a_usage_account_is_a_name_and_is_asked_for_only_where_the_provider_reads_one() {
        let github = |account: &str| {
            format!(
                "[pools.copilot]\nkind = \"credits\"\nagent = \"copilot\"\n\
                 usage_provider = \"github-ai-credits\"\nusage_token_env = \"GH_PLAN_TOKEN\"\n{account}"
            )
        };
        let mut warnings = Vec::new();
        let pool = pool_from(&github("usage_account = \"octo-cat_1.x\"\n"), &mut warnings)
            .expect("a GitHub login is a name");
        assert_eq!(
            pool.usage.and_then(|usage| usage.account).as_deref(),
            Some("octo-cat_1.x")
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        for bad in ["octo/cat", "octo cat", "../octo", "-octo", "octo?x=1", ""] {
            let mut warnings = Vec::new();
            let error = pool_from(
                &github(&format!("usage_account = \"{bad}\"\n")),
                &mut warnings,
            )
            .expect_err("an account goes into the request's address");
            assert!(
                error
                    .to_string()
                    .contains("`usage_account` must be an account name"),
                "{bad:?}: {error}"
            );
        }

        let mut warnings = Vec::new();
        pool_from(&github(""), &mut warnings).expect("a missing account only warns");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("no `usage_account`") && warning.contains("skip")),
            "{warnings:?}"
        );

        let mut warnings = Vec::new();
        pool_from(
            &format!(
                "{API_POOL}usage_provider = \"openai-cost\"\nusage_token_env = \"K\"\n\
                 usage_account = \"acme\"\n"
            ),
            &mut warnings,
        )
        .expect("an account a provider does not read only warns");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("does not read (ignored)")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_usage_key_with_no_provider_is_refused_and_a_provider_with_no_credential_warns() {
        let mut warnings = Vec::new();
        let error = pool_from(
            &format!("{API_POOL}usage_token_env = \"ANTHROPIC_ADMIN_KEY\"\n"),
            &mut warnings,
        )
        .expect_err("a credential for no provider is a misspelled provider key");
        let message = error.to_string();
        assert!(
            message.contains("`usage_token_env`") && message.contains("no `usage_provider`"),
            "{message}"
        );

        let mut warnings = Vec::new();
        let pool = pool_from(
            &format!("{API_POOL}usage_provider = \"anthropic-cost\"\n"),
            &mut warnings,
        )
        .expect("a provider with no credential is not a reason to refuse a run");
        assert!(pool.usage.is_some());
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("no `usage_token_env`")),
            "{warnings:?}"
        );
    }
}
