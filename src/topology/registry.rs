use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::events::{ChainSummary, RunStarted};
use crate::ir::{ArtifactId, Plan, ResolvedEffortPolicy, Task, TaskId, TaskKind, Tier};
use crate::review::PassBinding;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct TaskKey(pub u32);

impl TaskKey {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// Every representable `TaskKey` below `len`, including `TaskKey(u32::MAX)`
    /// when `len` exceeds `u32::MAX as usize`.
    pub(crate) fn range(len: usize) -> impl DoubleEndedIterator<Item = Self> {
        len.checked_sub(1)
            .map(|last| u32::try_from(last).unwrap_or(u32::MAX))
            .into_iter()
            .flat_map(|last| 0..=last)
            .map(Self)
    }
}

impl fmt::Display for TaskKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Original,
    MergeRepair,
}

impl Origin {
    fn tag(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::MergeRepair => "merge-repair",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lineage {
    pub root: TaskKey,
    pub parent: TaskKey,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenRung {
    pub tier: Tier,
    pub agent: String,
    pub model: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Admission {
    Runnable,
    HumanBinding { options: Vec<String> },
}

impl Admission {
    fn tag(&self) -> &'static str {
        match self {
            Self::Runnable => "runnable",
            Self::HumanBinding { .. } => "human-binding",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenLadder {
    pub tiers: Vec<Tier>,
    pub attempts_per: u32,
    pub rungs: Vec<FrozenRung>,
    #[serde(deserialize_with = "crate::topology::events::strict::required")]
    pub floor: Option<Tier>,
    #[serde(deserialize_with = "crate::topology::events::strict::required")]
    pub ceiling: Option<Tier>,
    #[serde(deserialize_with = "crate::topology::events::strict::field")]
    pub effort: ResolvedEffortPolicy,
    pub admission: Admission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenTaskSpec {
    pub kind: TaskKind,
    pub title: String,
    pub body: String,
    pub acceptance: Vec<String>,
    pub path_hints: Vec<String>,
    #[serde(deserialize_with = "crate::topology::events::strict::required")]
    pub suggested_tier: Option<Tier>,
    #[serde(deserialize_with = "crate::topology::events::strict::required")]
    pub min_tier: Option<Tier>,
    pub artifacts_in: Vec<ArtifactId>,
    pub artifacts_out: Vec<ArtifactId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenReviews {
    pub enabled: bool,
    pub alternative_available: bool,
    pub pass_timeout_secs: u64,
    #[serde(deserialize_with = "crate::topology::events::strict::optional")]
    pub primary: Option<PassBinding>,
    #[serde(deserialize_with = "crate::topology::events::strict::optional")]
    pub alternative: Option<PassBinding>,
    #[serde(deserialize_with = "crate::topology::events::strict::optional")]
    pub second_opinion: Option<PassBinding>,
}

impl FrozenReviews {
    #[must_use]
    pub fn bindings(&self) -> Option<crate::review::ReviewBindings<'_>> {
        self.enabled.then_some(crate::review::ReviewBindings {
            primary: self.primary.as_ref(),
            alternative: self.alternative.as_ref(),
            second_opinion: self.second_opinion.as_ref(),
        })
    }

    #[must_use]
    pub fn obliged_lenses(&self) -> Vec<crate::review::Lens> {
        self.bindings()
            .map(crate::review::obliged_lenses)
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEntry {
    pub key: TaskKey,
    pub display_id: TaskId,
    pub origin: Origin,
    pub spec: FrozenTaskSpec,
    pub deps: Vec<TaskKey>,
    pub display_deps: Vec<TaskId>,
    pub ladder: FrozenLadder,
    pub reviews: FrozenReviews,
    pub allowed_agents: Vec<String>,
    #[serde(deserialize_with = "crate::topology::events::strict::required")]
    pub lineage: Option<Lineage>,
}

impl TaskEntry {
    pub fn legacy_task(&self) -> Task {
        Task {
            id: self.display_id.clone(),
            kind: self.spec.kind,
            title: self.spec.title.clone(),
            body: self.spec.body.clone(),
            depends_on: self.display_deps.clone(),
            acceptance: self.spec.acceptance.clone(),
            path_hints: self.spec.path_hints.clone(),
            suggested_tier: self.spec.suggested_tier,
            min_tier: self.spec.min_tier,
            artifacts_in: self.spec.artifacts_in.clone(),
            artifacts_out: self.spec.artifacts_out.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRegistry {
    entries: Vec<TaskEntry>,
    by_display: BTreeMap<String, TaskKey>,
    originals: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RegistryError {
    #[error("duplicate task id `{id}` in the frozen plan; a display id names exactly one task")]
    DuplicateDisplayId { id: String },

    #[error(
        "task `{id}` sits in the id namespace reserved for merge repairs \
         (`merge-fix-<index>-<task>`); a plan may not name a task the merge queue could generate"
    )]
    ReservedDisplayId { id: String },

    #[error("task `{task}` depends on unknown id `{dep}`")]
    UnknownDependency { task: String, dep: String },

    #[error("run-start chain task `{task}` is absent from the frozen plan")]
    ChainWithoutTask { task: String },

    #[error("duplicate run-start chain for task `{task}`")]
    DuplicateChain { task: String },

    #[error("frozen-plan task `{task}` has no run-start chain")]
    TaskWithoutChain { task: String },

    #[error(
        "the recorded chain for task `{task}` has no rungs; an original's ladder is the one its \
         run resolved, and a run that resolved nothing recorded no way to admit the task either"
    )]
    EmptyLadder { task: String },

    #[error("the recorded chain for task `{task}` allows 0 attempts per rung")]
    ZeroAttempts { task: String },

    #[error(
        "the recorded chain for task `{task}` has {bindings} binding(s) for {tiers} rung(s); the \
         event log cannot say which model belongs to which rung"
    )]
    BindingCount {
        task: String,
        bindings: usize,
        tiers: usize,
    },

    #[error("the recorded chain for task `{task}` assigns tier `{binding}` to a `{tier}` rung")]
    BindingTier {
        task: String,
        tier: Tier,
        binding: Tier,
    },

    #[error(
        "this run's record has no {field}; a registry is derived from what the run itself froze, \
         and a record that never froze it cannot authenticate one"
    )]
    IncompleteRunRecord { field: &'static str },

    #[error(
        "this run records {recorded} second-opinion slot(s) for {tasks} task(s); a misaligned \
         review identity would give some task another task's reviewer"
    )]
    ReviewAlignment { recorded: usize, tasks: usize },

    #[error("a plan with {tasks} tasks exceeds what a dense TaskKey can address")]
    TooManyTasks { tasks: usize },

    #[error("registry digest `{actual}` does not match the recorded digest `{expected}`")]
    DigestMismatch { expected: String, actual: String },
}

const REPAIR_PREFIX: &str = "merge-fix-";

const REPAIR_INDEX_WIDTH: usize = 4;

pub fn repair_display_id(lineage_index: u32, root: &TaskId) -> String {
    format!(
        "{REPAIR_PREFIX}{lineage_index:0width$}-{root}",
        width = REPAIR_INDEX_WIDTH
    )
}

pub fn is_reserved_display_id(id: &str) -> bool {
    let Some((head, rest)) = id.split_at_checked(REPAIR_PREFIX.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(REPAIR_PREFIX) {
        return false;
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    digits >= REPAIR_INDEX_WIDTH && rest.as_bytes().get(digits) == Some(&b'-')
}

impl TaskRegistry {
    pub fn originals(plan: &Plan, started: &RunStarted) -> Result<Self, RegistryError> {
        Self::originals_with_agents(plan, started, &[])
    }

    pub fn originals_with_agents(
        plan: &Plan,
        started: &RunStarted,
        probed_agents: &[String],
    ) -> Result<Self, RegistryError> {
        let effort = started
            .effort_policy
            .ok_or(RegistryError::IncompleteRunRecord {
                field: "effort policy",
            })?;
        let reviews = started
            .reviews
            .as_ref()
            .ok_or(RegistryError::IncompleteRunRecord {
                field: "review plan",
            })?;
        let enabled = reviews.enabled.ok_or(RegistryError::IncompleteRunRecord {
            field: "reviews.enabled marker",
        })?;
        let alternative_available =
            reviews
                .alternative_available
                .ok_or(RegistryError::IncompleteRunRecord {
                    field: "reviews.alternative_available marker",
                })?;
        let pass_timeout_secs =
            reviews
                .pass_timeout_secs
                .ok_or(RegistryError::IncompleteRunRecord {
                    field: "per-pass review timeout",
                })?;
        if enabled && reviews.second_opinion.len() != plan.tasks.len() {
            return Err(RegistryError::ReviewAlignment {
                recorded: reviews.second_opinion.len(),
                tasks: plan.tasks.len(),
            });
        }

        let by_display = keys_by_display_id(plan)?;
        let chains = chains_by_task(&started.chains, &by_display)?;

        let mut entries = Vec::with_capacity(plan.tasks.len());
        for (index, task) in plan.tasks.iter().enumerate() {
            let key = TaskKey(index_key(index, plan.tasks.len())?);
            let chain =
                *chains
                    .get(task.id.as_str())
                    .ok_or_else(|| RegistryError::TaskWithoutChain {
                        task: task.id.to_string(),
                    })?;
            let mut deps = Vec::with_capacity(task.depends_on.len());
            for dep in &task.depends_on {
                deps.push(*by_display.get(dep.as_str()).ok_or_else(|| {
                    RegistryError::UnknownDependency {
                        task: task.id.to_string(),
                        dep: dep.to_string(),
                    }
                })?);
            }
            entries.push(TaskEntry {
                key,
                display_id: task.id.clone(),
                origin: Origin::Original,
                spec: FrozenTaskSpec {
                    kind: task.kind,
                    title: task.title.clone(),
                    body: task.body.clone(),
                    acceptance: task.acceptance.clone(),
                    path_hints: task.path_hints.clone(),
                    suggested_tier: task.suggested_tier,
                    min_tier: task.min_tier,
                    artifacts_in: task.artifacts_in.clone(),
                    artifacts_out: task.artifacts_out.clone(),
                },
                deps,
                display_deps: task.depends_on.clone(),
                ladder: frozen_ladder(task, chain, effort)?,
                reviews: FrozenReviews {
                    enabled,
                    alternative_available,
                    pass_timeout_secs,
                    primary: reviews.primary.clone(),
                    alternative: reviews.alternative.clone(),
                    second_opinion: reviews.second_opinion.get(index).cloned().flatten(),
                },
                allowed_agents: probed_agents.to_vec(),
                lineage: None,
            });
        }

        Ok(Self {
            originals: entries.len(),
            entries,
            by_display,
        })
    }

    pub fn register(&mut self, entry: TaskEntry) {
        self.by_display
            .insert(entry.display_id.to_string(), entry.key);
        self.entries.push(entry);
    }

    pub fn amend_text(
        &mut self,
        key: TaskKey,
        title: String,
        body: String,
        acceptance: Vec<String>,
        path_hints: Vec<String>,
    ) {
        let Some(entry) = self.entries.get_mut(key.index()) else {
            return;
        };
        entry.spec.title = title;
        entry.spec.body = body;
        entry.spec.acceptance = acceptance;
        entry.spec.path_hints = path_hints;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[TaskEntry] {
        &self.entries
    }

    pub fn get(&self, key: TaskKey) -> Option<&TaskEntry> {
        self.entries.get(key.index())
    }

    pub fn key_of(&self, display_id: &str) -> Option<TaskKey> {
        self.by_display.get(display_id).copied()
    }

    pub fn legacy_tasks(&self) -> Vec<Task> {
        self.entries.iter().map(TaskEntry::legacy_task).collect()
    }

    pub fn originals_len(&self) -> usize {
        self.originals
    }

    pub fn digest(&self) -> String {
        format!(
            "sha256:{:x}",
            Sha256::digest(self.encode(self.originals.min(self.entries.len())))
        )
    }

    pub fn verify_digest(&self, recorded: &str) -> Result<(), RegistryError> {
        let actual = self.digest();
        if actual == recorded {
            return Ok(());
        }
        Err(RegistryError::DigestMismatch {
            expected: recorded.to_owned(),
            actual,
        })
    }

    pub fn canonical_bytes(&self) -> Vec<u8> {
        self.encode(self.entries.len())
    }

    fn encode(&self, entries: usize) -> Vec<u8> {
        let entries = &self.entries[..entries.min(self.entries.len())];
        let mut out = Vec::new();
        field(&mut out, "upstroke.registry.v1");
        count(&mut out, entries.len());
        for entry in entries {
            encode_entry(&mut out, entry);
        }
        out
    }
}

fn keys_by_display_id(plan: &Plan) -> Result<BTreeMap<String, TaskKey>, RegistryError> {
    let mut out = BTreeMap::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        if is_reserved_display_id(task.id.as_str()) {
            return Err(RegistryError::ReservedDisplayId {
                id: task.id.to_string(),
            });
        }
        let key = TaskKey(index_key(index, plan.tasks.len())?);
        if out.insert(task.id.to_string(), key).is_some() {
            return Err(RegistryError::DuplicateDisplayId {
                id: task.id.to_string(),
            });
        }
    }
    Ok(out)
}

fn index_key(index: usize, tasks: usize) -> Result<u32, RegistryError> {
    u32::try_from(index).map_err(|_| RegistryError::TooManyTasks { tasks })
}

fn chains_by_task<'a>(
    chains: &'a [ChainSummary],
    by_display: &BTreeMap<String, TaskKey>,
) -> Result<BTreeMap<&'a str, &'a ChainSummary>, RegistryError> {
    let mut out: BTreeMap<&str, &ChainSummary> = BTreeMap::new();
    for chain in chains {
        if !by_display.contains_key(chain.task.as_str()) {
            return Err(RegistryError::ChainWithoutTask {
                task: chain.task.clone(),
            });
        }
        if out.insert(chain.task.as_str(), chain).is_some() {
            return Err(RegistryError::DuplicateChain {
                task: chain.task.clone(),
            });
        }
    }
    for task in by_display.keys() {
        if !out.contains_key(task.as_str()) {
            return Err(RegistryError::TaskWithoutChain { task: task.clone() });
        }
    }
    Ok(out)
}

fn frozen_ladder(
    task: &Task,
    chain: &ChainSummary,
    effort: ResolvedEffortPolicy,
) -> Result<FrozenLadder, RegistryError> {
    if chain.tiers.is_empty() {
        return Err(RegistryError::EmptyLadder {
            task: task.id.to_string(),
        });
    }
    if chain.attempts_per == 0 {
        return Err(RegistryError::ZeroAttempts {
            task: task.id.to_string(),
        });
    }
    let bindings = chain
        .bindings
        .as_ref()
        .ok_or(RegistryError::IncompleteRunRecord {
            field: "resolved rung bindings",
        })?;
    if bindings.len() != chain.tiers.len() {
        return Err(RegistryError::BindingCount {
            task: task.id.to_string(),
            bindings: bindings.len(),
            tiers: chain.tiers.len(),
        });
    }
    let mut rungs = Vec::with_capacity(bindings.len());
    for (tier, binding) in chain.tiers.iter().copied().zip(bindings) {
        if binding.tier != tier {
            return Err(RegistryError::BindingTier {
                task: task.id.to_string(),
                tier,
                binding: binding.tier,
            });
        }
        rungs.push(FrozenRung {
            tier,
            agent: binding.agent.clone(),
            model: binding.model.clone(),
            pinned: binding.pinned,
        });
    }
    Ok(FrozenLadder {
        tiers: chain.tiers.clone(),
        attempts_per: chain.attempts_per,
        rungs,
        floor: task.min_tier,
        ceiling: chain.tiers.iter().copied().max(),
        effort,
        admission: Admission::Runnable,
    })
}

fn field(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(value.as_bytes());
    out.push(b';');
}

fn count(out: &mut Vec<u8>, value: usize) {
    field(out, &value.to_string());
}

fn flag(out: &mut Vec<u8>, value: bool) {
    field(out, if value { "1" } else { "0" });
}

fn key(out: &mut Vec<u8>, value: TaskKey) {
    field(out, &value.0.to_string());
}

fn strings(out: &mut Vec<u8>, values: impl ExactSizeIterator<Item = impl AsRef<str>>) {
    count(out, values.len());
    for value in values {
        field(out, value.as_ref());
    }
}

fn optional_tier(out: &mut Vec<u8>, value: Option<Tier>) {
    match value {
        Some(tier) => {
            flag(out, true);
            field(out, &tier.to_string());
        }
        None => flag(out, false),
    }
}

fn optional_binding(out: &mut Vec<u8>, value: Option<&PassBinding>) {
    match value {
        Some(binding) => {
            flag(out, true);
            field(out, &binding.agent);
            field(out, &binding.model);
        }
        None => flag(out, false),
    }
}

fn encode_entry(out: &mut Vec<u8>, entry: &TaskEntry) {
    key(out, entry.key);
    field(out, entry.display_id.as_str());
    field(out, entry.origin.tag());
    match &entry.lineage {
        Some(lineage) => {
            flag(out, true);
            key(out, lineage.root);
            key(out, lineage.parent);
            field(out, &lineage.index.to_string());
        }
        None => flag(out, false),
    }

    let spec = &entry.spec;
    field(out, &spec.kind.to_string());
    field(out, &spec.title);
    field(out, &spec.body);
    strings(out, spec.acceptance.iter());
    strings(out, spec.path_hints.iter());
    optional_tier(out, spec.suggested_tier);
    optional_tier(out, spec.min_tier);
    strings(out, spec.artifacts_in.iter().map(ArtifactId::as_str));
    strings(out, spec.artifacts_out.iter().map(ArtifactId::as_str));

    count(out, entry.deps.len());
    for dep in &entry.deps {
        key(out, *dep);
    }
    strings(out, entry.display_deps.iter().map(TaskId::as_str));

    let ladder = &entry.ladder;
    strings(out, ladder.tiers.iter().map(Tier::to_string));
    field(out, &ladder.attempts_per.to_string());
    count(out, ladder.rungs.len());
    for rung in &ladder.rungs {
        field(out, &rung.tier.to_string());
        field(out, &rung.agent);
        field(out, &rung.model);
        flag(out, rung.pinned);
    }
    optional_tier(out, ladder.floor);
    optional_tier(out, ladder.ceiling);
    field(out, &ladder.effort.small.to_string());
    field(out, &ladder.effort.mid.to_string());
    field(out, &ladder.effort.frontier.to_string());
    field(out, &ladder.effort.review.to_string());
    field(out, ladder.admission.tag());
    match &ladder.admission {
        Admission::Runnable => {}
        Admission::HumanBinding { options } => strings(out, options.iter()),
    }

    let reviews = &entry.reviews;
    flag(out, reviews.enabled);
    flag(out, reviews.alternative_available);
    field(out, &reviews.pass_timeout_secs.to_string());
    optional_binding(out, reviews.primary.as_ref());
    optional_binding(out, reviews.alternative.as_ref());
    optional_binding(out, reviews.second_opinion.as_ref());

    strings(out, entry.allowed_agents.iter());
}

#[cfg(test)]
mod tests;
