#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// ---------------------------------------------------------------------------
// PR10 ST-07 witnesses: the coordinates no other suite executes under the
// production adapters. Each test drives a production funnel through the
// adapter the sequential run uses (`rundir::HarnessHooks`,
// `events::log::HarnessEventHooks`, `runner::HarnessHooks`,
// `runner::container::HarnessHooks`), so its observation export is an
// execution of the site and not a call on the adapter.
// ---------------------------------------------------------------------------

/// `RunDir.WriteQuestionPayload`, `Answer.StageWrite`, `Answer.PublishRename`
/// and `Answer.Ingest`: the four funnels `src/rundir/publication.rs` and
/// `src/rundir/answers.rs` hook and every
/// production caller (`src/interaction.rs`) reaches with `NoHooks`, so no
/// run of the sequential topology records them. Executed here through the
/// production adapter.
pub(super) fn the_question_and_answer_funnels_execute_both_phases_under_the_production_adapter() {
    use crate::topology::effects::AnswerSite;
    use crate::workspace_manager::fixture;

    let tree = fixture::scratch("st07-question-answer-funnels");
    let root = tree.path();
    let questions = root.join("questions");
    let answers = root.join("answers");
    fixture::create_dir(&questions);
    fixture::create_dir(&answers);
    let harness = shared_harness();
    let mut hooks = crate::rundir::HarnessHooks::new(Arc::clone(&harness));

    crate::rundir::write_question_payload(
        &questions,
        "q-st07",
        &serde_json::json!({ "question": "which base?" }),
        &mut hooks,
    )
    .expect("the question payload is written");
    let staged = crate::rundir::stage_answer(
        &answers,
        "q-st07",
        &serde_json::json!({ "answer": "the exact one" }),
        &mut hooks,
    )
    .expect("the answer is staged");
    let staged_path = staged.path().to_path_buf();
    assert_eq!(
        crate::rundir::publish_answer(staged, &mut hooks).expect("the answer is published"),
        crate::interaction::AnswerPublication::Published,
        "nothing was published before, so this answer is"
    );
    let text = crate::rundir::ingest_answer(&answers, "q-st07", &mut hooks)
        .expect("the answer is read")
        .expect("the published answer is present");
    assert!(text.contains("the exact one"), "{text}");
    assert!(
        questions.join("q-st07.json").is_file() && answers.join("q-st07.json").is_file(),
        "both files exist after the four funnels"
    );
    assert!(!staged_path.exists(), "publication removed the staged file");

    for site in [
        EffectSiteId::RunDir(RunDirSite::WriteQuestionPayload),
        EffectSiteId::Answer(AnswerSite::StageWrite),
        EffectSiteId::Answer(AnswerSite::PublishRename),
        EffectSiteId::Answer(AnswerSite::Ingest),
    ] {
        assert_both_phases(&harness, site);
    }
}

/// The three schema-4 append sites and a line each accepts: `site_for`
/// files `run_started` under `AppendFirst`, a transaction under `Append`,
/// and an informational kind under `AppendInformational`.
fn append_line(site: EventSite) -> crate::events::log::TopologyLine {
    use crate::events::log::TopologyLine;
    use crate::events::{BudgetKind, PoolExhausted};
    use crate::topology::events::{BudgetExceeded4, Epoch, TopologyEvent, TopologyEventBody};

    let body = match site {
        EventSite::AppendFirst => TopologyEventBody::RunStarted {
            data: Box::new(witness_run_started()),
        },
        EventSite::Append => TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch: Epoch(0),
                budget: BudgetKind::Run,
                limit_usd: 1.0,
                spent_usd: 1.5,
                key: None,
            },
        },
        EventSite::AppendInformational => TopologyEventBody::PoolExhausted {
            data: PoolExhausted {
                pool: "claude-code".to_owned(),
                agent: "claude-code".to_owned(),
                reset_at: None,
                detail: "usage limit reached".to_owned(),
            },
        },
        other => panic!("`Event.{}` is not an append site", other.name()),
    };
    let (line, _) = TopologyLine::round_trip(&TopologyEvent {
        ts: "2026-09-13T00:00:00Z".to_owned(),
        body,
    })
    .expect("the witness line survives its wire format");
    assert_eq!(line.site(), site);
    line
}

/// A `run_started` record the log funnel accepts. The log writes bytes; no
/// field is read back here, so the values are placeholders.
fn witness_run_started() -> crate::topology::events::RunStarted4 {
    use crate::events::{ChainSummary, GateSummary};
    use crate::gates::ShellKind;
    use crate::ir::{Effort, ResolvedEffortPolicy, Tier};
    use crate::review::ReviewPlan;
    use crate::topology::events::{
        CommitSha, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind, RunnerPolicy,
        TopologyLimits,
    };
    use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};
    use crate::topology::schema::TOPOLOGY_SCHEMA;

    RunStarted4 {
        schema: TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0".to_owned(),
        run_id: "01KZST07000000000000000000".to_owned(),
        incarnation: IncarnationId("01KZST07000000000000000001".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: vec!["claude-code".to_owned()],
        shell: ShellKind::Sh,
        branch: "upstroke/run-st07".to_owned(),
        integration_ref: GitRef::from("refs/upstroke/integration"),
        base_sha: CommitSha::from("0f5c1c4"),
        execution_root: "/var/lib/upstroke/roots".to_owned(),
        private_dir: "/var/lib/upstroke/private".to_owned(),
        plan_path: "docs/plan.md".to_owned(),
        config_path: None,
        plan_hash: "sha256:plan".to_owned(),
        normalized_plan_digest: "sha256:normalized".to_owned(),
        registry_digest: "sha256:registry".to_owned(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: false,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 1,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: std::time::Duration::from_secs(60),
            shell: ShellKind::Sh,
        }],
        interaction_mode: "never".to_owned(),
        chains: vec![ChainSummary {
            task: "aleph".to_owned(),
            tiers: vec![Tier::Small],
            attempts_per: 1,
            bindings: None,
        }],
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::Medium,
            frontier: Effort::High,
            review: Effort::XHigh,
        },
        reviews: ReviewPlan {
            enabled: Some(false),
            alternative_available: Some(false),
            pass_timeout_secs: None,
            primary: None,
            alternative: None,
            second_opinion: Vec::new(),
        },
    }
}

const EVENT_SITES: [EventSite; 4] = [
    EventSite::OpenLog,
    EventSite::AppendFirst,
    EventSite::Append,
    EventSite::AppendInformational,
];

/// Every `(site, point, mode)` the four schema-4 event sites expose.
fn event_points(mode: InjectionMode) -> Vec<(EventSite, SubEffectPoint)> {
    let mut points = Vec::new();
    for site in EVENT_SITES {
        for point in EffectSiteId::Event(site).sub_effects() {
            if point.supports(mode) {
                points.push((site, *point));
            }
        }
    }
    points
}

/// Drive the production log funnel to `point` of `site` with `harness`
/// armed however the caller armed it. Returns the funnel's answer at the
/// step that consults the point.
fn drive_event_funnel(
    site: EventSite,
    point: SubEffectPoint,
    dir: &Path,
    harness: &Arc<Mutex<HookHarness>>,
) -> Result<(), crate::error::UpstrokeError> {
    use crate::events::log::{EventLog, HarnessEventHooks};
    use crate::workspace_manager::fixture;

    let path = dir.join("events.jsonl");
    let mut hooks = HarnessEventHooks::new(Arc::clone(harness));
    let mut warnings = Vec::new();
    if site == EventSite::OpenLog {
        if point == SubEffectPoint::TruncateTornTail {
            fixture::write_file(&path, b"{\"ts\":\"t\",\"kind\":\"x\"}\n{\"torn");
        }
        return EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut hooks)
            .map(|_| ());
    }
    let mut log = EventLog::open_hooked(EventSite::OpenLog, &path, &mut warnings, &mut hooks)
        .expect("a fresh log opens with nothing armed at its open points");
    if site != EventSite::AppendFirst {
        log.append_topology_hooked(
            EventSite::AppendFirst,
            &append_line(EventSite::AppendFirst),
            &mut hooks,
        )
        .expect("the first line is appended with nothing armed at its points");
    }
    log.append_topology_hooked(site, &append_line(site), &mut hooks)
}

/// Every error-return point of the four schema-4 event sites, fired through
/// the production adapter: the funnel returns the injected error and the
/// harness records the point executed in that mode.
pub(super) fn every_error_return_point_of_the_event_funnels_fires_under_the_production_adapter() {
    use crate::workspace_manager::fixture;

    let points = event_points(InjectionMode::ErrorReturn);
    assert_eq!(points.len(), 12, "{points:?}");
    for (site, point) in points {
        let tree = fixture::scratch(&format!("st07-event-error-{}-{point}", site.name()));
        let dir = tree.path();
        let harness = shared_harness();
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm(EffectSiteId::Event(site), point, InjectionMode::ErrorReturn)
            .expect("the site exposes the point in this mode");
        let outcome = drive_event_funnel(site, point, dir, &harness);
        assert!(
            outcome.is_err(),
            "`Event.{}`/{point}: the injected error was not returned",
            site.name()
        );
        let phase = HookPhase::Point {
            point,
            mode: InjectionMode::ErrorReturn,
        };
        assert!(
            saw(&harness, EffectSiteId::Event(site), phase),
            "`Event.{}`/{point}: the error-return point was not observed",
            site.name()
        );
    }
}

/// The child of `every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter`:
/// arms one kill point on the production adapter and drives the funnel to
/// it. It dies there; the export written just before the kill is the
/// observation.
pub(super) fn event_kill_child() {
    let (site, point) = kill_coordinate();
    let EffectSiteId::Event(event_site) = site else {
        panic!("`{site}` is not an event site");
    };
    let dir = PathBuf::from(
        crate::util::test_ambient::env_var(KILL_DIR_ENV).expect("the parent named the directory"),
    );
    let harness = shared_harness();
    harness
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .arm(site, point, InjectionMode::Kill)
        .expect("the site exposes the point in kill mode");
    let outcome = drive_event_funnel(event_site, point, &dir, &harness);
    panic!("the kill at `{site}`/{point} did not take this process: {outcome:?}");
}

/// Every kill point of the four schema-4 event sites: a child process arms
/// the point on the production adapter, drives the funnel to it and dies
/// by abort there, which is what `Injection::Kill` is.
pub(super) fn every_kill_point_of_the_event_funnels_kills_the_child_under_the_production_adapter() {
    use crate::workspace_manager::fixture;

    let points = event_points(InjectionMode::Kill);
    assert_eq!(points.len(), 9, "{points:?}");
    for (site, point) in points {
        let tree = fixture::scratch(&format!("st07-event-kill-{}-{point}", site.name()));
        let dir = tree.path();
        let spec = format!("{}/{}", EffectSiteId::Event(site).name(), point.name());
        let status = fixture::run_kill_child(
            "engine::topology::coverage::tests::event_kill_child",
            &[
                (KILL_SITE_ENV, spec.as_ref()),
                (KILL_DIR_ENV, dir.as_os_str()),
            ],
        );
        assert!(
            fixture::died_by_abort(&status),
            "`Event.{}`/{point}: the child did not die by the kill: {status:?}",
            site.name()
        );
    }
}
