//! A read-only snapshot of a repository's runs and a machine's usage pools.
//!
//! Taking a snapshot starts no work and sets no allowance aside; it only reports.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;
use std::path::PathBuf;

use serde::{Serialize, Serializer};

use crate::capacity::PoolKind;
use crate::capacity::calibrate::BP_SCALE;
use crate::ir::{Effort, TaskKind};
use crate::util::rfc3339_utc;

mod allowance;
mod text;

pub use allowance::WindowsFileError;

/// The version of the snapshot's JSON shape.
pub const SCHEMA: u32 = 1;

const PER_PERCENT: u32 = BP_SCALE / 100;

const RUN_ID_LENGTH: usize = 26;

const CROCKFORD: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Whole seconds since the Unix epoch, written as UTC text that is RFC 3339 up to the year 9999.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Timestamp(u64);

impl Timestamp {
    /// The moment `seconds` after the Unix epoch.
    pub fn from_unix(seconds: u64) -> Self {
        Self(seconds)
    }

    /// The whole seconds since the Unix epoch.
    pub fn unix(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&rfc3339_utc(self.0))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A whole percent from 0 to 100, serialized as a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Percent(u8);

impl Percent {
    /// The share of `basis_points` out of 10,000 that is left, rounded down so that it never
    /// flatters; anything above 10,000 counts as everything.
    pub fn rounded_down(basis_points: u32) -> Self {
        Self::whole(basis_points.min(BP_SCALE) / PER_PERCENT)
    }

    /// The share of `basis_points` out of 10,000 that is used or kept back, rounded up so that it
    /// never flatters; anything above 10,000 counts as everything.
    pub fn rounded_up(basis_points: u32) -> Self {
        Self::whole(basis_points.min(BP_SCALE).div_ceil(PER_PERCENT))
    }

    /// The percent, from 0 to 100.
    pub fn get(self) -> u8 {
        self.0
    }

    fn whole(percent: u32) -> Self {
        Self(u8::try_from(percent).unwrap_or(100))
    }
}

/// A run or question id in the exact shape Upstroke makes, serialized as text.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Id(String);

impl Id {
    /// A run id: 26 characters of upper-case Crockford base32 whose first is `0` to `7`. Any other
    /// text is `None`, because an id in another shape could hold private words.
    pub fn run(text: &str) -> Option<Self> {
        is_run_id(text).then(|| Self(text.to_owned()))
    }

    /// A question id: `q-` followed by a run id. Any other text is `None`.
    pub fn question(text: &str) -> Option<Self> {
        let run = text.strip_prefix("q-")?;
        is_run_id(run).then(|| Self(text.to_owned()))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn is_run_id(text: &str) -> bool {
    // A ULID's 26 characters carry 130 bits for its 128, so the first is at most 7.
    text.len() == RUN_ID_LENGTH
        && matches!(text.chars().next(), Some('0'..='7'))
        && text.chars().all(|digit| CROCKFORD.contains(digit))
}

/// One read-only view of a repository's runs and a machine's usage pools.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Snapshot {
    /// The version of this shape, [`SCHEMA`].
    pub schema: u32,
    /// The version of Upstroke that took the snapshot.
    pub upstroke_version: &'static str,
    /// When the snapshot was taken.
    pub taken_at: Timestamp,
    /// Whether names that can identify an account are shown.
    pub names_shown: bool,
    /// The repository's runs.
    pub queue: Queue,
    /// What is left of the machine's usage allowance.
    pub allowance: Allowance,
    /// The capacity grants that runs hold.
    pub grants: Grants,
    /// How many warnings about settings and usage records were left out, because their text can
    /// hold names and paths.
    pub hidden_warnings: usize,
}

impl Snapshot {
    /// The snapshot as pretty-printed JSON with no trailing newline. Every character outside
    /// ASCII, and U+007F, is written as its `\u` escape, so no console encoding can damage it.
    ///
    /// # Errors
    ///
    /// Returns the serializer's error if the snapshot can't be written as JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self).map(|json| ascii_only(&json))
    }

    /// The snapshot as text for a person to read, with a line feed after every line. It is drawn
    /// from the snapshot alone, and no value in it can add a line or a control character.
    pub fn to_text(&self) -> String {
        text::render(self)
    }
}

/// What to take a snapshot of.
#[derive(Debug, Clone)]
pub struct Options {
    /// The repository whose settings are read.
    pub repo_root: PathBuf,
    /// The pools file to read, `None` for the machine's own.
    pub pools_path: Option<PathBuf>,
    /// Whether names that can identify an account are shown.
    pub names: bool,
    /// A document saved from `upstroke capacity --windows` to read as well, `None` for none.
    pub windows_file: Option<PathBuf>,
}

/// Takes one read-only snapshot at the current time. It starts no work and sets no allowance
/// aside, and it reads the saved windows file, when one is named, before it reads the clock.
///
/// # Errors
///
/// Returns a [`WindowsFileError`] when the saved windows file can't be used.
pub fn take(options: &Options) -> Result<Snapshot, WindowsFileError> {
    take_at(options, crate::util::unix_seconds_now)
}

fn take_at(options: &Options, clock: impl FnOnce() -> u64) -> Result<Snapshot, WindowsFileError> {
    // Read before the clock, so that nothing the file holds can be newer than the snapshot.
    let document = allowance::read_windows_file(options.windows_file.as_deref())?;
    let taken_at = Timestamp::from_unix(clock());
    let now = taken_at.unix();
    let (allowance, hidden_warnings) = allowance::read(options, document.as_ref(), now);
    Ok(Snapshot {
        schema: SCHEMA,
        upstroke_version: env!("CARGO_PKG_VERSION"),
        taken_at,
        names_shown: options.names,
        queue: Queue::NotAvailable {
            reason: QueueGap::NotReadByThisVersion,
        },
        allowance,
        grants: Grants::NotAvailable {
            reason: GrantsGap::NoRunAsksYet,
        },
        hidden_warnings,
    })
}

/// The repository's runs: it either holds them or says why it doesn't.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Queue {
    /// The runs aren't shown, for the reason given.
    NotAvailable {
        /// Why the runs aren't shown.
        reason: QueueGap,
    },
    /// The repository's unfinished runs, and how many of the others there are.
    Read(Runs),
}

/// Why the repository's runs aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum QueueGap {
    /// There is no runs folder here.
    NoRunsFolder,
    /// The runs folder can't be read.
    RunsFolderUnreadable,
    /// This version doesn't read runs yet.
    NotReadByThisVersion,
}

/// The machine's usage allowance: it either holds what is left or says why it doesn't.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Allowance {
    /// The allowance isn't shown, for the reason given.
    NotAvailable {
        /// Why the allowance isn't shown.
        reason: AllowanceGap,
    },
    /// What is left in each of the machine's pools.
    Read(Pools),
}

/// Why the machine's usage allowance isn't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AllowanceGap {
    /// The settings can't be used.
    SettingsRefused,
}

/// The capacity grants that runs hold, or why they aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Grants {
    /// The grants aren't shown, for the reason given.
    NotAvailable {
        /// Why the grants aren't shown.
        reason: GrantsGap,
    },
}

/// Why the capacity grants aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum GrantsGap {
    /// No run asks the capacity handler for a grant yet.
    NoRunAsksYet,
}

/// The repository's unfinished runs, and how many of the other runs and folders there are.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Runs {
    /// One entry per unfinished run.
    pub runs: Vec<Run>,
    /// How many runs have finished.
    pub finished_runs: usize,
    /// How many runs an older version of Upstroke wrote, which the overview doesn't read.
    pub older_format_runs: usize,
    /// The runs that couldn't be read, `None` for an id that isn't in Upstroke's shape.
    pub unreadable_runs: Vec<Option<Id>>,
    /// How many folders among the runs hold no run.
    pub folders_without_a_run: usize,
}

/// One unfinished run, with its tasks that could start, are running or wait.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Run {
    /// The run's id, `None` when it isn't in Upstroke's shape.
    pub run: Option<Id>,
    /// Where the run stands.
    pub state: RunState,
    /// When the run's last event was written, when that is known.
    pub last_event_at: Option<Timestamp>,
    /// How many places the run has for its tasks, and how many are in use.
    pub places: Places,
    /// How many of the plan's own tasks there are, and how many have merged or failed.
    pub tasks: TaskCounts,
    /// The command that continues the run, `None` while a process holds it or when its id has
    /// another shape.
    pub next_command: Option<String>,
    /// The steps that could start now, in the run's own order.
    pub could_start: Vec<Startable>,
    /// The tasks with a step under way.
    pub running: Vec<Running>,
    /// The tasks that wait, each with every reason it waits.
    pub waiting: Vec<Waiting>,
}

/// How many places a run has for its tasks, and how many are in use.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Places {
    /// How many tasks the run lets work at once.
    pub limit: u32,
    /// How many places are in use.
    pub in_use: u32,
}

/// How many of the plan's own tasks there are, and how many have merged or failed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct TaskCounts {
    /// How many tasks the plan has.
    pub total: u32,
    /// How many of them have merged.
    pub merged: u32,
    /// How many of them have failed.
    pub failed: u32,
}

/// Where an unfinished run stands.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum RunState {
    /// A process holds the run and starts its next steps.
    Running,
    /// The run stopped to wait for answers to its questions.
    WaitingForAnswers,
    /// The run stopped at its budget.
    AtRunBudget,
    /// The run stopped at a task's budget.
    AtTaskBudget,
    /// The run stopped, and none of the other states says why.
    Stopped,
}

/// A task as the plan numbers it. Its id and title are there only when names were asked for.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Task {
    /// The task's number, from 1, written as `task`.
    #[serde(rename = "task")]
    pub number: u32,
    /// The plan's task this one repairs, for a repair the run made.
    pub repair_of: Option<u32>,
    /// What kind of work the task is.
    pub kind: TaskKind,
    /// The task's id in the plan, when names were asked for.
    pub id: Option<String>,
    /// The task's title in the plan, when names were asked for.
    pub title: Option<String>,
}

/// The worker's agent and model, `None` where this version doesn't know the word.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Route {
    /// The agent that does the work, when this version knows it.
    pub agent: Option<&'static str>,
    /// The model the agent runs, when this version knows it.
    pub model: Option<&'static str>,
    /// The effort the worker is asked for, when one is set.
    pub effort: Option<Effort>,
}

/// A task with a step that could start now. The task's fields are written beside `step`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Startable {
    /// The task.
    #[serde(flatten)]
    pub task: Task,
    /// The step that could start.
    pub step: Step,
}

/// A step that could start now, written with its word under `kind`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Step {
    /// The task's attempt passed, and its merge is first in line.
    Merge,
    /// The task's last attempt may be tried again.
    Retry {
        /// Who would make the attempt.
        route: Route,
    },
    /// The task's first attempt, now that the tasks it needs have merged.
    Start {
        /// The tasks it needs, all of them merged.
        needs: Vec<u32>,
        /// Who would make the attempt.
        route: Route,
    },
}

/// A task with a step under way. The task's fields are written beside `doing`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Running {
    /// The task.
    #[serde(flatten)]
    pub task: Task,
    /// The step under way.
    pub doing: Doing,
    /// When the step started, when that is known.
    pub since: Option<Timestamp>,
}

/// A step under way, written with its word under `kind`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Doing {
    /// An attempt at the task.
    Attempt {
        /// Who makes the attempt.
        route: Route,
    },
    /// The task's merge.
    Merge,
}

/// A task that can't start yet, with every reason it waits. The task's fields are written beside
/// `reasons`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Waiting {
    /// The task.
    #[serde(flatten)]
    pub task: Task,
    /// Why the task waits.
    pub reasons: Vec<WaitReason>,
}

/// Why a task waits, written with its word under `code`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum WaitReason {
    /// It needs tasks that are not merged yet.
    NeedsTask {
        /// The tasks it needs that are not merged yet.
        tasks: Vec<u32>,
    },
    /// It depends on tasks that failed, directly or not.
    Blocked {
        /// The failed tasks it depends on, directly or not.
        tasks: Vec<u32>,
    },
    /// It needs your answer to a question.
    NeedsAnswer {
        /// The question, `None` when its id isn't in Upstroke's shape.
        question: Option<Id>,
    },
    /// Its question is answered, and the run hasn't read the answer yet.
    AnswerNotRead {
        /// The question, `None` when its id isn't in Upstroke's shape.
        question: Option<Id>,
    },
    /// Repairs are under way for it.
    NeedsRepair {
        /// The repairs under way for it.
        tasks: Vec<u32>,
    },
    /// It waits a while before trying again.
    BackingOff,
    /// It is done, and the repairs of other tasks hold the same files.
    BehindRepair {
        /// The tasks whose repairs hold the same files.
        tasks: Vec<u32>,
    },
    /// It is done, and another merge goes first.
    WaitingToMerge,
    /// It was under way when the run stopped, and a resume settles it.
    Interrupted,
    /// Another task holds files it may change.
    FilesInUse,
    /// Every place the run has for its tasks is in use.
    NoFreePlace,
    /// The run stopped at its budget.
    RunAtBudget,
    /// The run halted at a task.
    RunHalted {
        /// The task that halted it.
        tasks: Vec<u32>,
    },
    /// This version can't say why.
    Unknown,
}

/// What is left in each of the machine's pools.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Pools {
    /// One entry per pool set up on this machine.
    pub pools: Vec<Pool>,
    /// What a saved windows document gave, `None` when none was named.
    pub windows_file: Option<WindowsFile>,
}

/// What a saved windows document gave, when one was named.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct WindowsFile {
    /// Which logins the document is taken to come from.
    pub login: Login,
    /// How many of the document's entries match no pool set up here.
    pub unmatched_pools: usize,
}

/// Nothing in the document says which login it came from, so the snapshot says what was assumed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Login {
    /// The document is taken to come from the same logins as the pools set up here.
    AssumedSame,
}

/// What is left in one pool, and the readings behind that figure.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Pool {
    /// The agent, when this version knows it.
    pub agent: Option<&'static str>,
    /// The pool's number among those of the same agent, from 1.
    pub number: usize,
    /// The pool's name, only when names are shown.
    pub name: Option<String>,
    /// How the pool is metered, written as the word its settings use.
    #[serde(serialize_with = "kind_text")]
    pub kind: PoolKind,
    /// The number of the first pool of the same agent that draws on the same account.
    pub same_account_as: Option<usize>,
    /// The share of the pool kept back as its reserve, rounded up.
    pub reserve_percent: Percent,
    /// The pool's safety margin, as a share rounded up.
    pub safety_margin_percent: Percent,
    /// What is left in the pool.
    pub left: Left,
    /// When the limit behind `left` resets, when that is known.
    pub resets_at: Option<Timestamp>,
    /// What `left` was drawn from, when anything was.
    pub source: Option<Source>,
    /// When the figure was measured, or `None` when that isn't known. A provider's stored report
    /// doesn't say, so for `ProviderReport` this is when the refresh that stored it started.
    pub measured_at: Option<Timestamp>,
    /// When the figure reached this machine, if known: for `ProviderReport`, not before this time.
    pub received_at: Option<Timestamp>,
    /// The readings of the saved windows document that count for this pool.
    pub windows: Vec<Window>,
    /// The readings of the saved windows document that don't count for this pool.
    pub left_out: Vec<LeftOut>,
}

/// What is left in a pool.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Left {
    /// An upper bound on the share left after the pool's reserve, rounded down. 0 means under 1%.
    AtMost {
        /// The share left, from 0 to 100.
        percent: Percent,
    },
    /// The pool is used up until its limit resets.
    UsedUp,
    /// The pool has no limit.
    NoLimit,
    /// What is left isn't known, for the reason given. No unknown is shown as 0 or 100.
    Unknown {
        /// Why what is left isn't known.
        reason: UnknownReason,
    },
}

/// Where a pool's figure comes from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Source {
    /// A reading in the saved windows document.
    WindowsFile,
    /// A usage report the provider gave.
    ProviderReport,
    /// The spend this machine recorded.
    OwnSpend,
    /// A limit recorded in a run's log.
    RunLog,
}

/// Why what is left in a pool isn't known.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnknownReason {
    /// A limit was recorded, and no reset time recorded with it can be read.
    LimitWithoutReset,
    /// A limit was recorded and its reset has passed, but nothing has shown what is left since.
    LimitResetPassed,
    /// This version can't use the pool's agent.
    AgentNotKnown,
    /// Only some of the account's models were measured.
    OnlyModelsMeasured,
    /// The pool names a usage provider, and no stored report gives a figure.
    NoUsableReport,
    /// Nothing has measured the pool.
    NotMeasured,
    /// A reading of the saved windows document doesn't count, for the reason given. It is
    /// written as that reason's word alone.
    #[serde(untagged)]
    LeftOut(LeftOutReason),
}

/// One reading of a usage window in the saved windows document.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Window {
    /// How long the window lasts.
    pub window: WindowPeriod,
    /// What use the window counts.
    pub covers: Covers,
    /// The share of the window used, rounded up from the hundredth of a percent the capacity
    /// engine keeps.
    pub used_percent: Percent,
    /// When the window resets, when the document says.
    pub resets_at: Option<Timestamp>,
    /// When the reading was measured, `None` when the document doesn't say.
    pub measured_at: Option<Timestamp>,
    /// When the reading was received.
    pub received_at: Timestamp,
}

/// How long a usage window lasts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum WindowPeriod {
    /// Five hours.
    FiveHour,
    /// A week.
    Week,
}

/// What use a usage window counts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Covers {
    /// Everything the account uses.
    Account,
    /// Gemini models only.
    GeminiModels,
    /// Opus models only.
    OpusModels,
    /// Sonnet models only.
    SonnetModels,
    /// Haiku models only.
    HaikuModels,
    /// Fable models only.
    FableModels,
    /// Third-party models only.
    ThirdPartyModels,
}

/// A reading in the saved document that doesn't count. `window` and `covers` are both missing
/// when the document has no reading for the pool at all.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct LeftOut {
    /// How long the window lasts, when there is a window.
    pub window: Option<WindowPeriod>,
    /// What use the window counts, when there is a window.
    pub covers: Option<Covers>,
    /// Why the reading doesn't count.
    pub reason: LeftOutReason,
}

/// Why a reading in the saved windows document doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LeftOutReason {
    /// The document's entry for the pool wasn't read.
    PoolNotRead,
    /// The document marks the window as unreadable.
    WindowNotRead,
    /// The reading is dated too far ahead of this clock.
    ReadingFromTheFuture,
    /// The reading is too old to count.
    ReadingTooOld,
    /// The window has reset since the reading.
    WindowResetPassed,
    /// The reading can't be used for another reason.
    ReadingNotUsable,
}

fn ascii_only(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for character in json.chars() {
        // U+007F is ASCII, but it is a control character that a console can act on.
        if character.is_ascii() && character != '\u{7f}' {
            escaped.push(character);
        } else {
            let mut units = [0_u16; 2];
            for unit in character.encode_utf16(&mut units).iter() {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}

fn kind_text<S: Serializer>(kind: &PoolKind, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN_REASONS: [(UnknownReason, &str); 6] = [
        (UnknownReason::LimitWithoutReset, "limit-without-reset"),
        (UnknownReason::LimitResetPassed, "limit-reset-passed"),
        (UnknownReason::AgentNotKnown, "agent-not-known"),
        (UnknownReason::OnlyModelsMeasured, "only-models-measured"),
        (UnknownReason::NoUsableReport, "no-usable-report"),
        (UnknownReason::NotMeasured, "not-measured"),
    ];

    const LEFT_OUT_REASONS: [(LeftOutReason, &str); 6] = [
        (LeftOutReason::PoolNotRead, "pool-not-read"),
        (LeftOutReason::WindowNotRead, "window-not-read"),
        (
            LeftOutReason::ReadingFromTheFuture,
            "reading-from-the-future",
        ),
        (LeftOutReason::ReadingTooOld, "reading-too-old"),
        (LeftOutReason::WindowResetPassed, "window-reset-passed"),
        (LeftOutReason::ReadingNotUsable, "reading-not-usable"),
    ];

    const RUN: &str = "01JFZ3Q8K4M2N6P7R9S0T1V2W3";
    const HEAD: &str = "01JFZ3Q8K4M2N6P7R9S0T1V2W";
    const TAIL: &str = "1JFZ3Q8K4M2N6P7R9S0T1V2W3";

    const TAKEN: u64 = 1_797_948_191;

    const LATER_RESET: u64 = 1_798_189_200;

    const SOON_RESET: u64 = 1_797_958_800;

    const STOPPED_RUN: &str = "01KXB3M9Q2T7V5W8Y1Z4C6D0EF";

    const EVERY_FIELD_JSON: &str = r#"{
  "schema": 1,
  "upstroke_version": "0.1.0",
  "taken_at": "2026-12-22T14:03:11Z",
  "names_shown": true,
  "queue": {
    "state": "read",
    "runs": [
      {
        "run": "01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
        "state": "stopped",
        "last_event_at": "2026-12-22T13:51:11Z",
        "places": {
          "limit": 2,
          "in_use": 0
        },
        "tasks": {
          "total": 6,
          "merged": 2,
          "failed": 0
        },
        "next_command": "upstroke resume 01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
        "could_start": [
          {
            "task": 2,
            "repair_of": null,
            "kind": "fix",
            "id": null,
            "title": null,
            "step": {
              "kind": "merge"
            }
          },
          {
            "task": 11,
            "repair_of": 2,
            "kind": "fix",
            "id": null,
            "title": null,
            "step": {
              "kind": "retry",
              "route": {
                "agent": "codex",
                "model": "gpt-6.2-astra",
                "effort": "high"
              }
            }
          },
          {
            "task": 4,
            "repair_of": null,
            "kind": "test",
            "id": "t-json",
            "title": "Write the JSON",
            "step": {
              "kind": "start",
              "needs": [
                1,
                6
              ],
              "route": {
                "agent": "claude-code",
                "model": "claude-sonnet-5-5",
                "effort": "medium"
              }
            }
          }
        ],
        "running": [],
        "waiting": [
          {
            "task": 5,
            "repair_of": null,
            "kind": "docs",
            "id": null,
            "title": null,
            "reasons": [
              {
                "code": "needs-task",
                "tasks": [
                  2,
                  3
                ]
              },
              {
                "code": "blocked",
                "tasks": [
                  8
                ]
              },
              {
                "code": "needs-answer",
                "question": "q-01JFZ3Q8K4M2N6P7R9S0T1V2W3"
              },
              {
                "code": "answer-not-read",
                "question": null
              },
              {
                "code": "needs-repair",
                "tasks": [
                  11
                ]
              },
              {
                "code": "backing-off"
              },
              {
                "code": "behind-repair",
                "tasks": [
                  2
                ]
              },
              {
                "code": "waiting-to-merge"
              },
              {
                "code": "interrupted"
              },
              {
                "code": "files-in-use"
              },
              {
                "code": "no-free-place"
              },
              {
                "code": "run-at-budget"
              },
              {
                "code": "run-halted",
                "tasks": [
                  9
                ]
              },
              {
                "code": "unknown"
              }
            ]
          }
        ]
      },
      {
        "run": null,
        "state": "running",
        "last_event_at": null,
        "places": {
          "limit": 2,
          "in_use": 2
        },
        "tasks": {
          "total": 3,
          "merged": 1,
          "failed": 0
        },
        "next_command": null,
        "could_start": [],
        "running": [
          {
            "task": 2,
            "repair_of": null,
            "kind": "implement",
            "id": null,
            "title": null,
            "doing": {
              "kind": "attempt",
              "route": {
                "agent": "codex",
                "model": null,
                "effort": null
              }
            },
            "since": "2026-12-22T14:01:11Z"
          },
          {
            "task": 3,
            "repair_of": null,
            "kind": "test",
            "id": null,
            "title": null,
            "doing": {
              "kind": "merge"
            },
            "since": null
          }
        ],
        "waiting": []
      }
    ],
    "finished_runs": 12,
    "older_format_runs": 3,
    "unreadable_runs": [
      "01JFZ3Q8K4M2N6P7R9S0T1V2W3",
      null
    ],
    "folders_without_a_run": 1
  },
  "allowance": {
    "state": "read",
    "pools": [
      {
        "agent": "claude-code",
        "number": 1,
        "name": "work",
        "kind": "subscription-window",
        "same_account_as": null,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "at-most",
          "percent": 62
        },
        "resets_at": "2026-12-25T09:00:00Z",
        "source": "windows-file",
        "measured_at": "2026-12-22T14:01:11Z",
        "received_at": "2026-12-22T14:02:11Z",
        "windows": [
          {
            "window": "week",
            "covers": "account",
            "used_percent": 28,
            "resets_at": "2026-12-25T09:00:00Z",
            "measured_at": "2026-12-22T14:01:11Z",
            "received_at": "2026-12-22T14:02:11Z"
          }
        ],
        "left_out": [
          {
            "window": "five-hour",
            "covers": "account",
            "reason": "window-reset-passed"
          }
        ]
      },
      {
        "agent": "claude-code",
        "number": 2,
        "name": null,
        "kind": "subscription-window",
        "same_account_as": 1,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "used-up"
        },
        "resets_at": "2026-12-22T17:00:00Z",
        "source": "run-log",
        "measured_at": null,
        "received_at": null,
        "windows": [],
        "left_out": []
      },
      {
        "agent": "codex",
        "number": 1,
        "name": null,
        "kind": "credits",
        "same_account_as": null,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "at-most",
          "percent": 0
        },
        "resets_at": null,
        "source": "own-spend",
        "measured_at": "2026-12-22T14:03:11Z",
        "received_at": null,
        "windows": [],
        "left_out": []
      },
      {
        "agent": "codex",
        "number": 2,
        "name": null,
        "kind": "subscription-window",
        "same_account_as": null,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "at-most",
          "percent": 12
        },
        "resets_at": "2026-12-22T17:00:00Z",
        "source": "provider-report",
        "measured_at": "2026-12-22T11:03:11Z",
        "received_at": "2026-12-22T11:03:11Z",
        "windows": [],
        "left_out": []
      },
      {
        "agent": "copilot",
        "number": 1,
        "name": null,
        "kind": "unmetered",
        "same_account_as": null,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "no-limit"
        },
        "resets_at": null,
        "source": null,
        "measured_at": null,
        "received_at": null,
        "windows": [],
        "left_out": []
      },
      {
        "agent": null,
        "number": 1,
        "name": null,
        "kind": "subscription-window",
        "same_account_as": null,
        "reserve_percent": 10,
        "safety_margin_percent": 15,
        "left": {
          "state": "unknown",
          "reason": "pool-not-read"
        },
        "resets_at": null,
        "source": null,
        "measured_at": null,
        "received_at": null,
        "windows": [],
        "left_out": [
          {
            "window": null,
            "covers": null,
            "reason": "pool-not-read"
          }
        ]
      }
    ],
    "windows_file": {
      "login": "assumed-same",
      "unmatched_pools": 2
    }
  },
  "grants": {
    "state": "not-available",
    "reason": "no-run-asks-yet"
  },
  "hidden_warnings": 2
}"#;

    #[test]
    fn a_share_left_rounds_down_and_a_share_used_rounds_up() {
        assert_eq!(Percent::rounded_down(6_245).get(), 62);
        assert_eq!(Percent::rounded_down(99).get(), 0);
        assert_eq!(Percent::rounded_up(310).get(), 4);
        assert_eq!(Percent::rounded_up(0).get(), 0);
        for above in [10_001, u32::MAX] {
            assert_eq!(Percent::rounded_down(above).get(), 100);
            assert_eq!(Percent::rounded_up(above).get(), 100);
        }
    }

    #[test]
    fn ids_in_the_shape_upstroke_makes_are_accepted_as_written() {
        for first in '0'..='7' {
            let text = format!("{first}{TAIL}");
            assert_eq!(Id::run(&text).map(|id| id.to_string()), Some(text));
        }
        for last in CROCKFORD.chars() {
            let text = format!("{HEAD}{last}");
            assert_eq!(Id::run(&text).map(|id| id.to_string()), Some(text));
        }
        let question = format!("q-{RUN}");
        let accepted = Id::question(&question).map(|id| id.to_string());
        assert_eq!(accepted, Some(question));
    }

    #[test]
    fn an_id_in_any_other_shape_is_refused() {
        let mut refused = vec![
            RUN.to_lowercase(),
            HEAD.to_owned(),
            format!("{RUN}0"),
            String::new(),
            format!("q-{RUN}"),
        ];
        for first in ['8', '9', 'A', 'Z'] {
            refused.push(format!("{first}{TAIL}"));
        }
        for excluded in ['I', 'L', 'O', 'U'] {
            refused.push(format!("{HEAD}{excluded}"));
        }
        for text in &refused {
            assert!(Id::run(text).is_none(), "{text:?}");
            let question = format!("q-{text}");
            assert!(Id::question(&question).is_none(), "{question:?}");
        }
        for text in [RUN.to_owned(), format!("Q-{RUN}"), format!("q{RUN}")] {
            assert!(Id::question(&text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn a_snapshot_whose_halves_are_both_missing_serializes_to_exactly_this_json() {
        let snapshot = Snapshot {
            schema: SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(1_797_948_191),
            names_shown: false,
            queue: Queue::NotAvailable {
                reason: QueueGap::NotReadByThisVersion,
            },
            allowance: Allowance::NotAvailable {
                reason: AllowanceGap::SettingsRefused,
            },
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings: 2,
        };
        let expected = [
            "{",
            "  \"schema\": 1,",
            "  \"upstroke_version\": \"0.1.0\",",
            "  \"taken_at\": \"2026-12-22T14:03:11Z\",",
            "  \"names_shown\": false,",
            "  \"queue\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"not-read-by-this-version\"",
            "  },",
            "  \"allowance\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"settings-refused\"",
            "  },",
            "  \"grants\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"no-run-asks-yet\"",
            "  },",
            "  \"hidden_warnings\": 2",
            "}",
        ]
        .join("\n");
        let json = snapshot.to_json().expect("the snapshot serializes");
        assert_eq!(json, expected);
    }

    #[test]
    fn characters_outside_ascii_and_delete_are_escaped_and_the_string_parses_back_unchanged() {
        let text = "caf\u{e9} \u{202e}x\u{7f}y \u{1f600}";
        let serialized = serde_json::to_string(text).expect("a string serializes");
        let escaped = ascii_only(&serialized);
        assert_eq!(escaped, r#""caf\u00e9 \u202ex\u007fy \ud83d\ude00""#);
        let parsed: String = serde_json::from_str(&escaped).expect("it parses");
        assert_eq!(parsed, text);
    }

    #[test]
    fn each_of_the_twelve_reasons_a_pool_is_unknown_is_written_as_its_exact_word() {
        let wrapped = LEFT_OUT_REASONS.map(|(why, word)| (UnknownReason::LeftOut(why), word));
        for (reason, word) in OWN_REASONS.into_iter().chain(wrapped) {
            let left = Left::Unknown { reason };
            let json = serde_json::to_value(left).expect("a pool's state serializes");
            let expected = serde_json::json!({"state": "unknown", "reason": word});
            assert_eq!(json, expected);
        }
    }

    #[test]
    fn a_subscription_window_pool_serializes_to_exactly_this_json_value() {
        let measured = Timestamp::from_unix(1_797_948_071);
        let received = Timestamp::from_unix(1_797_948_131);
        let resets = Timestamp::from_unix(1_798_189_200);
        let account = Window {
            window: WindowPeriod::Week,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(2_755),
            resets_at: Some(resets),
            measured_at: Some(measured),
            received_at: received,
        };
        let opus = Window {
            window: WindowPeriod::Week,
            covers: Covers::OpusModels,
            used_percent: Percent::rounded_up(4_000),
            resets_at: None,
            measured_at: None,
            received_at: received,
        };
        let reset_passed = LeftOut {
            window: Some(WindowPeriod::FiveHour),
            covers: Some(Covers::Account),
            reason: LeftOutReason::WindowResetPassed,
        };
        let too_old = LeftOut {
            window: Some(WindowPeriod::Week),
            covers: Some(Covers::SonnetModels),
            reason: LeftOutReason::ReadingTooOld,
        };
        let pool = Pool {
            agent: Some("claude-code"),
            number: 2,
            name: Some("work".to_owned()),
            kind: PoolKind::SubscriptionWindow,
            same_account_as: Some(1),
            reserve_percent: Percent::rounded_up(1_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left: Left::AtMost {
                percent: Percent::rounded_down(6_245),
            },
            resets_at: Some(resets),
            source: Some(Source::WindowsFile),
            measured_at: Some(measured),
            received_at: Some(received),
            windows: vec![account, opus],
            left_out: vec![reset_passed, too_old],
        };
        let expected = serde_json::json!({
            "agent": "claude-code",
            "number": 2,
            "name": "work",
            "kind": "subscription-window",
            "same_account_as": 1,
            "reserve_percent": 10,
            "safety_margin_percent": 15,
            "left": {"state": "at-most", "percent": 62},
            "resets_at": "2026-12-25T09:00:00Z",
            "source": "windows-file",
            "measured_at": "2026-12-22T14:01:11Z",
            "received_at": "2026-12-22T14:02:11Z",
            "windows": [
                {
                    "window": "week",
                    "covers": "account",
                    "used_percent": 28,
                    "resets_at": "2026-12-25T09:00:00Z",
                    "measured_at": "2026-12-22T14:01:11Z",
                    "received_at": "2026-12-22T14:02:11Z"
                },
                {
                    "window": "week",
                    "covers": "opus-models",
                    "used_percent": 40,
                    "resets_at": null,
                    "measured_at": null,
                    "received_at": "2026-12-22T14:02:11Z"
                }
            ],
            "left_out": [
                {"window": "five-hour", "covers": "account", "reason": "window-reset-passed"},
                {"window": "week", "covers": "sonnet-models", "reason": "reading-too-old"}
            ]
        });
        let json = serde_json::to_value(&pool).expect("a pool serializes");
        assert_eq!(json, expected);
    }

    #[test]
    fn an_allowance_that_was_read_is_tagged_read_beside_its_pools_and_windows_file() {
        let allowance = Allowance::Read(Pools {
            pools: Vec::new(),
            windows_file: None,
        });
        let json = serde_json::to_value(&allowance).expect("an allowance serializes");
        let expected = serde_json::json!({"state": "read", "pools": [], "windows_file": null});
        assert_eq!(json, expected);
    }

    #[test]
    fn a_queue_that_was_read_is_tagged_read_beside_its_runs_and_counts() {
        let queue = Queue::Read(Runs {
            runs: Vec::new(),
            finished_runs: 12,
            older_format_runs: 3,
            unreadable_runs: vec![Id::run(RUN), None],
            folders_without_a_run: 1,
        });
        let json = serde_json::to_value(&queue).expect("a queue serializes");
        let expected = serde_json::json!({
            "state": "read",
            "runs": [],
            "finished_runs": 12,
            "older_format_runs": 3,
            "unreadable_runs": [RUN, null],
            "folders_without_a_run": 1
        });
        assert_eq!(json, expected);
    }

    #[test]
    fn a_waiting_task_writes_all_fourteen_reasons_as_exactly_these_values() {
        use serde_json::json;

        let asked = format!("q-{RUN}");
        let question = Id::question(&asked);
        let table: [(WaitReason, serde_json::Value); 14] = [
            (
                WaitReason::NeedsTask { tasks: vec![2, 3] },
                json!({"code": "needs-task", "tasks": [2, 3]}),
            ),
            (
                WaitReason::Blocked { tasks: vec![8] },
                json!({"code": "blocked", "tasks": [8]}),
            ),
            (
                WaitReason::NeedsAnswer { question },
                json!({"code": "needs-answer", "question": asked}),
            ),
            (
                WaitReason::AnswerNotRead { question: None },
                json!({"code": "answer-not-read", "question": null}),
            ),
            (
                WaitReason::NeedsRepair { tasks: vec![11] },
                json!({"code": "needs-repair", "tasks": [11]}),
            ),
            (WaitReason::BackingOff, json!({"code": "backing-off"})),
            (
                WaitReason::BehindRepair { tasks: vec![2] },
                json!({"code": "behind-repair", "tasks": [2]}),
            ),
            (
                WaitReason::WaitingToMerge,
                json!({"code": "waiting-to-merge"}),
            ),
            (WaitReason::Interrupted, json!({"code": "interrupted"})),
            (WaitReason::FilesInUse, json!({"code": "files-in-use"})),
            (WaitReason::NoFreePlace, json!({"code": "no-free-place"})),
            (WaitReason::RunAtBudget, json!({"code": "run-at-budget"})),
            (
                WaitReason::RunHalted { tasks: vec![9] },
                json!({"code": "run-halted", "tasks": [9]}),
            ),
            (WaitReason::Unknown, json!({"code": "unknown"})),
        ];
        let (reasons, values): (Vec<_>, Vec<_>) = table.into_iter().unzip();
        let waiting = Waiting {
            task: plain(5, TaskKind::Docs),
            reasons,
        };
        let expected = json!({
            "task": 5,
            "repair_of": null,
            "kind": "docs",
            "id": null,
            "title": null,
            "reasons": values
        });
        let json = serde_json::to_value(&waiting).expect("a waiting task serializes");
        assert_eq!(json, expected);
    }

    #[test]
    fn every_step_and_every_doing_is_written_beside_its_task_as_exactly_this_json() {
        use serde_json::json;

        let astra = Route {
            agent: Some("codex"),
            model: Some("gpt-6.2-astra"),
            effort: Some(Effort::High),
        };
        let sonnet = Route {
            agent: Some("claude-code"),
            model: Some("claude-sonnet-5-5"),
            effort: Some(Effort::Medium),
        };
        let unknown_model = Route {
            agent: Some("codex"),
            model: None,
            effort: None,
        };
        let repair = Task {
            repair_of: Some(2),
            ..plain(11, TaskKind::Fix)
        };
        let named = Task {
            id: Some("t-json".to_owned()),
            title: Some("Write the JSON".to_owned()),
            ..plain(4, TaskKind::Test)
        };
        let could_start = vec![
            Startable {
                task: plain(2, TaskKind::Fix),
                step: Step::Merge,
            },
            Startable {
                task: repair,
                step: Step::Retry { route: astra },
            },
            Startable {
                task: named,
                step: Step::Start {
                    needs: vec![1, 6],
                    route: sonnet,
                },
            },
        ];
        let running = vec![
            Running {
                task: plain(2, TaskKind::Implement),
                doing: Doing::Attempt {
                    route: unknown_model,
                },
                since: Some(Timestamp::from_unix(1_797_948_071)),
            },
            Running {
                task: plain(3, TaskKind::Test),
                doing: Doing::Merge,
                since: None,
            },
        ];
        let expected_could_start = json!([
            {
                "task": 2,
                "repair_of": null,
                "kind": "fix",
                "id": null,
                "title": null,
                "step": {"kind": "merge"}
            },
            {
                "task": 11,
                "repair_of": 2,
                "kind": "fix",
                "id": null,
                "title": null,
                "step": {
                    "kind": "retry",
                    "route": {"agent": "codex", "model": "gpt-6.2-astra", "effort": "high"}
                }
            },
            {
                "task": 4,
                "repair_of": null,
                "kind": "test",
                "id": "t-json",
                "title": "Write the JSON",
                "step": {
                    "kind": "start",
                    "needs": [1, 6],
                    "route": {
                        "agent": "claude-code",
                        "model": "claude-sonnet-5-5",
                        "effort": "medium"
                    }
                }
            }
        ]);
        let expected_running = json!([
            {
                "task": 2,
                "repair_of": null,
                "kind": "implement",
                "id": null,
                "title": null,
                "doing": {
                    "kind": "attempt",
                    "route": {"agent": "codex", "model": null, "effort": null}
                },
                "since": "2026-12-22T14:01:11Z"
            },
            {
                "task": 3,
                "repair_of": null,
                "kind": "test",
                "id": null,
                "title": null,
                "doing": {"kind": "merge"},
                "since": null
            }
        ]);
        let startable = serde_json::to_value(&could_start).expect("the steps serialize");
        assert_eq!(startable, expected_could_start);
        let under_way = serde_json::to_value(&running).expect("the running tasks serialize");
        assert_eq!(under_way, expected_running);
    }

    #[test]
    fn the_json_format_changes_only_on_purpose_so_every_field_is_written_exactly_like_this() {
        let snapshot = every_field("Write the JSON", "work");
        let json = snapshot.to_json().expect("the snapshot serializes");
        assert_eq!(json, EVERY_FIELD_JSON);
    }

    #[test]
    fn a_title_and_a_pool_name_outside_ascii_are_escaped_and_parse_back_unchanged() {
        let title = "Caf\u{e9} \u{201c}draft\u{201d} \u{202e}txt";
        let name = "na\u{ef}ve\u{2019}s \u{202e}pool";
        let snapshot = every_field(title, name);
        let json = snapshot.to_json().expect("the snapshot serializes");
        assert!(json.is_ascii(), "{json}");
        for code in ["\\u00e9", "\\u201c", "\\u202e", "\\u00ef", "\\u2019"] {
            assert!(json.contains(code), "{code} in {json}");
        }
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("the JSON parses");
        let title_at = parsed.pointer("/queue/runs/0/could_start/2/title");
        assert_eq!(title_at.and_then(serde_json::Value::as_str), Some(title));
        let name_at = parsed.pointer("/allowance/pools/0/name");
        assert_eq!(name_at.and_then(serde_json::Value::as_str), Some(name));
    }

    fn plain(number: u32, kind: TaskKind) -> Task {
        Task {
            number,
            repair_of: None,
            kind,
            id: None,
            title: None,
        }
    }

    fn ago(seconds: u64) -> Timestamp {
        Timestamp::from_unix(TAKEN - seconds)
    }

    fn at_most(basis_points: u32) -> Left {
        Left::AtMost {
            percent: Percent::rounded_down(basis_points),
        }
    }

    fn every_field(title: &str, name: &str) -> Snapshot {
        let runs = Runs {
            runs: vec![stopped_run(title), running_run()],
            finished_runs: 12,
            older_format_runs: 3,
            unreadable_runs: vec![Id::run(RUN), None],
            folders_without_a_run: 1,
        };
        Snapshot {
            schema: SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(TAKEN),
            names_shown: true,
            queue: Queue::Read(runs),
            allowance: Allowance::Read(every_pool(name)),
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings: 2,
        }
    }

    fn every_reason() -> Vec<WaitReason> {
        let question = Id::question(&format!("q-{RUN}"));
        vec![
            WaitReason::NeedsTask { tasks: vec![2, 3] },
            WaitReason::Blocked { tasks: vec![8] },
            WaitReason::NeedsAnswer { question },
            WaitReason::AnswerNotRead { question: None },
            WaitReason::NeedsRepair { tasks: vec![11] },
            WaitReason::BackingOff,
            WaitReason::BehindRepair { tasks: vec![2] },
            WaitReason::WaitingToMerge,
            WaitReason::Interrupted,
            WaitReason::FilesInUse,
            WaitReason::NoFreePlace,
            WaitReason::RunAtBudget,
            WaitReason::RunHalted { tasks: vec![9] },
            WaitReason::Unknown,
        ]
    }

    fn stopped_run(title: &str) -> Run {
        let astra = Route {
            agent: Some("codex"),
            model: Some("gpt-6.2-astra"),
            effort: Some(Effort::High),
        };
        let sonnet = Route {
            agent: Some("claude-code"),
            model: Some("claude-sonnet-5-5"),
            effort: Some(Effort::Medium),
        };
        let repair = Task {
            repair_of: Some(2),
            ..plain(11, TaskKind::Fix)
        };
        let named = Task {
            id: Some("t-json".to_owned()),
            title: Some(title.to_owned()),
            ..plain(4, TaskKind::Test)
        };
        let could_start = vec![
            Startable {
                task: plain(2, TaskKind::Fix),
                step: Step::Merge,
            },
            Startable {
                task: repair,
                step: Step::Retry { route: astra },
            },
            Startable {
                task: named,
                step: Step::Start {
                    needs: vec![1, 6],
                    route: sonnet,
                },
            },
        ];
        let waiting = Waiting {
            task: plain(5, TaskKind::Docs),
            reasons: every_reason(),
        };
        Run {
            run: Id::run(STOPPED_RUN),
            state: RunState::Stopped,
            last_event_at: Some(ago(720)),
            places: Places {
                limit: 2,
                in_use: 0,
            },
            tasks: TaskCounts {
                total: 6,
                merged: 2,
                failed: 0,
            },
            next_command: Some(format!("upstroke resume {STOPPED_RUN}")),
            could_start,
            running: Vec::new(),
            waiting: vec![waiting],
        }
    }

    fn running_run() -> Run {
        let unknown_model = Route {
            agent: Some("codex"),
            model: None,
            effort: None,
        };
        let attempt = Running {
            task: plain(2, TaskKind::Implement),
            doing: Doing::Attempt {
                route: unknown_model,
            },
            since: Some(ago(120)),
        };
        let merging = Running {
            task: plain(3, TaskKind::Test),
            doing: Doing::Merge,
            since: None,
        };
        Run {
            run: None,
            state: RunState::Running,
            last_event_at: None,
            places: Places {
                limit: 2,
                in_use: 2,
            },
            tasks: TaskCounts {
                total: 3,
                merged: 1,
                failed: 0,
            },
            next_command: None,
            could_start: Vec::new(),
            running: vec![attempt, merging],
            waiting: Vec::new(),
        }
    }

    fn pool(agent: Option<&'static str>, number: usize, kind: PoolKind, left: Left) -> Pool {
        Pool {
            agent,
            number,
            name: None,
            kind,
            same_account_as: None,
            reserve_percent: Percent::rounded_up(1_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left,
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn every_pool(name: &str) -> Pools {
        let window = Window {
            window: WindowPeriod::Week,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(2_755),
            resets_at: Some(Timestamp::from_unix(LATER_RESET)),
            measured_at: Some(ago(120)),
            received_at: ago(60),
        };
        let reset_passed = LeftOut {
            window: Some(WindowPeriod::FiveHour),
            covers: Some(Covers::Account),
            reason: LeftOutReason::WindowResetPassed,
        };
        let not_read = LeftOut {
            window: None,
            covers: None,
            reason: LeftOutReason::PoolNotRead,
        };
        let claude = Some("claude-code");
        let codex = Some("codex");
        let windowed = PoolKind::SubscriptionWindow;
        let measured = Pool {
            name: Some(name.to_owned()),
            resets_at: Some(Timestamp::from_unix(LATER_RESET)),
            source: Some(Source::WindowsFile),
            measured_at: Some(ago(120)),
            received_at: Some(ago(60)),
            windows: vec![window],
            left_out: vec![reset_passed],
            ..pool(claude, 1, windowed, at_most(6_245))
        };
        let used_up = Pool {
            same_account_as: Some(1),
            resets_at: Some(Timestamp::from_unix(SOON_RESET)),
            source: Some(Source::RunLog),
            ..pool(claude, 2, windowed, Left::UsedUp)
        };
        let spend = Pool {
            source: Some(Source::OwnSpend),
            measured_at: Some(ago(0)),
            ..pool(codex, 1, PoolKind::Credits, at_most(99))
        };
        let reported = Pool {
            resets_at: Some(Timestamp::from_unix(SOON_RESET)),
            source: Some(Source::ProviderReport),
            measured_at: Some(ago(10_800)),
            received_at: Some(ago(10_800)),
            ..pool(codex, 2, windowed, at_most(1_250))
        };
        let unmetered = pool(Some("copilot"), 1, PoolKind::Unmetered, Left::NoLimit);
        let reason = UnknownReason::LeftOut(LeftOutReason::PoolNotRead);
        let unread = Pool {
            left_out: vec![not_read],
            ..pool(None, 1, windowed, Left::Unknown { reason })
        };
        let windows_file = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools: 2,
        };
        Pools {
            pools: vec![measured, used_up, spend, reported, unmetered, unread],
            windows_file: Some(windows_file),
        }
    }
}
