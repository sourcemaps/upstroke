use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::events::{
    AttemptRecord, BudgetKind, CapacitySnapshot, ChainSummary, DesignDefect, GateSummary,
    PoolExhausted, ReviewRecord, RunOutcome, RunStarted,
};
use crate::gates::ShellKind;
use crate::ir::{Effort, QuestionId, QuestionKind, ResolvedEffortPolicy, Tier};
use crate::review::ReviewPlan;
use crate::topology::paths::{PathPolicy, PathSet};
use crate::topology::registry::{FrozenRung, TaskEntry, TaskKey};
use crate::topology::schema::TOPOLOGY_SCHEMA;

pub(crate) mod strict {

    use serde::de::{DeserializeOwned, Deserializer};
    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    fn unclaimed(input: &Value, echo: &Value, at: &str, found: &mut Vec<String>) {
        match (input, echo) {
            (Value::Object(supplied), Value::Object(claimed)) => {
                for (key, value) in supplied {
                    let path = if at.is_empty() {
                        key.clone()
                    } else {
                        format!("{at}.{key}")
                    };
                    match claimed.get(key) {
                        Some(mirror) => unclaimed(value, mirror, &path, found),
                        None => found.push(path),
                    }
                }
            }
            (Value::Array(supplied), Value::Array(claimed)) => {
                for (index, (value, mirror)) in supplied.iter().zip(claimed).enumerate() {
                    unclaimed(value, mirror, &format!("{at}[{index}]"), found);
                }
            }
            _ => {}
        }
    }

    fn checked<E, T>(input: Value) -> Result<T, E>
    where
        E: serde::de::Error,
        T: DeserializeOwned + Serialize,
    {
        let record: T = serde_json::from_value(input.clone()).map_err(E::custom)?;
        let echo = serde_json::to_value(&record).map_err(E::custom)?;
        let mut found = Vec::new();
        unclaimed(&input, &echo, "", &mut found);
        match found.first() {
            Some(path) => Err(E::custom(format!(
                "unknown field `{path}` in a record embedded in a schema-4 transaction payload"
            ))),
            None => Ok(record),
        }
    }

    pub(crate) fn field<'de, D, T>(deserializer: D) -> Result<T, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned + Serialize,
    {
        checked(Value::deserialize(deserializer)?)
    }

    pub(crate) fn boxed<'de, D, T>(deserializer: D) -> Result<Box<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned + Serialize,
    {
        checked(Value::deserialize(deserializer)?).map(Box::new)
    }

    pub(crate) fn list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned + Serialize,
    {
        checked(Value::deserialize(deserializer)?)
    }

    pub(crate) fn optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned + Serialize,
    {
        checked(Value::deserialize(deserializer)?)
    }

    pub(crate) fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::deserialize(deserializer)
    }

    /// A field a later record always carries and an earlier one may lack: absent it is `None`
    /// (through `#[serde(default)]`), and present it must be a value, never `null`.
    pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        T::deserialize(deserializer).map(Some)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct GenerationId(pub u32);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct AttemptNumber(pub u32);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct SequenceId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IncarnationId(pub String);

impl fmt::Display for IncarnationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct Epoch(pub u32);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AmendmentId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommitSha(pub String);

impl CommitSha {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for CommitSha {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for CommitSha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GitRef(pub String);

impl GitRef {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for GitRef {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for GitRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateRef {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub commit_sha: CommitSha,
    pub candidate_ref: GitRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerKind {
    Host,
    Container,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunnerContract {
    HostV1,
    ContainerV1,
}

impl RunnerContract {
    pub fn kind(self) -> RunnerKind {
        match self {
            Self::HostV1 => RunnerKind::Host,
            Self::ContainerV1 => RunnerKind::Container,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageIdentity {
    pub reference: String,
    pub id: String,
    #[serde(deserialize_with = "strict::required")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountSourceKind {
    Directory,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "snake_case", deny_unknown_fields)]
pub enum MountSourceIdentity {
    Unix {
        kind: MountSourceKind,
        device: u64,
        inode: u64,
    },
    Windows {
        kind: MountSourceKind,
        volume_serial: u64,
        file_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMount {
    pub source: String,
    pub target: String,
    pub read_only: bool,
    pub source_identity: MountSourceIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerPolicy {
    pub kind: RunnerKind,
    pub policy: RunnerContract,
    #[serde(deserialize_with = "strict::required")]
    pub image: Option<ImageIdentity>,
    #[serde(deserialize_with = "strict::required")]
    pub credential_volumes: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<RecordedMount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerField {
    Kind,
    Policy,
    ImagePresence,
    ImageReference,
    ImageId,
    ImageDigest,
    CredentialVolumes,
    Mounts,
}

impl fmt::Display for RunnerField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Kind => "runner kind",
            Self::Policy => "runner policy",
            Self::ImagePresence => "presence of an image record",
            Self::ImageReference => "image reference",
            Self::ImageId => "image id",
            Self::ImageDigest => "image digest",
            Self::CredentialVolumes => "credential volume set",
            Self::Mounts => "configured mount set",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerRecordDefect {
    ContractDoesNotMatchKind,
    ContainerWithoutImage,
    ImageNotIdentified,
    ContainerWithoutCredentialVolumes,
    HostWithContainerFields,
    MountRecordMalformed,
}

impl fmt::Display for RunnerRecordDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ContractDoesNotMatchKind => {
                "the recorded policy version does not belong to the recorded runner kind"
            }
            Self::ContainerWithoutImage => {
                "a container runner without an image record: nothing names what executed"
            }
            Self::ImageNotIdentified => {
                "the image record has no reference or no runtime id, so it cannot be re-established"
            }
            Self::ContainerWithoutCredentialVolumes => {
                "a container runner without a credential-volume record (an empty set is a record)"
            }
            Self::HostWithContainerFields => {
                "a host runner carrying an image, credential volumes or mounts it could not have \
                 used"
            }
            Self::MountRecordMalformed => {
                "a recorded mount whose target is not an absolute container path, whose source \
                 is not absolute in its identity's platform syntax, or whose file id is not 32 \
                 lowercase hex digits, or a mount list whose targets are not strictly ordered, \
                 so the boundary it names cannot be rebuilt as recorded"
            }
        })
    }
}

fn recorded_mount_is_well_formed(mount: &RecordedMount) -> bool {
    mount.target.starts_with('/')
        && match &mount.source_identity {
            MountSourceIdentity::Unix { .. } => mount.source.starts_with('/'),
            MountSourceIdentity::Windows { file_id, .. } => {
                matches!(
                    mount.source.as_bytes(),
                    [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic()
                ) && !mount.source.contains('/')
                    && file_id.len() == 32
                    && file_id
                        .bytes()
                        .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
            }
        }
}

impl RunnerPolicy {
    pub fn completeness(&self) -> Result<(), RunnerRecordDefect> {
        if self.policy.kind() != self.kind {
            return Err(RunnerRecordDefect::ContractDoesNotMatchKind);
        }
        match self.kind {
            RunnerKind::Host => {
                if self.image.is_some()
                    || self.credential_volumes.is_some()
                    || !self.mounts.is_empty()
                {
                    return Err(RunnerRecordDefect::HostWithContainerFields);
                }
            }
            RunnerKind::Container => {
                let image = self
                    .image
                    .as_ref()
                    .ok_or(RunnerRecordDefect::ContainerWithoutImage)?;
                if image.reference.is_empty() || image.id.is_empty() {
                    return Err(RunnerRecordDefect::ImageNotIdentified);
                }
                if self.credential_volumes.is_none() {
                    return Err(RunnerRecordDefect::ContainerWithoutCredentialVolumes);
                }
                let ordered = self
                    .mounts
                    .windows(2)
                    .all(|pair| matches!(pair, [first, second] if first.target < second.target));
                if !ordered || !self.mounts.iter().all(recorded_mount_is_well_formed) {
                    return Err(RunnerRecordDefect::MountRecordMalformed);
                }
            }
        }
        Ok(())
    }

    pub fn difference(&self, other: &Self) -> Option<RunnerField> {
        if self.kind != other.kind {
            return Some(RunnerField::Kind);
        }
        if self.policy != other.policy {
            return Some(RunnerField::Policy);
        }
        match (&self.image, &other.image) {
            (Some(mine), Some(theirs)) => {
                if mine.reference != theirs.reference {
                    return Some(RunnerField::ImageReference);
                }
                if mine.id != theirs.id {
                    return Some(RunnerField::ImageId);
                }
                if mine.digest != theirs.digest {
                    return Some(RunnerField::ImageDigest);
                }
            }
            (None, None) => {}
            _ => return Some(RunnerField::ImagePresence),
        }
        if self.credential_volumes != other.credential_volumes {
            return Some(RunnerField::CredentialVolumes);
        }
        if self.mounts != other.mounts {
            return Some(RunnerField::Mounts);
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyLimits {
    pub max_parallel: u32,
    pub max_defers: u32,
    pub max_merge_repairs: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStarted4 {
    pub schema: u32,
    pub upstroke_version: String,
    pub run_id: String,
    pub incarnation: IncarnationId,
    pub runner: RunnerPolicy,
    pub probed_agents: Vec<String>,
    pub shell: ShellKind,
    pub branch: String,
    pub integration_ref: GitRef,
    pub base_sha: CommitSha,
    pub execution_root: String,
    pub private_dir: String,
    pub plan_path: String,
    #[serde(deserialize_with = "strict::required")]
    pub config_path: Option<String>,
    pub plan_hash: String,
    pub normalized_plan_digest: String,
    pub registry_digest: String,
    pub path_policy: PathPolicy,
    pub limits: TopologyLimits,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
    #[serde(deserialize_with = "strict::list")]
    pub gate_cmds: Vec<GateSummary>,
    pub interaction_mode: String,
    #[serde(deserialize_with = "strict::list")]
    pub chains: Vec<ChainSummary>,
    #[serde(deserialize_with = "strict::field")]
    pub effort_policy: ResolvedEffortPolicy,
    #[serde(deserialize_with = "strict::field")]
    pub reviews: ReviewPlan,
}

impl RunStarted4 {
    pub fn registry_record(&self) -> RunStarted {
        RunStarted {
            schema: self.schema,
            upstroke_version: self.upstroke_version.clone(),
            run_id: self.run_id.clone(),
            branch: self.branch.clone(),
            base_sha: self.base_sha.0.clone(),
            plan_path: self.plan_path.clone(),
            config_path: self.config_path.clone(),
            plan_hash: self.plan_hash.clone(),
            normalized_plan_digest: Some(self.normalized_plan_digest.clone()),
            private_dir: self.private_dir.clone(),
            gates: self.gates.clone(),
            gates_from_config: self.gates_from_config,
            interaction_mode: self.interaction_mode.clone(),
            chains: self.chains.clone(),
            effort_policy: Some(self.effort_policy),
            gate_cmds: Some(self.gate_cmds.clone()),
            reviews: Some(self.reviews.clone()),
        }
    }

    pub fn is_topology_schema(&self) -> bool {
        self.schema == TOPOLOGY_SCHEMA
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunResumed4 {
    pub incarnation: IncarnationId,
    pub runner: RunnerPolicy,
    pub probed_agents: Vec<String>,
    pub upstroke_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunFinished4 {
    pub outcome: RunOutcome,
    #[serde(deserialize_with = "strict::required")]
    pub halted_at: Option<TaskKey>,
    pub merged: u32,
    pub parked: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DerivedOutcome {
    NotEnding,
    Ending(RunOutcome),
    FoldError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetStop {
    pub epoch: Epoch,
    pub budget: BudgetKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetExceeded4 {
    pub epoch: Epoch,
    pub budget: BudgetKind,
    pub limit_usd: f64,
    pub spent_usd: f64,
    #[serde(deserialize_with = "strict::required")]
    pub key: Option<TaskKey>,
}

impl BudgetExceeded4 {
    pub fn stop(&self) -> BudgetStop {
        BudgetStop {
            epoch: self.epoch,
            budget: self.budget,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenQuestion {
    pub id: QuestionId,
    pub key: TaskKey,
    pub kind: QuestionKind,
    pub context: String,
    pub options: Vec<String>,
}

impl FrozenQuestion {
    pub fn is_complete(&self) -> bool {
        !self.id.as_str().trim().is_empty()
            && !self.context.trim().is_empty()
            && !self.options.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionRaised4 {
    pub question: FrozenQuestion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingOverride {
    pub key: TaskKey,
    pub question: QuestionId,
    pub option_index: u32,
    pub agent: String,
    pub model: String,
    pub effort: Effort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case", deny_unknown_fields)]
pub enum Answer4 {
    Answered {
        option_index: u32,
        #[serde(deserialize_with = "strict::required")]
        binding_override: Option<BindingOverride>,
    },
    Declined {
        decline_halts_run: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionAnswered4 {
    pub key: TaskKey,
    pub question: QuestionId,
    pub answer: Answer4,
    pub via: String,
    /// The person's words, on every `answered` answer this build records (J2,
    /// `PR249-ANSWER-TEXT-NOT-CARRIED`): the text the answer source read, which may be an
    /// option's own text. Absent on a decline. Absent too on a schema-4 record written before
    /// answers kept their words, which reads as words not recorded and is never filled in.
    /// Present, it must be a string (`strict::present`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "strict::present")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnswerDefect {
    OverrideNamesAnotherQuestion,
    OverrideNamesAnotherTask,
    OverrideNamesAnotherOption,
    DeclineWithOverride,
    DeclineWithText,
}

impl fmt::Display for AnswerDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OverrideNamesAnotherQuestion => {
                "the binding override names a different question from the one being answered"
            }
            Self::OverrideNamesAnotherTask => {
                "the binding override names a different task from the one being answered"
            }
            Self::OverrideNamesAnotherOption => {
                "the binding override records a different option from the one chosen"
            }
            Self::DeclineWithOverride => "a declined answer carries a binding override",
            Self::DeclineWithText => "a declined answer carries an answer's words",
        })
    }
}

impl QuestionAnswered4 {
    pub fn self_consistency(&self) -> Result<(), AnswerDefect> {
        if matches!(self.answer, Answer4::Declined { .. }) && self.text.is_some() {
            return Err(AnswerDefect::DeclineWithText);
        }
        let Answer4::Answered {
            option_index,
            binding_override: Some(binding),
        } = &self.answer
        else {
            return Ok(());
        };
        if binding.question != self.question {
            return Err(AnswerDefect::OverrideNamesAnotherQuestion);
        }
        if binding.key != self.key {
            return Err(AnswerDefect::OverrideNamesAnotherTask);
        }
        if binding.option_index != *option_index {
            return Err(AnswerDefect::OverrideNamesAnotherOption);
        }
        Ok(())
    }

    pub fn halts_run(&self) -> bool {
        matches!(
            self.answer,
            Answer4::Declined {
                decline_halts_run: true
            }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admission", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpawnAdmission {
    Runnable,
    HumanRequired {
        limit: u32,
        question: FrozenQuestion,
    },
    HumanBinding {
        options: Vec<String>,
        question: FrozenQuestion,
    },
}

impl SpawnAdmission {
    pub fn question(&self) -> Option<&FrozenQuestion> {
        match self {
            Self::Runnable => None,
            Self::HumanRequired { question, .. } | Self::HumanBinding { question, .. } => {
                Some(question)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenSpawn {
    pub key: TaskKey,
    pub entry: TaskEntry,
    #[serde(deserialize_with = "strict::field")]
    pub admission: SpawnAdmission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSpawned {
    pub spawn: FrozenSpawn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease", rename_all = "snake_case", deny_unknown_fields)]
pub enum LeaseGrant {
    Predicted {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    InheritedLineage {
        root: TaskKey,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskDispatched {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub base_sha: CommitSha,
    pub worktree_path: String,
    pub lease: LeaseGrant,
    #[serde(deserialize_with = "strict::required")]
    pub source_candidate: Option<CandidateRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RungBinding {
    pub tier: Tier,
    pub agent: String,
    pub model: String,
    pub pinned: bool,
    pub effort: Effort,
}

impl RungBinding {
    pub fn from_frozen(rung: &FrozenRung, effort: Effort) -> Self {
        Self {
            tier: rung.tier,
            agent: rung.agent.clone(),
            model: rung.model.clone(),
            pinned: rung.pinned,
            effort,
        }
    }

    pub fn matches_frozen(&self, rung: &FrozenRung, effort: Effort) -> bool {
        *self == Self::from_frozen(rung, effort)
    }

    pub fn from_override(binding: &BindingOverride, tier: Tier) -> Self {
        Self {
            tier,
            agent: binding.agent.clone(),
            model: binding.model.clone(),
            pinned: true,
            effort: binding.effort,
        }
    }

    pub fn matches_override(&self, binding: &BindingOverride, tier: Tier) -> bool {
        *self == Self::from_override(binding, tier)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Materialization {
    Clean,
    Conflict,
    Empty,
    Retained,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptStarted4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    pub rung: u32,
    pub binding: RungBinding,
    #[serde(deserialize_with = "strict::required")]
    pub pool: Option<String>,
    #[serde(deserialize_with = "strict::required")]
    pub resume_session: Option<SessionId>,
    #[serde(deserialize_with = "strict::required")]
    pub materialization_observed: Option<Materialization>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transition", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementTransition {
    Succeeded,
    Retry,
    Escalated { rung: u32 },
    Deferred { defers: u32, reason: String },
    Parked { question: FrozenQuestion },
    Failed { halts_run: bool, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseDisposition {
    PredictedReleased,
    PredictedRetained,
    LineageHeld,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "settlement", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttemptSettlement {
    Retained {
        retained_session: SessionId,
        retained_incarnation: Epoch,
    },
    Closed {
        #[serde(deserialize_with = "strict::field")]
        transition: SettlementTransition,
        lease: LeaseDisposition,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptFinished4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    #[serde(deserialize_with = "strict::boxed")]
    pub record: Box<AttemptRecord>,
    pub settlement: AttemptSettlement,
}

impl AttemptFinished4 {
    pub fn halts_run(&self) -> bool {
        matches!(
            &self.settlement,
            AttemptSettlement::Closed {
                transition: SettlementTransition::Failed {
                    halts_run: true,
                    ..
                },
                ..
            }
        )
    }

    pub fn retained(&self) -> Option<(&SessionId, Epoch)> {
        match &self.settlement {
            AttemptSettlement::Retained {
                retained_session,
                retained_incarnation,
            } => Some((retained_session, *retained_incarnation)),
            AttemptSettlement::Closed { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptInterrupted4 {
    pub key: TaskKey,
    pub generation: GenerationId,
    pub attempt: AttemptNumber,
    pub lease: LeaseDisposition,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
pub enum GenerationCloseReason {
    ResumeDiscardsRetainedSession,
    WorktreeMissing,
    RunEnding { outcome: RunOutcome },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationClosed {
    pub key: TaskKey,
    pub generation: GenerationId,
    #[serde(deserialize_with = "strict::field")]
    pub reason: GenerationCloseReason,
    pub lease: LeaseDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeferWaitElapsed4 {
    pub waited_ms: u64,
    pub round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease_effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum CandidateLeaseEffect {
    ReplacesPredicted {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    WidensLineage {
        root: TaskKey,
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidatePrepared {
    pub key: TaskKey,
    pub generation: GenerationId,
    #[serde(deserialize_with = "strict::boxed")]
    pub attempt: Box<AttemptRecord>,
    pub base_sha: CommitSha,
    pub parent_sha: CommitSha,
    pub tree_sha: CommitSha,
    pub commit_sha: CommitSha,
    pub message: String,
    pub prepared_ref: GitRef,
    pub candidate_ref: GitRef,
    #[serde(deserialize_with = "strict::field")]
    pub actual_paths: PathSet,
    pub lease_effect: CandidateLeaseEffect,
}

impl CandidatePrepared {
    pub fn parent_is_base(&self) -> bool {
        self.parent_sha == self.base_sha
    }

    pub fn candidate(&self) -> CandidateRef {
        CandidateRef {
            key: self.key,
            generation: self.generation,
            commit_sha: self.commit_sha.clone(),
            candidate_ref: self.candidate_ref.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskCandidateCreated {
    pub candidate: CandidateRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "basis", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerificationBasis {
    StaleClean { prepared_ref: GitRef },
    AlreadyPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationStarted {
    pub sequence: SequenceId,
    pub candidate: CandidateRef,
    #[serde(deserialize_with = "strict::field")]
    pub basis: VerificationBasis,
    pub expected_head: CommitSha,
    pub proposed_sha: CommitSha,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationVerdict {
    Passed,
    GatesFailed,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRecord {
    pub verdict: VerificationVerdict,
    pub gates_passed: bool,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
    pub detail: String,
}

impl VerificationRecord {
    pub fn passed(&self) -> bool {
        self.verdict == VerificationVerdict::Passed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnavailableCause {
    HumanRequired {
        verdict: String,
    },
    Infrastructure {
        #[serde(deserialize_with = "strict::field")]
        kind: InfrastructureKind,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InfrastructureKind {
    RateLimited,
    ReviewUnavailable,
    ReviewerTimeout,
    RunnerSpawnFailure,
    Other { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnavailableOutcome {
    Deferred { defers: u32 },
    Parked { question: FrozenQuestion },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationUnavailable {
    pub sequence: SequenceId,
    pub cause: UnavailableCause,
    pub outcome: UnavailableOutcome,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnavailableDefect {
    HumanRequiredWithoutPark,
    ParkedWithoutCompleteQuestion,
}

impl fmt::Display for UnavailableDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::HumanRequiredWithoutPark => {
                "a human-required verdict deferred rather than parked; waiting cannot resolve a \
                 finding only a person can decide"
            }
            Self::ParkedWithoutCompleteQuestion => {
                "a park whose question is incomplete: the task would stop with no way to \
                 continue it"
            }
        })
    }
}

impl MergeVerificationUnavailable {
    pub fn self_consistency(&self) -> Result<(), UnavailableDefect> {
        if matches!(self.cause, UnavailableCause::HumanRequired { .. })
            && !matches!(self.outcome, UnavailableOutcome::Parked { .. })
        {
            return Err(UnavailableDefect::HumanRequiredWithoutPark);
        }
        if let UnavailableOutcome::Parked { question } = &self.outcome {
            if !question.is_complete() {
                return Err(UnavailableDefect::ParkedWithoutCompleteQuestion);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationInterrupted {
    pub sequence: SequenceId,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeVerificationCharged {
    pub sequence: SequenceId,
    #[serde(deserialize_with = "strict::list")]
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "author", rename_all = "snake_case", deny_unknown_fields)]
pub enum AmendmentAuthor {
    Human { via: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AmendOp {
    EditSpec {
        key: TaskKey,
        title: String,
        body: String,
        acceptance: Vec<String>,
        path_hints: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanAmended {
    pub amendment: AmendmentId,
    pub author: AmendmentAuthor,
    pub basis: String,
    pub ops: Vec<AmendOp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreparedDisposition {
    Fast,
    StaleClean,
    AlreadyPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerificationSource {
    CandidatePrepared {
        key: TaskKey,
        generation: GenerationId,
    },
    Verification {
        sequence: SequenceId,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergePrepared {
    pub sequence: SequenceId,
    pub disposition: PreparedDisposition,
    pub expected_head: CommitSha,
    pub proposed_sha: CommitSha,
    pub key: TaskKey,
    pub generation: GenerationId,
    pub candidate_sha: CommitSha,
    pub candidate_ref: GitRef,
    #[serde(deserialize_with = "strict::required")]
    pub prepared_ref: Option<GitRef>,
    pub verification_source: VerificationSource,
    #[serde(deserialize_with = "strict::required")]
    pub verification: Option<VerificationRecord>,
    pub satisfies: Vec<TaskKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreparedDefect {
    FastWithPreparedRef,
    FastProposesAnotherCommit,
    FastWithoutCandidateSource,
    FastWithVerification,
    StaleWithoutPreparedRef,
    AlreadyPresentMovesTheHead,
    VerifiedWithoutVerificationSource,
    VerifiedWithoutRecord,
    VerificationDidNotPass,
}

impl fmt::Display for PreparedDefect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FastWithPreparedRef => {
                "a fast publication carrying a proposal pin: an exact-base publication creates no \
                 proposal object to pin"
            }
            Self::FastProposesAnotherCommit => {
                "a fast publication proposing something other than the candidate commit"
            }
            Self::FastWithoutCandidateSource => {
                "a fast publication citing a verification rather than the candidate record that \
                 judged the commit being published"
            }
            Self::FastWithVerification => {
                "a fast publication carrying a verification record: an exact-base publication \
                 runs no integration verification for it to carry"
            }
            Self::StaleWithoutPreparedRef => {
                "a stale publication without the pin keeping its proposal reachable"
            }
            Self::AlreadyPresentMovesTheHead => {
                "an already-present publication proposing a commit other than the head it claims \
                 already contains the change"
            }
            Self::VerifiedWithoutVerificationSource => {
                "a verified publication citing the candidate record rather than the verification \
                 that judged what is being published"
            }
            Self::VerifiedWithoutRecord => {
                "a verified publication without a terminal verification record"
            }
            Self::VerificationDidNotPass => "a publication whose verification did not pass",
        })
    }
}

impl MergePrepared {
    pub fn candidate(&self) -> CandidateRef {
        CandidateRef {
            key: self.key,
            generation: self.generation,
            commit_sha: self.candidate_sha.clone(),
            candidate_ref: self.candidate_ref.clone(),
        }
    }

    pub fn self_consistency(&self) -> Result<(), PreparedDefect> {
        match self.disposition {
            PreparedDisposition::Fast => {
                if self.prepared_ref.is_some() {
                    return Err(PreparedDefect::FastWithPreparedRef);
                }
                if self.proposed_sha != self.candidate_sha {
                    return Err(PreparedDefect::FastProposesAnotherCommit);
                }
                if !matches!(
                    self.verification_source,
                    VerificationSource::CandidatePrepared { .. }
                ) {
                    return Err(PreparedDefect::FastWithoutCandidateSource);
                }
                if self.verification.is_some() {
                    return Err(PreparedDefect::FastWithVerification);
                }
            }
            PreparedDisposition::StaleClean | PreparedDisposition::AlreadyPresent => {
                if self.disposition == PreparedDisposition::StaleClean
                    && self.prepared_ref.is_none()
                {
                    return Err(PreparedDefect::StaleWithoutPreparedRef);
                }
                if self.disposition == PreparedDisposition::AlreadyPresent
                    && self.proposed_sha != self.expected_head
                {
                    return Err(PreparedDefect::AlreadyPresentMovesTheHead);
                }
                if !matches!(
                    self.verification_source,
                    VerificationSource::Verification { .. }
                ) {
                    return Err(PreparedDefect::VerifiedWithoutVerificationSource);
                }
                let record = self
                    .verification
                    .as_ref()
                    .ok_or(PreparedDefect::VerifiedWithoutRecord)?;
                if !record.passed() {
                    return Err(PreparedDefect::VerificationDidNotPass);
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "disposition", rename_all = "snake_case", deny_unknown_fields)]
pub enum RejectionDisposition {
    Conflict {
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    CodeRejected {
        verification: VerificationRecord,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "lease_effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum RejectionLeaseEffect {
    CreatesLineage {
        root: TaskKey,
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
    WidensLineage {
        root: TaskKey,
        #[serde(deserialize_with = "strict::field")]
        paths: PathSet,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRejected {
    pub sequence: SequenceId,
    pub candidate: CandidateRef,
    pub rejecting_head: CommitSha,
    pub disposition: RejectionDisposition,
    pub repair: FrozenSpawn,
    pub lease_effect: RejectionLeaseEffect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "release", rename_all = "snake_case", deny_unknown_fields)]
pub enum MergeLeaseRelease {
    Candidate {
        key: TaskKey,
        generation: GenerationId,
    },
    Lineage {
        root: TaskKey,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskMerged {
    pub sequence: SequenceId,
    pub merged_sha: CommitSha,
    pub satisfies: Vec<TaskKey>,
    pub lease_release: MergeLeaseRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HaltCarrier {
    TaskFailure {
        key: TaskKey,
        generation: GenerationId,
        attempt: AttemptNumber,
    },
    DeclinedQuestion {
        key: TaskKey,
        question: QuestionId,
    },
}

impl HaltCarrier {
    pub fn key(&self) -> TaskKey {
        match self {
            Self::TaskFailure { key, .. } | Self::DeclinedQuestion { key, .. } => *key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum TopologyEventBody {
    RunStarted { data: Box<RunStarted4> },
    RunResumed { data: Box<RunResumed4> },
    TaskSpawned { data: Box<TaskSpawned> },
    TaskDispatched { data: TaskDispatched },
    AttemptStarted { data: AttemptStarted4 },
    AttemptFinished { data: Box<AttemptFinished4> },
    AttemptInterrupted { data: AttemptInterrupted4 },
    GenerationClosed { data: GenerationClosed },
    DeferWaitElapsed { data: DeferWaitElapsed4 },
    CandidatePrepared { data: Box<CandidatePrepared> },
    TaskCandidateCreated { data: TaskCandidateCreated },
    MergeVerificationStarted { data: MergeVerificationStarted },
    MergeVerificationUnavailable { data: MergeVerificationUnavailable },
    MergeVerificationInterrupted { data: MergeVerificationInterrupted },
    MergePrepared { data: Box<MergePrepared> },
    MergeRejected { data: Box<MergeRejected> },
    TaskMerged { data: TaskMerged },
    QuestionRaised { data: QuestionRaised4 },
    QuestionAnswered { data: QuestionAnswered4 },
    BudgetExceeded { data: BudgetExceeded4 },
    RunFinished { data: RunFinished4 },
    CapacitySnapshot { data: CapacitySnapshot },
    PoolExhausted { data: PoolExhausted },
    DesignDefect { data: DesignDefect },
    MergeVerificationCharged { data: MergeVerificationCharged },
    PlanAmended { data: PlanAmended },
}

pub const TOPOLOGY_EVENT_KINDS: [&str; 26] = [
    "run_started",
    "run_resumed",
    "task_spawned",
    "task_dispatched",
    "attempt_started",
    "attempt_finished",
    "attempt_interrupted",
    "generation_closed",
    "defer_wait_elapsed",
    "candidate_prepared",
    "task_candidate_created",
    "merge_verification_started",
    "merge_verification_unavailable",
    "merge_verification_interrupted",
    "merge_prepared",
    "merge_rejected",
    "task_merged",
    "question_raised",
    "question_answered",
    "budget_exceeded",
    "run_finished",
    "capacity_snapshot",
    "pool_exhausted",
    "design_defect",
    "merge_verification_charged",
    "plan_amended",
];

pub const TOPOLOGY_TRANSACTION_KINDS: usize = 23;

impl TopologyEventBody {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run_started",
            Self::RunResumed { .. } => "run_resumed",
            Self::TaskSpawned { .. } => "task_spawned",
            Self::TaskDispatched { .. } => "task_dispatched",
            Self::AttemptStarted { .. } => "attempt_started",
            Self::AttemptFinished { .. } => "attempt_finished",
            Self::AttemptInterrupted { .. } => "attempt_interrupted",
            Self::GenerationClosed { .. } => "generation_closed",
            Self::DeferWaitElapsed { .. } => "defer_wait_elapsed",
            Self::CandidatePrepared { .. } => "candidate_prepared",
            Self::TaskCandidateCreated { .. } => "task_candidate_created",
            Self::MergeVerificationStarted { .. } => "merge_verification_started",
            Self::MergeVerificationUnavailable { .. } => "merge_verification_unavailable",
            Self::MergeVerificationInterrupted { .. } => "merge_verification_interrupted",
            Self::MergePrepared { .. } => "merge_prepared",
            Self::MergeRejected { .. } => "merge_rejected",
            Self::TaskMerged { .. } => "task_merged",
            Self::QuestionRaised { .. } => "question_raised",
            Self::QuestionAnswered { .. } => "question_answered",
            Self::BudgetExceeded { .. } => "budget_exceeded",
            Self::RunFinished { .. } => "run_finished",
            Self::CapacitySnapshot { .. } => "capacity_snapshot",
            Self::PoolExhausted { .. } => "pool_exhausted",
            Self::DesignDefect { .. } => "design_defect",
            Self::MergeVerificationCharged { .. } => "merge_verification_charged",
            Self::PlanAmended { .. } => "plan_amended",
        }
    }

    pub fn is_transaction(&self) -> bool {
        !matches!(
            self,
            Self::CapacitySnapshot { .. } | Self::PoolExhausted { .. } | Self::DesignDefect { .. }
        )
    }

    pub fn key(&self) -> Option<TaskKey> {
        match self {
            Self::TaskSpawned { data } => Some(data.spawn.key),
            Self::TaskDispatched { data } => Some(data.key),
            Self::AttemptStarted { data } => Some(data.key),
            Self::AttemptFinished { data } => Some(data.key),
            Self::AttemptInterrupted { data } => Some(data.key),
            Self::GenerationClosed { data } => Some(data.key),
            Self::CandidatePrepared { data } => Some(data.key),
            Self::TaskCandidateCreated { data } => Some(data.candidate.key),
            Self::MergeVerificationStarted { data } => Some(data.candidate.key),
            Self::MergePrepared { data } => Some(data.key),
            Self::MergeRejected { data } => Some(data.candidate.key),
            Self::QuestionRaised { data } => Some(data.question.key),
            Self::QuestionAnswered { data } => Some(data.key),
            Self::BudgetExceeded { data } => data.key,
            Self::MergeVerificationUnavailable { .. }
            | Self::MergeVerificationInterrupted { .. }
            | Self::MergeVerificationCharged { .. }
            | Self::TaskMerged { .. }
            | Self::RunStarted { .. }
            | Self::RunResumed { .. }
            | Self::DeferWaitElapsed { .. }
            | Self::RunFinished { .. }
            | Self::CapacitySnapshot { .. }
            | Self::PoolExhausted { .. }
            | Self::PlanAmended { .. }
            | Self::DesignDefect { .. } => None,
        }
    }

    pub fn sequence(&self) -> Option<SequenceId> {
        match self {
            Self::MergeVerificationStarted { data } => Some(data.sequence),
            Self::MergeVerificationUnavailable { data } => Some(data.sequence),
            Self::MergeVerificationInterrupted { data } => Some(data.sequence),
            Self::MergePrepared { data } => Some(data.sequence),
            Self::MergeRejected { data } => Some(data.sequence),
            Self::TaskMerged { data } => Some(data.sequence),
            Self::MergeVerificationCharged { data } => Some(data.sequence),
            Self::RunStarted { .. }
            | Self::RunResumed { .. }
            | Self::TaskSpawned { .. }
            | Self::TaskDispatched { .. }
            | Self::AttemptStarted { .. }
            | Self::AttemptFinished { .. }
            | Self::AttemptInterrupted { .. }
            | Self::GenerationClosed { .. }
            | Self::DeferWaitElapsed { .. }
            | Self::CandidatePrepared { .. }
            | Self::TaskCandidateCreated { .. }
            | Self::QuestionRaised { .. }
            | Self::QuestionAnswered { .. }
            | Self::BudgetExceeded { .. }
            | Self::RunFinished { .. }
            | Self::CapacitySnapshot { .. }
            | Self::PoolExhausted { .. }
            | Self::PlanAmended { .. }
            | Self::DesignDefect { .. } => None,
        }
    }

    pub fn halt_carrier(&self) -> Option<HaltCarrier> {
        match self {
            Self::AttemptFinished { data } if data.halts_run() => Some(HaltCarrier::TaskFailure {
                key: data.key,
                generation: data.generation,
                attempt: data.attempt,
            }),
            Self::QuestionAnswered { data } if data.halts_run() => {
                Some(HaltCarrier::DeclinedQuestion {
                    key: data.key,
                    question: data.question.clone(),
                })
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopologyEvent {
    pub ts: String,
    #[serde(flatten)]
    pub body: TopologyEventBody,
}

impl TopologyEvent {
    pub fn now(body: TopologyEventBody) -> Self {
        Self {
            ts: crate::util::rfc3339_utc_now(),
            body,
        }
    }
}

#[cfg(test)]
mod tests;
