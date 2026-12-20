#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::super::*;
use crate::events::{EventBody, GateSummary, PoolExhausted, TaskCommitted};
use crate::gates::ShellKind;
use crate::ir::{Artifact, ArtifactId, Effort, Plan, PlanSource, ResolvedEffortPolicy, TaskId};
use crate::review::ReviewPlan;
use crate::rundir::scratch_tree::ScratchTree;
use crate::topology::events::{
    CommitSha, DeferWaitElapsed4, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind,
    RunnerPolicy, TopologyEvent, TopologyEventBody, TopologyLimits,
};
use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
use crate::topology::schema::TOPOLOGY_SCHEMA;
use crate::util::{DurabilityLedger, DurableStep};
/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-event-funnel-<tag>-<pid>-<n>`
/// from a process-wide counter, pre-cleaned it with a discarded
/// `remove_dir_all` before it had any claim on the name, and returned a root
/// nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). The counter made two *concurrent* tags
/// distinct and did nothing about a second process, or a second run of this
/// one under a recycled pid, which starts its counter at zero again.
/// `acquire` refuses an occupied root rather than emptying it, keys on a ULID
/// no recycled pid can supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}
/// A log path, and the guard over the tree it is under.
///
/// The two travel together because they have to: a `log_path(..)` that
/// returned the `PathBuf` alone would drop its guard at the end of the
/// calling statement and reclaim the directory the path names. `Deref` is
/// what lets the call sites go on reading `&path`, `path.display()` and
/// `path.parent()` unchanged.
pub(super) struct LogFixture {
    /// Never read. It is here to be dropped at the end of the caller's
    /// scope, which is what reclaims the tree.
    _tree: ScratchTree,
    path: PathBuf,
}
impl std::ops::Deref for LogFixture {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}
/// `Deref` alone does not reach a generic `P: AsRef<Path>` parameter -- a
/// deref coercion applies at a coercion site and `fs::write(&path, ..)`
/// infers `P` from the argument instead -- so the fixture answers for both.
impl AsRef<Path> for LogFixture {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}
pub(super) fn log_path(tag: &str) -> LogFixture {
    let tree = scratch(tag);
    let path = tree.path().join("events.jsonl");
    LogFixture { _tree: tree, path }
}
pub(super) fn commit(sha: &str, message: &str) -> EventBody {
    EventBody::TaskCommitted {
        task: format!("task-for-{sha}"),
        data: TaskCommitted {
            sha: sha.to_owned(),
            message: message.to_owned(),
        },
    }
}
pub(super) fn lossy_duration_attempt() -> EventBody {
    EventBody::AttemptFinished {
        task: "t1".to_owned(),
        attempt: 1,
        rung: 0,
        profile: "impl-mid".to_owned(),
        data: Box::new(crate::events::AttemptRecord {
            attempt: 1,
            tier: "mid".to_owned(),
            model: "a-model".to_owned(),
            pool: None,
            resumed: false,
            duration: Duration::from_micros(1_500_123),
            cost_usd: None,
            reviews: Vec::new(),
            session_id: None,
            usage: None,
            failure: None,
        }),
        parking: None,
        transition: None,
        prepared_commit: None,
    }
}
pub(super) const LOSSY_CONSTRUCTED: Duration = Duration::from_micros(1_500_123);
pub(super) const LOSSY_AS_READ_BACK: Duration = Duration::from_millis(1_500);
pub(super) fn duration_of(body: &EventBody) -> Duration {
    match body {
        EventBody::AttemptFinished { data, .. } => data.duration,
        other => panic!("not an attempt_finished: {}", other.kind()),
    }
}
pub(super) fn topology_event(round: u32) -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-20T09:41:02Z".to_owned(),
        body: TopologyEventBody::DeferWaitElapsed {
            data: DeferWaitElapsed4 {
                waited_ms: 1_500,
                round,
            },
        },
    }
}
pub(super) fn topology_line(round: u32) -> TopologyLine {
    TopologyLine::round_trip(&topology_event(round))
        .expect("a defer_wait_elapsed survives its own wire format")
        .0
}
pub(super) fn run_started_event() -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-20T09:41:00Z".to_owned(),
        body: TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 {
                schema: TOPOLOGY_SCHEMA,
                upstroke_version: "0.1.0".to_owned(),
                run_id: "01J8ZQKB2M7NC5PQR0TVWXYZ12".to_owned(),
                incarnation: IncarnationId("01J8ZQKB2M7NC5PQR0TVWXYZ13".to_owned()),
                runner: RunnerPolicy {
                    kind: RunnerKind::Host,
                    policy: RunnerContract::HostV1,
                    image: None,
                    credential_volumes: None,
                    mounts: Vec::new(),
                },
                probed_agents: vec!["claude-code".to_owned()],
                shell: ShellKind::Sh,
                branch: "upstroke/run-01J8ZQKB2M7NC5PQR0TVWXYZ12".to_owned(),
                integration_ref: GitRef::from("refs/upstroke/integration"),
                base_sha: CommitSha::from("0f5c1c4"),
                execution_root: "/var/lib/upstroke/roots".to_owned(),
                private_dir: "/var/lib/upstroke/private".to_owned(),
                plan_path: "docs/plan.md".to_owned(),
                config_path: Some("upstroke.toml".to_owned()),
                plan_hash: "frozen-hash".to_owned(),
                normalized_plan_digest: inputs().normalized_plan_digest,
                registry_digest:
                    "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                        .to_owned(),
                path_policy: PathPolicy {
                    version: PathPolicyVersion::V2,
                    case_fold: false,
                    grammar: PathGrammar::Globset,
                },
                limits: TopologyLimits {
                    max_parallel: 3,
                    max_defers: 2,
                    max_merge_repairs: 1,
                },
                gates: vec!["fmt".to_owned()],
                gates_from_config: true,
                gate_cmds: vec![GateSummary {
                    name: "fmt".to_owned(),
                    cmd: "cargo fmt --check".to_owned(),
                    timeout: Duration::from_secs(60),
                    shell: ShellKind::Sh,
                }],
                interaction_mode: "never".to_owned(),
                chains: Vec::new(),
                effort_policy: ResolvedEffortPolicy {
                    small: Effort::Low,
                    mid: Effort::Medium,
                    frontier: Effort::High,
                    review: Effort::XHigh,
                },
                reviews: ReviewPlan::default(),
            }),
        },
    }
}
fn informational_event() -> TopologyEvent {
    TopologyEvent {
        ts: "2026-08-20T09:41:03Z".to_owned(),
        body: TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: "claude-code".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: Some("2026-08-20T10:00:00Z".to_owned()),
                detail: "usage limit reached".to_owned(),
            },
        },
    }
}
pub(super) fn append_site_lines() -> Vec<(EventSite, TopologyLine)> {
    let lines = vec![
        (
            EventSite::AppendFirst,
            TopologyLine::round_trip(&run_started_event())
                .expect("a run_started survives its own wire format")
                .0,
        ),
        (EventSite::Append, topology_line(1)),
        (
            EventSite::AppendInformational,
            TopologyLine::round_trip(&informational_event())
                .expect("a pool_exhausted survives its own wire format")
                .0,
        ),
    ];
    assert_eq!(
        lines.iter().map(|(site, _)| *site).collect::<Vec<_>>(),
        TOPOLOGY_APPEND_SITES,
        "every schema-4 append site the funnel accepts needs a line of its own kind"
    );
    assert_eq!(
        lines
            .iter()
            .map(|(_, line)| line.kind())
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three sites, three distinct event kinds"
    );
    for (site, line) in &lines {
        assert_eq!(
            line.site(),
            *site,
            "`{}` was built from an event the frozen class puts elsewhere",
            site.name()
        );
    }
    lines
}
pub(super) fn inputs() -> FrozenInputs {
    FrozenInputs {
        plan: Plan {
            source: PlanSource {
                adapter: "markdown".to_owned(),
                hash: "frozen-hash".to_owned(),
            },
            tasks: Vec::new(),
            artifacts: vec![Artifact {
                id: ArtifactId::from("contract"),
                produced_by: Some(TaskId::from("aay")),
            }],
        },
        normalized_plan_digest:
            "sha256:9999999999999999999999999999999999999999999999999999999999999999".to_owned(),
    }
}
#[derive(Debug, Default)]
pub(super) struct Witness {
    pub(super) phases: Vec<(EventSite, HookPhase)>,
    pub(super) offered: Vec<(EventSite, SubEffectPoint, InjectionMode)>,
    pub(super) ledger: Vec<SyncRecord>,
    pub(super) durability: DurabilityLedger,
    pub(super) at_consult: Vec<(SubEffectPoint, InjectionMode, Vec<DurableStep>)>,
}
impl EventHooks for Witness {
    fn phase(&mut self, site: EventSite, phase: HookPhase) {
        self.phases.push((site, phase));
    }

    fn point(&mut self, site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        self.offered.push((site, point, mode));
        self.at_consult.push((point, mode, self.durability.steps()));
        Injection::Proceed
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.durability.clone()
    }

    fn synced(&mut self, record: &SyncRecord) {
        self.ledger.push(record.clone());
    }
}
impl Witness {
    pub(super) fn recording_durability(mut self) -> Self {
        self.durability = DurabilityLedger::recording();
        self
    }

    pub(super) fn steps(&self) -> Vec<DurableStep> {
        self.durability.steps()
    }

    pub(super) fn offered_at(&self, point: SubEffectPoint, mode: InjectionMode) -> bool {
        self.offered
            .iter()
            .any(|(_, offered, offered_mode)| *offered == point && *offered_mode == mode)
    }

    pub(super) fn file_syncs(&self) -> Vec<u64> {
        self.ledger
            .iter()
            .filter(|record| record.target == SyncTarget::LogFile)
            .map(|record| record.len)
            .collect()
    }

    pub(super) fn directory_syncs(&self) -> Vec<SubEffectPoint> {
        self.ledger
            .iter()
            .filter(|record| record.target == SyncTarget::LogDirectory)
            .map(|record| record.point)
            .collect()
    }
}
#[derive(Debug)]
pub(super) struct FailAt {
    point: SubEffectPoint,
    mode: InjectionMode,
    pub(super) ledger: Vec<SyncRecord>,
    pub(super) fired: u32,
}
impl FailAt {
    pub(super) fn error(point: SubEffectPoint) -> Self {
        Self {
            point,
            mode: InjectionMode::ErrorReturn,
            ledger: Vec::new(),
            fired: 0,
        }
    }
}
impl EventHooks for FailAt {
    fn point(&mut self, _site: EventSite, point: SubEffectPoint, mode: InjectionMode) -> Injection {
        if point == self.point && mode == self.mode {
            self.fired += 1;
            return Injection::Error;
        }
        Injection::Proceed
    }

    fn synced(&mut self, record: &SyncRecord) {
        self.ledger.push(record.clone());
    }
}
pub(super) fn open_grid() -> Vec<(&'static str, Option<Vec<u8>>)> {
    let good = b"{\"ts\":\"2026-08-20T00:00:00Z\",\"event\":\"design_defect\"}".to_vec();
    let mut split_utf8 = good.clone();
    split_utf8.push(b'\n');
    split_utf8.extend_from_slice(&[0xE2, 0x82]);
    vec![
        ("absent", None),
        ("empty", Some(Vec::new())),
        (
            "one committed line",
            Some([good.clone(), b"\n".to_vec()].concat()),
        ),
        (
            "three committed lines",
            Some(
                [
                    good.clone(),
                    b"\n".to_vec(),
                    good.clone(),
                    b"\n".to_vec(),
                    good.clone(),
                    b"\n".to_vec(),
                ]
                .concat(),
            ),
        ),
        (
            "torn tail of 1 byte",
            Some([good.clone(), b"\n".to_vec(), b"{".to_vec()].concat()),
        ),
        (
            "torn tail of 5 bytes",
            Some([good.clone(), b"\n".to_vec(), b"{\"ts\"".to_vec()].concat()),
        ),
        (
            "torn tail of 12 bytes",
            Some([good.clone(), b"\n".to_vec(), b"{\"ts\":\"2026".to_vec()].concat()),
        ),
        (
            "torn tail only, no prefix",
            Some(b"{\"ts\":\"2026".to_vec()),
        ),
        (
            "torn tail that is valid JSON",
            Some([good.clone(), b"\n".to_vec(), good.clone()].concat()),
        ),
        ("torn tail of split UTF-8", Some(split_utf8)),
        (
            "blank committed line",
            Some([good.clone(), b"\n\n".to_vec()].concat()),
        ),
        ("a lone newline", Some(b"\n".to_vec())),
        (
            "trailing carriage return",
            Some([good.clone(), b"\n".to_vec(), b"\r".to_vec()].concat()),
        ),
    ]
}
pub(super) fn appended_timestamps(path: &Path, skip: usize) -> Vec<String> {
    let text = String::from_utf8(fs::read(path).expect("log")).expect("utf-8 log");
    text.lines()
        .skip(skip)
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("an appended line must parse: {error}: {line}"));
            value
                .get("ts")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("an appended line carries a ts: {line}"))
                .to_owned()
        })
        .collect()
}

pub(super) fn digest_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn seeded_prefix(tag: &str) -> (LogFixture, Vec<u8>, Vec<TopologyEvent>) {
    let path = log_path(tag);
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    log.append_topology(EventSite::Append, &topology_line(7))
        .expect("the before-append prefix");
    drop(log);
    let bytes = fs::read(&path).expect("the seeded log");
    let events = TopologyFold::parse_log(&bytes).expect("the seed replays");
    (path, bytes, events)
}

pub(super) fn after_append_events(before: &[TopologyEvent]) -> Vec<TopologyEvent> {
    let mut events = before.to_vec();
    events.push(topology_event(1));
    events
}

pub(super) fn replayable_prefix(tag: &str) -> (LogFixture, Vec<u8>) {
    let mut started = run_started_event();
    let TopologyEventBody::RunStarted { data } = &mut started.body else {
        panic!("`run_started_event` builds a `run_started`");
    };
    let digest = crate::topology::registry::TaskRegistry::originals_with_agents(
        &inputs().plan,
        &data.registry_record(),
        &data.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    data.registry_digest = digest;
    let line = TopologyLine::round_trip(&started)
        .expect("a run_started survives its own wire format")
        .0;
    let path = log_path(tag);
    let mut warnings = Vec::new();
    let mut log = EventLog::open(EventSite::OpenLog, &path, &mut warnings).expect("open");
    log.append_topology(EventSite::AppendFirst, &line)
        .expect("the replayable prefix");
    drop(log);
    let bytes = fs::read(&path).expect("the seeded log");
    (path, bytes)
}

#[track_caller]
pub(super) fn assert_replays_twice_to(path: &Path, recovered: &TopologyFold) {
    let bytes = fs::read(path).expect("the log after the next open");
    let events = TopologyFold::parse_log(&bytes).expect("the surviving prefix parses");
    let once = TopologyFold::replay(inputs(), &events).expect("the surviving prefix replays");
    let twice =
        TopologyFold::replay(inputs(), &events).expect("the surviving prefix replays again");
    assert_eq!(once.state(), twice.state(), "two replays disagree");
    assert_eq!(
        recovered.state(),
        once.state(),
        "the next open's fold and a replay of the surviving prefix disagree"
    );
}
