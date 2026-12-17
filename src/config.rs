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

/// Loads pool definitions from `pools_file` (or the default `~/.upstroke/pools.toml`
/// when `None`), preserving exact file order without reading `./upstroke.toml` or
/// machine-level `upstroke.toml`.
///
/// Returns an empty list when `pools_file` is `None` and the default pools file (or
/// user home directory) does not exist.
///
/// # Errors
///
/// Returns [`UpstrokeError::Config`] or [`UpstrokeError::Io`] when an explicit
/// `pools_file` is missing, unreadable, or malformed, or when the default pools file
/// exists and cannot be read or parsed.
pub fn load_pools(
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Pool>, UpstrokeError> {
    load_pools_from_location(pools_location(pools_file), warnings)
}

fn load_pools_from_location(
    location: Option<(PathBuf, bool)>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Pool>, UpstrokeError> {
    let snapshot = location.map(|(path, required)| snapshot_file(&path, required));
    let has_adapter = |agent: &str| crate::agent::by_id(agent).is_some();
    read_pools(snapshot.as_ref(), &has_adapter, warnings)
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

    fn interpretations_of(layers: &Layers, warnings: &mut Vec<String>) -> usize {
        interpretations::counted(|| {
            layers.load(warnings).expect("both layers load");
        })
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

    fn pool_from(body: &str, warnings: &mut Vec<String>) -> Result<Pool, UpstrokeError> {
        let tree = tree("config-usage-keys");
        let pools = tree.path().join("pools.toml");
        fs::write(&pools, body).expect("the pools file");
        load(None, tree.path(), Some(&pools), warnings).map(|mut cfg| {
            assert_eq!(cfg.pools.len(), 1, "one pool in the fixture");
            cfg.pools.remove(0)
        })
    }

    #[test]
    fn load_pools_reads_only_pools_file_in_order_and_ignores_repo_config() {
        let root = tree("config-load-pools");
        let dir = root.path();

        // Plant an invalid upstroke.toml beside pools.toml; load_pools must ignore
        // both repository ./upstroke.toml and machine-level upstroke.toml.
        fs::write(dir.join("upstroke.toml"), "this is = [not valid toml\n")
            .expect("invalid sibling upstroke.toml");

        let pools_path = dir.join("pools.toml");
        fs::write(
            &pools_path,
            "\
[pools.zeta]
kind = \"subscription-window\"
agent = \"claude-code\"
profile = \"/profiles/zeta\"

[pools.alpha]
kind = \"credits\"
agent = \"copilot\"

[pools.mid]
kind = \"api-key\"
agent = \"unknown-agent\"
",
        )
        .expect("pools file");

        let mut warnings = Vec::new();
        let pools = load_pools(Some(&pools_path), &mut warnings).expect("load_pools succeeds");
        let names: Vec<&str> = pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(
            names,
            ["zeta", "alpha", "mid"],
            "pools must stay in exact pools.toml entry order"
        );
        assert_eq!(pools[0].profile.as_deref(), Some("/profiles/zeta"));
        assert!(pools[0].usable);
        assert!(pools[1].usable);
        assert!(!pools[2].usable, "unknown agent marks pool unusable");

        // Missing explicit --pools fails closed.
        let missing_explicit = dir.join("missing-pools.toml");
        let mut missing_warnings = Vec::new();
        let err = load_pools(Some(&missing_explicit), &mut missing_warnings)
            .expect_err("missing explicit --pools must fail closed");
        assert!(
            matches!(err, UpstrokeError::Config { .. })
                && err.to_string().contains("pools file not found"),
            "unexpected error for missing explicit --pools: {err}"
        );

        // Malformed explicit --pools fails closed.
        let malformed_path = dir.join("malformed-pools.toml");
        fs::write(&malformed_path, "[pools.bad\n").expect("malformed pools file");
        let mut bad_warnings = Vec::new();
        let bad = load_pools(Some(&malformed_path), &mut bad_warnings)
            .expect_err("malformed explicit --pools must fail closed");
        assert!(
            matches!(bad, UpstrokeError::Config { .. }),
            "unexpected error for malformed pools: {bad}"
        );

        // Default location is optional: missing default file or missing home returns empty.
        assert!(
            pools_location(None).is_none_or(|(_, required)| !required),
            "default pools location must be optional"
        );
        let mut absent_default_warnings = Vec::new();
        let absent_default = load_pools_from_location(
            Some((dir.join("absent-default-pools.toml"), false)),
            &mut absent_default_warnings,
        )
        .expect("missing default pools.toml must return empty");
        assert!(absent_default.is_empty());
        assert!(absent_default_warnings.is_empty());

        let mut no_home_warnings = Vec::new();
        let no_home = load_pools_from_location(None, &mut no_home_warnings)
            .expect("absent home directory must return empty");
        assert!(no_home.is_empty());
        assert!(no_home_warnings.is_empty());

        if discovered_pools_path().is_none_or(|path| !path.exists()) {
            let mut default_warnings = Vec::new();
            let default_pools =
                load_pools(None, &mut default_warnings).expect("missing default pools returns ok");
            assert!(default_pools.is_empty());
        }
    }

    const API_POOL: &str = "[pools.api]\nkind = \"api-key\"\nagent = \"claude-code\"\n";

    mod engine_and_runner;
    mod layers;
    mod pools_and_gates;
    mod routing;
}
