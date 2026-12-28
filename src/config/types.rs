#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use globset::GlobSet;
use serde::Deserialize;

use crate::capacity::{self, Pool};
use crate::gates::ShellKind;
use crate::interaction::InteractionMode;
use crate::ir::{Effort, TaskKind, Tier};
use crate::topology::events::RunnerKind;

#[derive(Debug, Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskBefore {
    pub frontier_escalation_over_usd: Option<f64>,
}

impl AskBefore {
    pub(in crate::config) const ACCEPTED: [&'static str; 1] = ["frontier_escalation_over_usd"];
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    pub run_usd: Option<f64>,
    pub task_usd: Option<f64>,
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
    pub(in crate::config) const ACCEPTED: [&'static str; 1] = ["different-vendor"];

    pub(in crate::config) fn parse(s: &str) -> Option<Self> {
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

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum StrategyMode {
    #[default]
    Conserve,
    ValueMax,
    Deadline,
    /// An unrecognised mode string, echoed with a warning (never acted on).
    Unknown(String),
}

impl StrategyMode {
    pub const ACCEPTED: [&'static str; 3] = ["conserve", "value-max", "deadline"];

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw {
            "conserve" => Self::Conserve,
            "value-max" => Self::ValueMax,
            "deadline" => Self::Deadline,
            other => Self::Unknown(other.to_owned()),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Conserve => "conserve",
            Self::ValueMax => "value-max",
            Self::Deadline => "deadline",
            Self::Unknown(other) => other.as_str(),
        }
    }

    #[must_use]
    pub fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

impl fmt::Display for StrategyMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for StrategyMode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

#[derive(Debug, Clone)]
pub struct Strategy {
    pub mode: StrategyMode,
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
    pub(in crate::config) fn parse(s: &str) -> Option<Self> {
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

    pub(in crate::config) implementation_effort_override: Option<Effort>,
    pub(in crate::config) review_effort_override: Option<Effort>,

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

pub(in crate::config) struct EngineSettings {
    pub(in crate::config) shell: ShellKind,
    pub(in crate::config) on_task_failure: OnTaskFailure,
    pub(in crate::config) max_parallel: u32,
    pub(in crate::config) max_merge_repairs: u32,
    pub(in crate::config) max_per_agent: u32,
    pub(in crate::config) max_per_pool: u32,
    pub(in crate::config) explicit_max_per_agent: Option<u32>,
    pub(in crate::config) explicit_max_per_pool: Option<u32>,
}

pub(in crate::config) struct InteractionSettings {
    pub(in crate::config) mode: InteractionMode,
    pub(in crate::config) notify: Vec<String>,
    pub(in crate::config) wait_on_block: Duration,
    pub(in crate::config) ask_before: AskBefore,
}

pub const DEFAULT_WAIT_ON_BLOCK: Duration = Duration::from_secs(30 * 60);

pub const DEFAULT_ATTEMPTS_PER: u32 = 2;

pub const DEFAULT_REVIEW_PASS_TIMEOUT: Duration = Duration::from_secs(90 * 60);

pub(in crate::config) const RUNNER_KEYS: &str = "`kind`, `image`, `credential_volumes`, `mounts`";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub(in crate::config) path: PathBuf,

    pub(in crate::config) required: bool,

    pub(in crate::config) content: Result<Option<Vec<u8>>, (io::ErrorKind, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedConfig {
    pub(in crate::config) repo: FileSnapshot,

    pub(in crate::config) machine: Option<FileSnapshot>,

    pub(in crate::config) pools: Option<FileSnapshot>,
}

pub const MACHINE_SETTINGS: &str = "upstroke.toml";
