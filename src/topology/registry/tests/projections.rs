#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::events::{
    AttemptRecord, AttemptStarted, AttemptTransition, Event, EventBody, FailureRecord,
    LadderEscalated, RunFinished, RunOutcome, TaskCommitted,
};
use crate::ladder::{FailureKind, FailureOrigin};

fn projection_plan() -> Plan {
    let mut plan = sample_plan();
    plan.tasks.push(task("beta", &[]));
    plan.tasks.push(task("gamma", &["beta"]));
    plan
}

#[test]
fn the_registry_round_trips_the_frozen_plan_byte_for_byte() {
    for (fixture, raw) in [
        ("sample-plan.md", crate::plan::corpus::SAMPLE_PLAN),
        ("bare-plan.md", crate::plan::corpus::BARE_PLAN),
        ("steps-plan.md", crate::plan::corpus::STEPS_PLAN),
    ] {
        let plan = crate::plan::detect(raw)
            .expect("a markdown plan")
            .parse(raw)
            .expect("parses");
        assert!(!plan.tasks.is_empty(), "{fixture} has tasks");
        assert_eq!(
            normalized_bytes(&round_tripped(&plan)),
            normalized_bytes(&plan),
            "{fixture} did not survive the registry byte-for-byte"
        );
    }

    let bare = plan_of(vec![Task {
        id: TaskId::from("solo"),
        kind: TaskKind::Chore,
        title: String::new(),
        body: String::new(),
        depends_on: Vec::new(),
        acceptance: Vec::new(),
        path_hints: Vec::new(),
        suggested_tier: None,
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: Vec::new(),
    }]);
    for plan in [sample_plan(), bare, dependency_order_plan()] {
        assert_eq!(
            normalized_bytes(&round_tripped(&plan)),
            normalized_bytes(&plan)
        );
    }
}

fn event_log(started: &RunStarted) -> Vec<Event> {
    fn at(seconds: u32) -> String {
        format!("2026-08-01T00:00:{seconds:02}.000Z")
    }
    fn model_for(tier: &str) -> String {
        if tier == "small" {
            "claude-haiku-4-5".to_owned()
        } else {
            "gpt-5.6-sol".to_owned()
        }
    }
    fn record(attempt: u32, tier: &str, failure: Option<FailureRecord>) -> Box<AttemptRecord> {
        Box::new(AttemptRecord {
            attempt,
            tier: tier.to_owned(),
            model: model_for(tier),
            pool: Some("claude-max".to_owned()),
            resumed: false,
            duration: Duration::from_secs(7),
            cost_usd: Some(0.25),
            reviews: Vec::new(),
            session_id: None,
            usage: None,
            failure,
        })
    }
    fn start(tier: &str) -> AttemptStarted {
        AttemptStarted {
            tier: tier.to_owned(),
            agent: "claude-code".to_owned(),
            model: model_for(tier),
            adapter: Some("claude-code".to_owned()),
            preflight_cli_version: Some("1.2.3".to_owned()),
            effort: Some(Effort::Low),
            selection_origin: None,
            pool: Some("claude-max".to_owned()),
            resume_session: None,
        }
    }
    fn event(ts: String, body: EventBody) -> Event {
        Event { ts, body }
    }

    vec![
        event(
            at(0),
            EventBody::RunStarted {
                data: Box::new(started.clone()),
            },
        ),
        event(
            at(1),
            EventBody::AttemptStarted {
                task: "alpha".to_owned(),
                attempt: 1,
                rung: 0,
                profile: "small-worker".to_owned(),
                data: start("small"),
            },
        ),
        event(
            at(2),
            EventBody::AttemptFinished {
                task: "alpha".to_owned(),
                attempt: 1,
                rung: 0,
                profile: "small-worker".to_owned(),
                data: record(1, "small", None),
                parking: None,
                transition: None,
                prepared_commit: None,
            },
        ),
        event(
            at(3),
            EventBody::TaskCommitted {
                task: "alpha".to_owned(),
                data: TaskCommitted {
                    sha: "b".repeat(40),
                    message: "[upstroke] alpha: alpha title".to_owned(),
                },
            },
        ),
        event(
            at(4),
            EventBody::AttemptStarted {
                task: "zeta".to_owned(),
                attempt: 1,
                rung: 0,
                profile: "small-worker".to_owned(),
                data: start("small"),
            },
        ),
        event(
            at(5),
            EventBody::AttemptFinished {
                task: "zeta".to_owned(),
                attempt: 1,
                rung: 0,
                profile: "small-worker".to_owned(),
                data: record(
                    1,
                    "small",
                    Some(FailureRecord {
                        kind: FailureKind::GateFailed,
                        origin: FailureOrigin::Worker,
                        reason: "gate `check` failed".to_owned(),
                        detail: None,
                    }),
                ),
                parking: None,
                transition: Some(Box::new(AttemptTransition::Escalate(LadderEscalated {
                    to_rung: 1,
                    tier: "small".to_owned(),
                    summary: "escalate".to_owned(),
                    detail: None,
                }))),
                prepared_commit: None,
            },
        ),
        event(
            at(6),
            EventBody::AttemptStarted {
                task: "zeta".to_owned(),
                attempt: 2,
                rung: 1,
                profile: "mid-worker".to_owned(),
                data: start("mid"),
            },
        ),
        event(
            at(7),
            EventBody::AttemptInterrupted {
                task: "zeta".to_owned(),
                attempt: 2,
                rung: 1,
                profile: "mid-worker".to_owned(),
                data: record(
                    2,
                    "mid",
                    Some(FailureRecord {
                        kind: FailureKind::Interrupted,
                        origin: FailureOrigin::Worker,
                        reason: "the engine died mid-attempt".to_owned(),
                        detail: None,
                    }),
                ),
            },
        ),
        event(
            at(8),
            EventBody::RunFinished {
                data: RunFinished {
                    outcome: RunOutcome::Parked,
                    halted_at: None,
                    committed: 1,
                    parked: 0,
                },
            },
        ),
    ]
}

fn replayed(plan: &Plan, log: &[Event]) -> crate::events::RunState {
    crate::events::replay(
        log.to_vec(),
        plan.tasks.iter().map(|t| t.id.to_string()).collect(),
        Path::new("events.jsonl"),
    )
    .expect("the fixture log replays")
    .state
}

#[test]
fn the_report_and_status_projections_are_byte_identical_through_the_registry() {
    let plan = projection_plan();
    let rebuilt = round_tripped(&plan);
    let started = started_for(&plan);
    let log = event_log(&started);

    let build = |plan: &Plan| {
        crate::engine::RunReport::from_state(
            &started,
            plan,
            &replayed(plan, &log),
            vec!["a warning".to_owned()],
            false,
            true,
        )
    };
    let from_plan = build(&plan);
    let from_registry = build(&rebuilt);

    assert_eq!(
        serde_json::to_vec_pretty(&from_registry).expect("serialize report"),
        serde_json::to_vec_pretty(&from_plan).expect("serialize report"),
        "report.json is written from exactly these bytes"
    );
    let rendered = |report: &crate::engine::RunReport| {
        let mut out = report.render();
        out.push_str(&report.render_ledger());
        out
    };
    assert_eq!(rendered(&from_registry), rendered(&from_plan));
    assert_eq!(
        from_plan
            .tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta", "mid", "beta", "gamma"]
    );
    assert!(from_plan.total_cost_usd > 0.0);
    assert!(
        rendered(&from_plan).contains("alpha title"),
        "a committed task's title reaches the rendered view"
    );
    let json = String::from_utf8(serde_json::to_vec_pretty(&from_plan).expect("serialize report"))
        .expect("utf-8 report");
    for title in [
        "zeta title",
        "alpha title",
        "mid title",
        "beta title",
        "gamma title",
    ] {
        assert!(
            json.contains(title),
            "`{title}` is part of what the byte comparison covers"
        );
    }
}

struct RunFixture {
    /// The guard over the acquired root, kept for the fixture's whole
    /// life so the tree is reclaimed when it drops. The root was
    /// `temp_dir()/upstroke-registry-<tag>-<pid>`, created and never
    /// removed (`PR7-SCRATCH-FIXTURE-LEAK`).
    _tree: crate::rundir::scratch_tree::ScratchTree,
    root: PathBuf,
    public: PathBuf,
}

impl RunFixture {
    fn new(tag: &str, plan: &Plan, log: &[Event]) -> Self {
        let parent = std::env::temp_dir();
        let tree = match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        };
        let root = tree.path().to_path_buf();
        let public = crate::rundir::public_dir(&root, RUN_ID);
        let hooks = &mut crate::rundir::NoHooks;
        crate::rundir::create_public_dir(&public, hooks).expect("run directory");
        crate::rundir::write_plan(&public, &normalized_bytes(plan), hooks).expect("frozen plan");
        let mut warnings = Vec::new();
        let mut writer = crate::events::EventLog::open(
            crate::topology::effects::EventSite::LegacyOpenLog,
            &public.join("events.jsonl"),
            &mut warnings,
        )
        .expect("event log");
        assert!(warnings.is_empty(), "{warnings:?}");
        for event in log {
            writer
                .append(
                    crate::topology::effects::EventSite::LegacyAppend,
                    event.body.clone(),
                )
                .expect("append");
        }
        Self {
            _tree: tree,
            root,
            public,
        }
    }

    fn reproject(&self, plan: &Plan) {
        crate::rundir::write_plan(
            &self.public,
            &normalized_bytes(plan),
            &mut crate::rundir::NoHooks,
        )
        .expect("frozen plan");
    }

    fn exported(&self, format: crate::export::Format) -> Vec<u8> {
        let loaded = crate::export::load(&self.root, RUN_ID).expect("export loads");
        let mut out = Vec::new();
        crate::export::write(&loaded.rows, format, &mut out).expect("export writes");
        out
    }
}

impl Drop for RunFixture {
    fn drop(&mut self) {
        let _ = crate::rundir::remove_public_husk(&self.public, &mut crate::rundir::NoHooks);
    }
}

#[test]
fn the_export_projection_is_byte_identical_through_the_registry() {
    let plan = projection_plan();
    let rebuilt = round_tripped(&plan);
    let log = event_log(&started_for(&plan));

    let run = RunFixture::new("projection", &plan, &log);

    for format in [crate::export::Format::Jsonl, crate::export::Format::Csv] {
        run.reproject(&plan);
        let expected = run.exported(format);
        run.reproject(&rebuilt);
        assert_eq!(
            run.exported(format),
            expected,
            "the export projection moved"
        );
        let text = String::from_utf8(expected).expect("utf-8 export");
        assert!(text.contains("zeta") && text.contains("alpha"), "{text}");
        assert!(text.len() > 512, "{text}");
    }
}
